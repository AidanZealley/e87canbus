//! The one task that talks to a module, so requests never interleave.
//!
//! A conversation belongs to its entry in the engine. Dropping the entry ends the task and its
//! channels together, which is why nothing here checks whether an answer is still wanted.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use cancraft_core::can::{Access, CanId, Payload};
use cancraft_core::hub::ToHub;
use cancraft_core::module::uds::{self, Request, Response, Routine};
use cancraft_core::module::{
    ANNOUNCE_TIMEOUT_MS, Announcement, Definition, Node, REVISIONS, Value,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout_at};

use super::install::{self, Firmware};
use super::line::{CanLine, Gone, Line, Said};
use super::{ModuleRequest, ModuleStatus, usb};
use crate::state::State;
use crate::{CommandError, Reply};

/// A board takes about a second to start, and opening its port may have restarted it.
const IDENTIFY_ATTEMPTS: u32 = 4;
const RESPONSE_TIMEOUT: Duration = Duration::from_millis(uds::RESPONSE_TIMEOUT_MS);
const QUIET: Duration = Duration::from_millis(ANNOUNCE_TIMEOUT_MS);
const REOPEN: Duration = Duration::from_secs(2);

pub struct Job {
    pub request: ModuleRequest,
    pub reply: Reply,
}

/// What changed, in order. The engine applies each one to its state.
pub enum Event {
    Status(ModuleStatus),
    /// `None` when they are not known.
    Settings(Option<Settings>),
    Readings(BTreeMap<u16, Value>),
    Log(String),
    /// Sent after everything the job changed, so the caller sees the result when it is answered.
    Finished(Reply, Result<(), CommandError>),
}

/// A module's settings at one revision. `in_use` and `saved` have the same ids.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub in_use: BTreeMap<u16, Value>,
    pub saved: BTreeMap<u16, Value>,
    pub access: Access,
    pub saved_access: Access,
}

/// A change to the settings in use that this conversation asked for.
enum Tried {
    Value(u16, Value),
    Access(Access),
}

/// The engine's end.
pub struct Conversation {
    jobs: mpsc::Sender<Job>,
    /// Absent for USB.
    frames: Option<mpsc::Sender<(CanId, Payload)>>,
    pub events: mpsc::Receiver<Event>,
    task: JoinHandle<()>,
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Conversation {
    pub fn over_can(
        node: Node,
        hub: mpsc::Sender<ToHub>,
        state: watch::Receiver<Arc<State>>,
        definitions: Arc<[Definition]>,
    ) -> Self {
        let (frames, heard) = mpsc::channel(256);
        let line = Line::Can(CanLine::new(node, hub, state, heard));
        Self::start(Some(frames), definitions, |talk| talk.over_can(line))
    }

    pub fn over_usb(port: String, definitions: Arc<[Definition]>, firmware: Firmware) -> Self {
        Self::start(None, definitions, |talk| talk.over_usb(port, firmware))
    }

    fn start<F: Future<Output = ()> + Send + 'static>(
        frames: Option<mpsc::Sender<(CanId, Payload)>>,
        definitions: Arc<[Definition]>,
        run: impl FnOnce(Talk) -> F,
    ) -> Self {
        let (jobs, inbox) = mpsc::channel(16);
        let (events, heard) = mpsc::channel(64);
        let task = tokio::spawn(run(Talk {
            jobs: inbox,
            events,
            definitions,
            known: Known::Nothing,
            copy: Copy::Unwanted,
        }));
        Self {
            jobs,
            frames,
            events: heard,
            task,
        }
    }

    pub fn ask(&self, job: Job) {
        if let Err(error) = self.jobs.try_send(job) {
            let job = error.into_inner();
            let busy = CommandError::Failed("the module is busy".into());
            let _ = job.reply.send(Err(busy));
        }
    }

    /// A frame from this module. If its task has fallen this far behind, the request it is
    /// waiting on will time out and say so.
    pub fn hear(&self, id: CanId, data: Payload) {
        if let Some(frames) = &self.frames {
            let _ = frames.try_send((id, data));
        }
    }
}

/// What is known about who is at the other end.
enum Known {
    Nothing,
    Is {
        announcement: Announcement,
        heard: Instant,
        online: bool,
    },
}

/// The conversation's copy of the module's settings. What the engine shows always comes from here.
enum Copy {
    /// Nobody has asked for it.
    Unwanted,
    /// Wanted but not known. `tried` is the revision, and whether sending was allowed, when it was
    /// last read or could not be. Trying again before either changes would fail the same way.
    /// `None` after a restart, which makes any reading in progress worthless.
    Empty { tried: Option<(u8, bool)> },
    /// Right for as long as the module announces this revision.
    Read { revision: u8, settings: Settings },
}

enum Ended {
    /// The engine has no more use for this conversation.
    Closed,
    Broken(String),
    Install(String, Reply),
}

impl From<Gone> for Ended {
    fn from(gone: Gone) -> Self {
        match gone {
            Gone::Closed => Ended::Closed,
            Gone::Broken(problem) => Ended::Broken(problem),
        }
    }
}

