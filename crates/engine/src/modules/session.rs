//! The one task that talks to a module, so requests never interleave.
//!
//! A session belongs to its entry in the engine. Dropping the entry ends the task and its
//! channels together, which is why nothing here checks whether an answer is still wanted.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use e87_core::can::{Access, CanId, Payload};
use e87_core::hub::ToHub;
use e87_core::module::uds::{self, Request, Response, Routine};
use e87_core::module::{ANNOUNCE_TIMEOUT_MS, Announcement, Definition, Node, Value};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout_at};

use super::install::{self, Firmware};
use super::line::{CanLine, Gone, Line, Said};
use super::{ModuleRequest, ModuleStatus, usb};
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
    Settings(BTreeMap<u16, Value>),
    Setting(u16, Value),
    Readings(BTreeMap<u16, Value>),
    Log(String),
    /// Sent after everything the job changed, so the caller sees the result when it is answered.
    Finished(Reply, Result<(), CommandError>),
}

/// The engine's end.
pub struct Session {
    jobs: mpsc::Sender<Job>,
    /// Absent for USB.
    frames: Option<mpsc::Sender<(CanId, Payload)>>,
    pub events: mpsc::Receiver<Event>,
    task: JoinHandle<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Session {
    pub fn over_can(node: Node, hub: mpsc::Sender<ToHub>, definitions: Arc<[Definition]>) -> Self {
        let (frames, heard) = mpsc::channel(256);
        let line = Line::Can(CanLine::new(node, hub, heard));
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
            settings_wanted: false,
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

enum Ended {
    /// The engine has no more use for this session.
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
    /// Someone has read the settings, so they are kept up to date from then on.
    settings_wanted: bool,
}

impl Talk {
    async fn over_can(mut self, mut line: Line) {
        // The hub coming or going replaces the whole session, so there is nothing to retry.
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
                    // Usually the cable. The engine ends this session when the port disappears.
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
        let silences = request
            == ModuleRequest::SetAccess {
                access: Access::Listen,
            };
        let replaces_settings = matches!(
            request,
            ModuleRequest::Revert | ModuleRequest::Defaults | ModuleRequest::Restart
        );
        let done = match request {
            ModuleRequest::Identify | ModuleRequest::Install { .. } => unreachable!(),
            ModuleRequest::ReadSettings => return self.read_settings(line, &definition).await,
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
                let answer = self.ask(line, &Request::Write(id, bytes)).await?;
                if answer.is_ok() {
                    self.tell(Event::Setting(id, value)).await;
                }
                answer
            }
            ModuleRequest::SetAccess { access } => {
                self.ask(line, &Request::Write(uds::ACCESS, vec![access.code()]))
                    .await?
            }
            ModuleRequest::Save => self.ask(line, &Request::Start(Routine::Save)).await?,
            ModuleRequest::Revert => self.ask(line, &Request::Start(Routine::Revert)).await?,
            ModuleRequest::Defaults => self.ask(line, &Request::Start(Routine::Defaults)).await?,
            ModuleRequest::Restart => self.ask(line, &Request::Restart).await?,
        };
        if let Err(problem) = done {
            return Ok(Err(problem));
        }
        // A module told to be silent cannot answer over K-CAN any more.
        if silences && matches!(line, Line::Can(_)) {
            return Ok(Ok(()));
        }
        // Whether anything is unsaved has probably changed, and so may every setting have.
        if let Err(problem) = self.identify_patiently(line).await? {
            return Ok(Err(problem));
        }
        if replaces_settings && self.settings_wanted {
            return self.read_settings(line, &definition).await;
        }
        Ok(Ok(()))
    }

    async fn read_settings(
        &mut self,
        line: &mut Line,
        definition: &Definition,
    ) -> Result<Result<(), CommandError>, Gone> {
        let wanted = definition
            .settings
            .iter()
            .flat_map(|setting| setting.ids().map(move |id| (id, &setting.kind)));
        let (values, problem) = self.read_all(line, wanted.collect()).await?;
        self.settings_wanted = true;
        self.tell(Event::Settings(values)).await;
        Ok(problem)
    }

    /// Reads what it can. One bad value must not hide the others, but an absent module ends it.
    async fn read_all(
        &mut self,
        line: &mut Line,
        wanted: Vec<(u16, &e87_core::module::Kind)>,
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
            // Anything that was only being tried is gone.
            self.tell(Event::Settings(BTreeMap::new())).await;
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
        self.settings_wanted = false;
        self.tell(Event::Settings(BTreeMap::new())).await;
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
    use e87_core::module::usb::{self as text, Line as UsbText};
    use e87_hub::simulated::module::{SimulatedModule, Surroundings};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};
    use tokio::sync::oneshot;

    use super::*;
    use crate::modules::Module;
    use crate::modules::line::UsbLine;

    const STEERING: &str = include_str!("../../../../modules/steering.toml");

    /// A session whose cable is a pipe, and what the engine would show.
    struct Bench {
        session: Session,
        shown: Module,
    }

    impl Bench {
        fn plug_in() -> (Self, DuplexStream) {
            let (ours, theirs) = duplex(4096);
            let definitions = Arc::new([Definition::parse(STEERING).unwrap()]);
            let session = Session::start(None, definitions, |mut talk| async move {
                let mut line = Line::Usb(UsbLine::new(ours));
                talk.meet(&mut line, None).await;
            });
            let shown = Module::new(ModuleStatus::Asking);
            (Self { session, shown }, theirs)
        }

        async fn until(&mut self, wanted: impl Fn(&Module) -> bool) {
            while !wanted(&self.shown) {
                let event = self.session.events.recv().await.expect("the session ended");
                self.shown.apply(event);
            }
        }

        async fn ask(&mut self, request: ModuleRequest) -> Result<(), CommandError> {
            let (reply, _answer) = oneshot::channel();
            self.session.ask(Job { request, reply });
            loop {
                let event = self.session.events.recv().await.expect("the session ended");
                if let Some((_, result)) = self.shown.apply(event) {
                    return result;
                }
            }
        }
    }

    /// Chats between answers, as a module logging to the same port does.
    async fn answer_everything(port: DuplexStream) {
        let definition = Definition::parse(STEERING).unwrap();
        let mut module = SimulatedModule::new(definition);
        let (reader, mut writer) = tokio::io::split(port);
        let mut lines = BufReader::new(reader).lines();
        writer.write_all(b"rst:0x1 (POWERON)\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            let UsbText::Request(request) = text::decode(&line) else {
                panic!("the laptop sent {line:?}");
            };
            let answer = module.answer(&request, Surroundings::default());
            let chat = format!("working on it\n{}", text::encode_response(&answer));
            writer.write_all(chat.as_bytes()).await.unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_module_on_usb_says_who_it_is_and_answers() {
        let (mut bench, port) = Bench::plug_in();
        tokio::spawn(answer_everything(port));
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
            version: e87_core::module::Version(0, 1, 0),
            access: Access::Modules,
            unsaved: false,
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