/// The task's end.
struct Talk {
    jobs: mpsc::Receiver<Job>,
    events: mpsc::Sender<Event>,
    definitions: Arc<[Definition]>,
    known: Known,
    copy: Copy,
}

impl Talk {
    async fn over_can(mut self, mut line: Line) {
        // The hub coming or going replaces the whole conversation, so there is nothing to retry.
        loop {
            match self.converse(&mut line).await {
                Ended::Install(_, reply) => {
                    let reason = "firmware is installed over USB, not K-CAN".into();
                    self.finish(reply, Err(CommandError::Failed(reason))).await;
                }
                Ended::Closed | Ended::Broken(_) => return,
            }
        }
    }

    async fn over_usb(mut self, port: String, firmware: Firmware) {
        let mut installed = None;
        loop {
            let ended = match usb::open(&port) {
                Ok(line) => {
                    let mut line = Line::Usb(line);
                    self.meet(&mut line, installed.take()).await
                }
                Err(problem) => Ended::Broken(problem),
            };
            match ended {
                Ended::Closed => return,
                Ended::Broken(problem) => {
                    // Usually the cable. The engine ends this conversation when the port
                    // disappears.
                    if self.unavailable(problem).await.is_break() {
                        return;
                    }
                }
                Ended::Install(module, reply) => {
                    self.forget().await;
                    match install::run(&port, &module, &firmware, &self.events).await {
                        Ok(()) => installed = Some((module, reply)),
                        Err(problem) => {
                            self.finish(reply, Err(CommandError::Failed(problem))).await;
                        }
                    }
                }
            }
        }
    }

    /// Waits before opening the port again, refusing requests meanwhile.
    async fn unavailable(&mut self, problem: String) -> ControlFlow<()> {
        self.forget().await;
        let status = ModuleStatus::Unavailable {
            problem: problem.clone(),
        };
        self.tell(Event::Status(status)).await;
        let until = Instant::now() + REOPEN;
        loop {
            tokio::select! {
                () = sleep_until(until) => return ControlFlow::Continue(()),
                job = self.jobs.recv() => {
                    let Some(job) = job else { return ControlFlow::Break(()) };
                    self.finish(job.reply, Err(CommandError::Failed(problem.clone()))).await;
                }
            }
        }
    }

    /// Finds out what is plugged in, then talks to it.
    async fn meet(&mut self, line: &mut Line, installed: Option<(String, Reply)>) -> Ended {
        let answer = match self.identify_patiently(line).await {
            Ok(answer) => answer,
            Err(gone) => {
                if let Some((_, reply)) = installed {
                    self.finish(reply, Err(CommandError::Interrupted)).await;
                }
                return gone.into();
            }
        };
        if let Some((module, reply)) = installed {
            let is_it = self.definition().is_some_and(|it| it.key == module);
            let result = answer.and_then(|()| {
                let wrong = || CommandError::Failed(format!("the board is not running {module}"));
                is_it.then_some(()).ok_or_else(wrong)
            });
            self.finish(reply, result).await;
        }
        self.converse(line).await
    }

    async fn converse(&mut self, line: &mut Line) -> Ended {
        let mut tick = interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            // Nobody asked for this, so nobody is told when it fails.
            if let Err(gone) = self.follow_settings(line).await {
                return gone.into();
            }
            tokio::select! {
                job = self.jobs.recv() => {
                    let Some(Job { request, reply }) = job else { return Ended::Closed };
                    if let ModuleRequest::Install { module } = request {
                        return Ended::Install(module, reply);
                    }
                    match self.obey(line, request).await {
                        Ok(result) => self.finish(reply, result).await,
                        Err(gone) => {
                            self.finish(reply, Err(CommandError::Interrupted)).await;
                            return gone.into();
                        }
                    }
                }
                said = line.hear() => match said {
                    Ok(said) => self.note(said).await,
                    Err(gone) => return gone.into(),
                },
                _ = tick.tick() => {
                    // Over K-CAN the module says this unasked.
                    if matches!((&*line, &self.known), (Line::Usb(_), Known::Is { .. }))
                        && let Err(gone) = self.identify(line).await
                    {
                        return gone.into();
                    }
                    self.notice_quiet().await;
                }
            }
        }
    }

    /// The outer error means the line is gone. The inner one is the module's answer.
    async fn obey(
        &mut self,
        line: &mut Line,
        request: ModuleRequest,
    ) -> Result<Result<(), CommandError>, Gone> {
        let definition = self.definition();
        let Some(definition) = definition.filter(|_| request != ModuleRequest::Identify) else {
            return match request {
                ModuleRequest::Identify => self.identify_patiently(line).await,
                _ => Ok(Err(CommandError::Failed(
                    "this board has not said which module it is".into(),
                ))),
            };
        };
        // Going back to a saved `listen` silences it as surely as asking for that.
        let silences = match &request {
            ModuleRequest::SetAccess { access } => *access == Access::Listen,
            ModuleRequest::Revert | ModuleRequest::Restart => {
                matches!(&self.copy, Copy::Read { settings, .. }
                    if settings.saved_access == Access::Listen)
            }
            _ => false,
        };
        let mut tried = None;
        let done = match request {
            ModuleRequest::Identify | ModuleRequest::Install { .. } => unreachable!(),
            ModuleRequest::ReadSettings => return self.read_settings(line).await,
            ModuleRequest::ReadReadings => {
                let wanted = definition.readings.iter().map(|it| (it.id, &it.kind));
                let (values, problem) = self.read_all(line, wanted.collect()).await?;
                self.tell(Event::Readings(values)).await;
                return Ok(problem);
            }
            ModuleRequest::Try { id, value } => {
                let Some(setting) = definition.setting(id) else {
                    return Ok(Err(refused(uds::Refusal::Range)));
                };
                let bytes = match setting.kind.encode(&value) {
                    Ok(bytes) => bytes,
                    Err(error) => return Ok(Err(CommandError::Failed(error.to_string()))),
                };
                // What the module will hold, which may be rounded.
                let held = setting.kind.decode(&bytes);
                tried = held.ok().map(|value| Tried::Value(id, value));
                self.ask(line, &Request::Write(id, bytes)).await?
            }
            ModuleRequest::SaveTogether { values } => {
                self.save_together(line, &definition, values).await?
            }
            ModuleRequest::SetAccess { access } => {
                tried = Some(Tried::Access(access));
                self.ask(line, &Request::Write(uds::ACCESS, vec![access.code()]))
                    .await?
            }
            ModuleRequest::Save => self.ask(line, &Request::Start(Routine::Save)).await?,
            ModuleRequest::Revert => self.ask(line, &Request::Start(Routine::Revert)).await?,
            ModuleRequest::Defaults => self.ask(line, &Request::Start(Routine::Defaults)).await?,
            ModuleRequest::Restart => {
                let answer = self.ask(line, &Request::Restart).await?;
                if answer.is_ok() {
                    self.empty_settings(None).await;
                }
                answer
            }
        };
        if let Err(problem) = done {
            return Ok(Err(problem));
        }
        // A module told to be silent cannot answer over K-CAN any more.
        if silences && matches!(line, Line::Can(_)) {
            if tried.is_none() {
                // Going back may have changed any of them, and it cannot be asked.
                self.empty_settings(None).await;
            }
            return Ok(Ok(()));
        }
        // Whether anything is unsaved has probably changed, and so may every setting have.
        if let Err(problem) = self.identify_patiently(line).await? {
            return Ok(Err(problem));
        }
        match tried {
            Some(tried) => self.follow_try(line, tried).await,
            None => self.follow_settings(line).await,
        }
    }

    /// Every value goes to the module before any is saved, so until the end a restart undoes it all.
    async fn save_together(
        &mut self,
        line: &mut Line,
        definition: &Definition,
        values: Vec<(u16, Value)>,
    ) -> Result<Result<Response, CommandError>, Gone> {
        let encoded = values.iter().map(|(id, value)| {
            let setting = definition.setting(*id);
            let setting = setting.ok_or_else(|| refused(uds::Refusal::Range))?;
            let bytes = setting.kind.encode(value);
            bytes
                .map(|bytes| (*id, bytes))
                .map_err(|error| CommandError::Failed(error.to_string()))
        });
        let encoded: Vec<_> = match encoded.collect::<Result<_, CommandError>>() {
            Ok(encoded) => encoded,
            Err(problem) => return Ok(Err(problem)),
        };
        if let Err(problem) = self.identify_patiently(line).await? {
            return Ok(Err(problem));
        }
        if matches!(&self.known, Known::Is { announcement, .. } if announcement.unsaved) {
            let reason = "it has changes that are not saved, and this would save those too";
            return Ok(Err(CommandError::Failed(reason.into())));
        }
        let saved = match self.write_and_check(line, &encoded).await? {
            Ok(()) => self.ask(line, &Request::Start(Routine::Save)).await?,
            Err(problem) => Err(problem),
        };
        if saved.is_err() {
            // It had nothing unsaved, so this is what it was using. If it does not answer this
            // either, the values are left unsaved and it says so.
            let _ = self.ask(line, &Request::Start(Routine::Revert)).await?;
        }
        Ok(saved)
    }

    /// Reads them all back, because a module that restarted part way would have lost the first ones.
    async fn write_and_check(
        &mut self,
        line: &mut Line,
        values: &[(u16, Vec<u8>)],
    ) -> Result<Result<(), CommandError>, Gone> {
        for (id, bytes) in values {
            let request = Request::Write(*id, bytes.clone());
            if let Err(problem) = self.ask(line, &request).await? {
                return Ok(Err(problem));
            }
        }
        for (id, bytes) in values {
            match self.ask(line, &Request::Read(*id)).await? {
                Ok(Response::Value(_, held)) if held == *bytes => {}
                Ok(_) => {
                    let reason = "it did not keep everything it was given";
                    return Ok(Err(CommandError::Failed(reason.into())));
                }
                Err(problem) => return Ok(Err(problem)),
            }
        }
        Ok(Ok(()))
    }

    /// Updates the copy when what was tried is all that can have happened, which is much quicker
    /// than reading everything.
    async fn follow_try(
        &mut self,
        line: &mut Line,
        tried: Tried,
    ) -> Result<Result<(), CommandError>, Gone> {
        let Known::Is { announcement, .. } = &self.known else {
            return Ok(Ok(()));
        };
        let Copy::Read { revision, settings } = &mut self.copy else {
            return self.follow_settings(line).await;
        };
        let mut after = settings.clone();
        match tried {
            Tried::Value(id, value) => {
                after.in_use.insert(id, value);
            }
            Tried::Access(access) => after.access = access,
        }
        // Trying what was already in use explains no step at all.
        let steps = u8::from(after != *settings);
        if announcement.revision != (*revision + steps) % REVISIONS {
            return self.read_settings(line).await;
        }
        *revision = announcement.revision;
        *settings = after.clone();
        self.tell(Event::Settings(Some(after))).await;
        Ok(Ok(()))
    }

    /// Reads the settings again if someone wants them and they may have changed.
    async fn follow_settings(&mut self, line: &mut Line) -> Result<Result<(), CommandError>, Gone> {
        let Known::Is {
            announcement,
            online: true,
            ..
        } = &self.known
        else {
            return Ok(Ok(()));
        };
        let now = announcement.revision;
        let may_send = line.may_send();
        let due = match &self.copy {
            Copy::Unwanted => false,
            Copy::Empty { tried } => *tried != Some((now, may_send)),
            Copy::Read { revision, .. } => *revision != now,
        };
        if !due {
            return Ok(Ok(()));
        }
        if !may_send {
            self.empty_settings(Some((now, false))).await;
            return Ok(Ok(()));
        }
        self.read_settings(line).await
    }

    async fn read_settings(&mut self, line: &mut Line) -> Result<Result<(), CommandError>, Gone> {
        // From before the first answer, so a change part way through causes another read.
        let (Some(definition), &Known::Is { announcement, .. }) = (self.definition(), &self.known)
        else {
            return Ok(Err(CommandError::NoAnswer));
        };
        let revision = announcement.revision;
        let tried = Some((revision, line.may_send()));
        // What is shown stays until there is something better.
        self.copy = Copy::Empty { tried };
        let wanted = definition.settings.iter().flat_map(|setting| {
            let ids = setting.ids().flat_map(|id| [id, uds::SAVED + id]);
            ids.map(move |id| (id, &setting.kind))
        });
        let (mut in_use, mut problem) = self.read_all(line, wanted.collect()).await?;
        let mut saved_access = None;
        if problem != Err(CommandError::NoAnswer) {
            match self.read_saved_access(line).await? {
                Ok(access) => saved_access = Some(access),
                Err(error) => problem = Err(error),
            }
        }
        let Some(saved_access) = saved_access else {
            self.empty_settings(tried).await;
            return Ok(problem);
        };
        if matches!(self.copy, Copy::Empty { tried: None }) {
            // It restarted meanwhile. `converse` reads them again.
            return Ok(problem);
        }
        let mut saved = in_use.split_off(&uds::SAVED);
        saved = saved
            .into_iter()
            .map(|(id, value)| (id - uds::SAVED, value))
            .collect();
        // A value that could not be read is missing from both.
        in_use.retain(|id, _| saved.contains_key(id));
        saved.retain(|id, _| in_use.contains_key(id));
        let settings = Settings {
            in_use,
            saved,
            access: announcement.access,
            saved_access,
        };
        self.copy = Copy::Read {
            revision,
            settings: settings.clone(),
        };
        self.tell(Event::Settings(Some(settings))).await;
        Ok(problem)
    }

    async fn read_saved_access(
        &mut self,
        line: &mut Line,
    ) -> Result<Result<Access, CommandError>, Gone> {
        let request = Request::Read(uds::SAVED + uds::ACCESS);
        Ok(self.ask(line, &request).await?.and_then(|answer| {
            let known = match answer {
                Response::Value(_, bytes) => match *bytes {
                    [code] => Access::from_code(code),
                    _ => None,
                },
                _ => None,
            };
            let unknown =
                || CommandError::Failed("the module saved an unknown access level".into());
            known.ok_or_else(unknown)
        }))
    }

    /// Shows nothing until they can be read.
    async fn empty_settings(&mut self, tried: Option<(u8, bool)>) {
        if matches!(self.copy, Copy::Unwanted) {
            return;
        }
        self.copy = Copy::Empty { tried };
        self.tell(Event::Settings(None)).await;
    }

    /// Reads what it can. One bad value must not hide the others, but an absent module ends it.
    async fn read_all(
        &mut self,
        line: &mut Line,
        wanted: Vec<(u16, &cancraft_core::module::Kind)>,
    ) -> Result<(BTreeMap<u16, Value>, Result<(), CommandError>), Gone> {
        let mut values = BTreeMap::new();
        let mut first_problem = Ok(());
        for (id, kind) in wanted {
            let problem = match self.ask(line, &Request::Read(id)).await? {
                Ok(Response::Value(_, bytes)) => match kind.decode(&bytes) {
                    Ok(value) => {
                        values.insert(id, value);
                        continue;
                    }
                    Err(error) => CommandError::Failed(format!("{id:#06x}: {error}")),
                },
                Ok(_) => unreachable!("`ask` checks that the answer fits the request"),
                Err(CommandError::NoAnswer) => return Ok((values, Err(CommandError::NoAnswer))),
                Err(problem) => problem,
            };
            first_problem = first_problem.and(Err(problem));
        }
        Ok((values, first_problem))
    }

    async fn identify_patiently(
        &mut self,
        line: &mut Line,
    ) -> Result<Result<(), CommandError>, Gone> {
        if matches!(self.known, Known::Nothing) {
            self.tell(Event::Status(ModuleStatus::Asking)).await;
        }
        for _ in 0..IDENTIFY_ATTEMPTS {
            if self.identify(line).await?.is_ok() {
                return Ok(Ok(()));
            }
        }
        if matches!(self.known, Known::Nothing) {
            self.tell(Event::Status(ModuleStatus::Silent)).await;
        }
        Ok(Err(CommandError::NoAnswer))
    }

    async fn identify(&mut self, line: &mut Line) -> Result<Result<(), CommandError>, Gone> {
        let answer = self.ask(line, &Request::Read(uds::IDENTITY)).await?;
        Ok(match answer {
            Ok(Response::Value(_, bytes)) => match Announcement::decode(&bytes) {
                Some(announcement) => {
                    self.announced(announcement).await;
                    Ok(())
                }
                None => Err(CommandError::Failed(
                    "the module speaks a different version of the protocol".into(),
                )),
            },
            Ok(_) => unreachable!("`ask` checks that the answer fits the request"),
            Err(problem) => Err(problem),
        })
    }

    /// One question and its answer. Whatever else the module says meanwhile is still noted.
    async fn ask(
        &mut self,
        line: &mut Line,
        request: &Request,
    ) -> Result<Result<Response, CommandError>, Gone> {
        line.send(&request.encode()).await?;
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        loop {
            let Ok(said) = timeout_at(deadline, line.hear()).await else {
                return Ok(Err(CommandError::NoAnswer));
            };
            match said? {
                Said::Message(message) => match Response::decode(&message) {
                    Ok(answer) if !answer.answers(request) => {}
                    Ok(Response::Refused(refusal)) => return Ok(Err(refused(refusal))),
                    Ok(answer) => return Ok(Ok(answer)),
                    Err(error) => return Ok(Err(CommandError::Failed(error.to_string()))),
                },
                other => self.note(other).await,
            }
        }
    }

    async fn note(&mut self, said: Said) {
        match said {
            Said::Announcement(announcement) => self.announced(announcement).await,
            Said::Log(text) => self.tell(Event::Log(text)).await,
            // An answer that came too late for its question.
            Said::Message(_) => {}
        }
    }

    async fn announced(&mut self, announcement: Announcement) {
        if let Known::Is {
            announcement: before,
            ..
        } = self.known
            && restarted(&before, &announcement)
        {
            // Anything that was only being tried is gone, and its revisions start again.
            self.empty_settings(None).await;
        }
        self.known = Known::Is {
            announcement,
            heard: Instant::now(),
            online: true,
        };
        self.tell(Event::Status(ModuleStatus::Online { announcement }))
            .await;
    }

    async fn notice_quiet(&mut self) {
        if let Known::Is {
            announcement,
            heard,
            online,
        } = &mut self.known
            && *online
            && heard.elapsed() > QUIET
        {
            *online = false;
            let status = ModuleStatus::Offline {
                announcement: *announcement,
            };
            self.tell(Event::Status(status)).await;
        }
    }

    async fn forget(&mut self) {
        self.known = Known::Nothing;
        self.copy = Copy::Unwanted;
        self.tell(Event::Settings(None)).await;
        self.tell(Event::Readings(BTreeMap::new())).await;
    }

    fn definition(&self) -> Option<Definition> {
        let Known::Is { announcement, .. } = &self.known else {
            return None;
        };
        self.definitions
            .iter()
            .find(|it| it.module_type == announcement.module_type)
            .cloned()
    }

    async fn finish(&self, reply: Reply, result: Result<(), CommandError>) {
        self.tell(Event::Finished(reply, result)).await;
    }

    async fn tell(&self, event: Event) {
        // Fails only while this task is being ended.
        let _ = self.events.send(event).await;
    }
}

/// Announcements can be lost, so a small gap is normal. See [`Announcement::counter`].
fn restarted(before: &Announcement, now: &Announcement) -> bool {
    let gap = now.counter.wrapping_sub(before.counter);
    now.version != before.version || (now.counter == 0 && before.counter != 0) || gap > 4
}

fn refused(refusal: uds::Refusal) -> CommandError {
    CommandError::Failed(refusal.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use cancraft_core::can::Bus;
    use cancraft_core::hub::{BusStatus, HubRole, Link};
    use cancraft_core::module::Kind;
    use cancraft_core::module::usb::{self as text, Line as UsbText};
    use cancraft_hub::simulated::module::{SimulatedModule, Surroundings};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};
    use tokio::sync::oneshot;

    use super::*;
    use crate::modules::Module;
    use crate::modules::line::UsbLine;
    use crate::state::{Connection, HubInfo};

    const STEERING: &str = include_str!("../../../../modules/steering.toml");

    /// A conversation whose cable is a pipe, and what the engine would show.
    struct Bench {
        conversation: Conversation,
        shown: Module,
    }

    impl Bench {
        fn plug_in() -> (Self, DuplexStream) {
            let (ours, theirs) = duplex(4096);
            let definitions = Arc::new([Definition::parse(STEERING).unwrap()]);
            let conversation = Conversation::start(None, definitions, |mut talk| async move {
                let mut line = Line::Usb(UsbLine::new(ours));
                talk.meet(&mut line, None).await;
            });
            let shown = Module::new(ModuleStatus::Asking);
            (
                Self {
                    conversation,
                    shown,
                },
                theirs,
            )
        }

        async fn until(&mut self, wanted: impl Fn(&Module) -> bool) {
            let arrives = async {
                while !wanted(&self.shown) {
                    let event = self
                        .conversation
                        .events
                        .recv()
                        .await
                        .expect("the conversation ended");
                    self.shown.apply(event);
                }
            };
            let limit = Duration::from_secs(30);
            tokio::time::timeout(limit, arrives)
                .await
                .expect("it never showed");
        }

        async fn ask(&mut self, request: ModuleRequest) -> Result<(), CommandError> {
            let (reply, _answer) = oneshot::channel();
            self.conversation.ask(Job { request, reply });
            loop {
                let event = self
                    .conversation
                    .events
                    .recv()
                    .await
                    .expect("the conversation ended");
                if let Some((_, result)) = self.shown.apply(event) {
                    return result;
                }
            }
        }
    }

    /// A module both ends of the test can reach.
    #[derive(Clone)]
    struct Steering(Arc<Mutex<Inside>>);

    struct Inside {
        module: SimulatedModule,
        /// Says who it is but leaves everything else unanswered.
        only_identity: bool,
        reads: usize,
    }

    impl Steering {
        fn new() -> Self {
            let module = SimulatedModule::new(Definition::parse(STEERING).unwrap());
            Self(Arc::new(Mutex::new(Inside {
                module,
                only_identity: false,
                reads: 0,
            })))
        }

        /// Something other than this laptop asks for `request`.
        fn meanwhile(&self, request: &Request) {
            let mut inside = self.0.lock().unwrap();
            let answer = inside
                .module
                .answer(&request.encode(), Surroundings::default());
            assert_ne!(answer[0], 0x7F);
        }

        fn choose(&self, curve: u8) {
            self.meanwhile(&Request::Write(ACTIVE, vec![curve]));
        }

        fn answer(&self, request: &[u8]) -> Option<Vec<u8>> {
            let mut inside = self.0.lock().unwrap();
            let identity = request == Request::Read(uds::IDENTITY).encode();
            inside.reads += usize::from(!identity);
            (identity || !inside.only_identity)
                .then(|| inside.module.answer(request, Surroundings::default()))
        }
    }

    const ACTIVE: u16 = 0x0100;

    /// Chats between answers, as a module logging to the same port does.
    async fn answer_everything(port: DuplexStream, module: Steering) {
        let (reader, mut writer) = tokio::io::split(port);
        let mut lines = BufReader::new(reader).lines();
        writer.write_all(b"rst:0x1 (POWERON)\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            let UsbText::Request(request) = text::decode(&line) else {
                panic!("the laptop sent {line:?}");
            };
            let Some(answer) = module.answer(&request) else {
                continue;
            };
            let chat = format!("working on it\n{}", text::encode_response(&answer));
            writer.write_all(chat.as_bytes()).await.unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_module_on_usb_says_who_it_is_and_answers() {
        let (mut bench, port) = Bench::plug_in();
        tokio::spawn(answer_everything(port, Steering::new()));
        bench.until(Module::is_online).await;
        assert_eq!(bench.shown.log[0], "rst:0x1 (POWERON)");

        bench.ask(ModuleRequest::ReadSettings).await.unwrap();
        assert_eq!(bench.shown.settings.len(), 4);
        let value = Value::Choice(1);
        let attempt = ModuleRequest::Try { id: 0x0100, value };
        bench.ask(attempt).await.unwrap();
        assert!(bench.shown.announcement().unwrap().unsaved);
        bench.ask(ModuleRequest::Restart).await.unwrap();
        assert_eq!(bench.shown.settings[&0x0100], Value::Choice(0));
    }

    /// A bench that has read the settings of `module`.
    async fn watching(module: &Steering) -> Bench {
        let (mut bench, port) = Bench::plug_in();
        tokio::spawn(answer_everything(port, module.clone()));
        bench.until(Module::is_online).await;
        bench.ask(ModuleRequest::ReadSettings).await.unwrap();
        bench
    }

    fn attempt(curve: u8) -> ModuleRequest {
        ModuleRequest::Try {
            id: ACTIVE,
            value: Value::Choice(curve),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_try_explains_only_its_own_change() {
        let module = Steering::new();
        let mut bench = watching(&module).await;
        let reads = || module.0.lock().unwrap().reads;
        let before = reads();
        bench.ask(attempt(1)).await.unwrap();
        bench.ask(attempt(1)).await.unwrap();
        assert_eq!(reads(), before + 2, "only the two writes");
        assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(1));
        assert_eq!(bench.shown.saved[&ACTIVE], Value::Choice(0));

        // Trying the value already in use changes nothing, so the step of one is someone else's.
        module.meanwhile(&Request::Start(Routine::Save));
        bench.ask(attempt(1)).await.unwrap();
        assert_eq!(bench.shown.saved[&ACTIVE], Value::Choice(1));

        // Access is explained the same way, and only access being saved is noticed too.
        let before = reads();
        let access = Access::Car;
        bench
            .ask(ModuleRequest::SetAccess { access })
            .await
            .unwrap();
        assert_eq!(reads(), before + 1, "only the write");
        assert_eq!(bench.shown.saved_access, Some(Access::Modules));
        module.meanwhile(&Request::Start(Routine::Save));
        bench.until(|it| it.saved_access == Some(Access::Car)).await;

        // Two steps: only one of them is this one.
        module.choose(3);
        module.meanwhile(&Request::Start(Routine::Save));
        bench.ask(attempt(2)).await.unwrap();
        assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(2));
        assert_eq!(bench.shown.saved[&ACTIVE], Value::Choice(3));
    }

    /// A bench on K-CAN. `restarts` is asked before each frame from the laptop, by number, whether
    /// the module restarts and has its curve changed just then.
    async fn over_can(
        module: Steering,
        restarts: impl Fn(usize) -> bool + Send + 'static,
    ) -> Bench {
        let (hub, mut asked) = mpsc::channel(16);
        let state = State {
            client: "cancraft".into(),
            connection: Connection::Connected {
                address: String::new(),
                hub: HubInfo {
                    name: String::new(),
                    version: String::new(),
                    role: HubRole::Simulated,
                },
                buses: vec![BusStatus {
                    bus: Bus::Kcan,
                    link: Link::Up,
                    access: Access::Modules,
                    held_by: Some("cancraft".into()),
                    received: 0,
                    sent: 0,
                    errors: 0,
                    dropped: 0,
                }],
            },
            ..State::default()
        };
        let state = watch::channel(Arc::new(state)).1;
        let definitions = Arc::new([Definition::parse(STEERING).unwrap()]);
        let conversation = Conversation::over_can(Node::new(2), hub, state, definitions);
        let frames = conversation.frames.clone().unwrap();
        let announce = |module: &Steering| {
            module
                .0
                .lock()
                .unwrap()
                .module
                .announce(Surroundings::default())
                .unwrap()
        };
        frames.send(announce(&module)).await.unwrap();
        tokio::spawn(async move {
            let mut number = 0;
            while let Some(ToHub::Send { frames: sent }) = asked.recv().await {
                for frame in sent {
                    if restarts(number) {
                        module.meanwhile(&Request::Restart);
                        module.choose(3);
                        frames.send(announce(&module)).await.unwrap();
                    }
                    number += 1;
                    let around = Surroundings::default();
                    let data = frame.data.as_slice();
                    let heard = module.0.lock().unwrap().module.hear(frame.id, data, around);
                    for answer in heard {
                        frames.send(answer).await.unwrap();
                    }
                }
            }
        });
        let shown = Module::new(ModuleStatus::Asking);
        let mut bench = Bench {
            conversation,
            shown,
        };
        bench.until(Module::is_online).await;
        bench
    }

    #[tokio::test(start_paused = true)]
    async fn a_reading_that_spans_a_restart_is_not_believed() {
        let module = Steering::new();
        for _ in 0..5 {
            module
                .0
                .lock()
                .unwrap()
                .module
                .announce(Surroundings::default());
        }
        module.choose(1);
        // The curve in use and the saved one have been read by then.
        let mut bench = over_can(module, |number| number == 3).await;
        bench.ask(ModuleRequest::ReadSettings).await.unwrap();
        assert_eq!(bench.shown.announcement().unwrap().revision, 1);
        let active = |it: &Module| it.settings.get(&ACTIVE).cloned();
        assert_ne!(active(&bench.shown), Some(Value::Choice(1)));
        bench.until(|it| active(it) == Some(Value::Choice(3))).await;
    }

    const FIRST_CURVE: u16 = 0x0110;

    fn together(curve: u8) -> ModuleRequest {
        let definition = Definition::parse(STEERING).unwrap();
        let Kind::SteeringCurve { default } = &definition.setting(FIRST_CURVE).unwrap().kind else {
            panic!("not a curve");
        };
        let first = Value::SteeringCurve(default.clone());
        ModuleRequest::SaveTogether {
            values: vec![(ACTIVE, Value::Choice(curve)), (FIRST_CURVE, first)],
        }
    }

    #[tokio::test(start_paused = true)]
    async fn values_are_saved_together_or_not_at_all() {
        let module = Steering::new();
        let mut bench = watching(&module).await;
        bench.ask(together(1)).await.unwrap();
        assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(1));
        assert_eq!(bench.shown.saved[&ACTIVE], Value::Choice(1));
        assert!(!bench.shown.announcement().unwrap().unsaved);

        // One that makes no sense stops it before anything is sent.
        let before = module.0.lock().unwrap().reads;
        let values = vec![(ACTIVE, Value::Choice(2)), (ACTIVE, Value::Number(1.))];
        let refused = bench.ask(ModuleRequest::SaveTogether { values }).await;
        assert!(matches!(refused, Err(CommandError::Failed(_))));
        assert_eq!(module.0.lock().unwrap().reads, before);

        // Something else that a person has not decided to keep.
        bench.ask(attempt(3)).await.unwrap();
        let refused = bench.ask(together(2)).await;
        assert!(matches!(refused, Err(CommandError::Failed(_))));
        assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(3));
        assert_eq!(bench.shown.saved[&ACTIVE], Value::Choice(1));
    }

    /// At every frame between the first value being written and it being read back.
    #[tokio::test(start_paused = true)]
    async fn a_restart_part_way_saves_none_of_them() {
        for restart in 3..=10 {
            let mut bench = over_can(Steering::new(), move |number| number == restart).await;
            let refused = bench.ask(together(1)).await;
            assert!(matches!(refused, Err(CommandError::Failed(_))), "{restart}");
            bench.ask(ModuleRequest::ReadSettings).await.unwrap();
            assert_eq!(bench.shown.saved[&ACTIVE], Value::Choice(0), "{restart}");
            assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(0), "{restart}");
        }
    }

    /// Over USB it would still answer. Over K-CAN silence is what success looks like.
    #[tokio::test(start_paused = true)]
    async fn going_back_to_a_saved_listen_is_not_a_failure() {
        let module = Steering::new();
        for access in [Access::Listen, Access::Modules] {
            module.meanwhile(&Request::Write(uds::ACCESS, vec![access.code()]));
            if access == Access::Listen {
                module.meanwhile(&Request::Start(Routine::Save));
            }
        }
        let mut bench = over_can(module, |_| false).await;
        bench.ask(ModuleRequest::ReadSettings).await.unwrap();
        assert_eq!(bench.shown.saved_access, Some(Access::Listen));
        bench.ask(ModuleRequest::Revert).await.unwrap();
        assert!(bench.shown.settings.is_empty() && bench.shown.saved_access.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_restart_on_the_same_revision_is_read_again() {
        let module = Steering::new();
        for _ in 0..5 {
            module
                .0
                .lock()
                .unwrap()
                .module
                .announce(Surroundings::default());
        }
        let mut bench = watching(&module).await;
        bench.ask(attempt(1)).await.unwrap();
        module.meanwhile(&Request::Restart);
        module.choose(3);
        let revision = |module: &Module| module.announcement().unwrap().revision;
        assert_eq!(revision(&bench.shown), 1);
        bench.until(|it| it.settings.is_empty()).await;
        bench.until(|it| !it.settings.is_empty()).await;
        assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(3));
        assert_eq!(revision(&bench.shown), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reading_nobody_asked_for_is_tried_once() {
        let module = Steering::new();
        let mut bench = watching(&module).await;
        module.0.lock().unwrap().only_identity = true;
        module.choose(1);
        bench.until(|it| it.settings.is_empty()).await;
        assert!(bench.shown.saved.is_empty());
        let reads = module.0.lock().unwrap().reads;
        let quiet = tokio::time::sleep(Duration::from_secs(10));
        tokio::pin!(quiet);
        loop {
            tokio::select! {
                event = bench.conversation.events.recv() => {
                    bench.shown.apply(event.expect("the conversation ended"));
                }
                () = &mut quiet => break,
            }
        }
        assert_eq!(module.0.lock().unwrap().reads, reads);

        // The next change is a reason to try again.
        module.0.lock().unwrap().only_identity = false;
        module.choose(2);
        bench.until(|it| !it.settings.is_empty()).await;
        assert_eq!(bench.shown.settings[&ACTIVE], Value::Choice(2));
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_that_never_answers_is_silent_but_its_log_is_kept() {
        let (mut bench, mut port) = Bench::plug_in();
        port.write_all(b"invalid header: 0xffffffff\r\n<62F1*0000\n")
            .await
            .unwrap();
        bench
            .until(|module| module.status == ModuleStatus::Silent)
            .await;
        let log = ["invalid header: 0xffffffff", "[damaged] <62F1*0000"];
        assert_eq!(bench.shown.log, log);
        assert!(bench.ask(ModuleRequest::ReadSettings).await.is_err());
        assert_eq!(
            bench.ask(ModuleRequest::Identify).await,
            Err(CommandError::NoAnswer)
        );
    }

    #[test]
    fn a_restart_shows_in_the_counter() {
        let announce = |counter| Announcement {
            module_type: 2,
            version: cancraft_core::module::Version(0, 1, 0),
            access: Access::Modules,
            unsaved: false,
            revision: 0,
            faults: 0,
            counter,
        };
        for (before, now, expected) in [
            (7, 7, false),
            (7, 8, false),
            (7, 10, false),
            (255, 1, false),
            (7, 0, true),
            (255, 0, true),
            (200, 3, true),
        ] {
            let result = restarted(&announce(before), &announce(now));
            assert_eq!(result, expected, "{before} then {now}");
        }
    }
}
