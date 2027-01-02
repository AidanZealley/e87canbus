//! `cancraft`: what an agent in a terminal uses to join the investigation open in the app.
//!
//! Each command joins the running engine, does one thing and leaves. Everything is checked by the
//! engine, so nothing here decides what an agent may do.

mod args;
mod show;
mod wait;

use std::collections::BTreeSet;
use std::env::current_dir;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use args::{Action, FrameArg, FunctionAction, IdArg, MessageAction, Options};
use cancraft_core::action::{self, WHILE_STABILITY_CONTROL_WORKS};
use cancraft_core::can::{Access, Bus};
use cancraft_core::catalogue::{Actions, CarAction, Confidence, Messages};
use cancraft_core::hub::RepeatingFrame;
use cancraft_engine::compare::{Try, compare};
use cancraft_engine::narrow::{Narrowing, narrow};
use cancraft_engine::{
    CarKind, Command, Countdown, Done, Engine, EntryNumber, Investigation, Project,
    SavedInvestigation, What, now_us,
};
use clap::Parser;
use wait::News;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    let root = Project::find(&current_dir()?).context("run this inside the project folder")?;
    let json = options.json;
    match options.action {
        // These read files, so they work with nothing running.
        Action::Investigations => show::investigations(&Engine::saved_investigations(&root)?, json),
        Action::Log {
            investigation,
            after,
        } => show::log(
            &saved(&root, investigation).await?.investigation,
            after,
            json,
        ),
        Action::Compare {
            entries,
            investigation,
            all,
        } => run_compare(&root, entries, investigation, all, json).await,
        Action::History {
            id,
            entries,
            investigation,
        } => history(&root, id, entries, investigation, json).await,
        Action::Narrow { investigation } => {
            let recording = saved(&root, investigation).await?;
            let narrowing = narrowed(&recording).await?;
            if json {
                return show::json(&narrowing);
            }
            let messages = names(&root, &recording).await?;
            show::narrowing(&narrowing, &messages);
            Ok(())
        }
        Action::Function {
            action:
                FunctionAction::Copy {
                    id,
                    name,
                    investigation,
                },
        } => copy(&root, id, name, investigation).await,
        Action::Serve { hub } => serve(root, hub).await,
        action => run(&joined(&root).await?, &root, action, json).await,
    }
}

/// Joins the open app. An engine that lived only as long as one command could not hold an
/// investigation.
async fn joined(root: &Path) -> anyhow::Result<Engine> {
    let engine = Engine::join(root).await?;
    engine.context("nothing is running: open the app, or leave `cancraft serve` running")
}

async fn run(engine: &Engine, root: &Path, action: Action, json: bool) -> anyhow::Result<()> {
    match action {
        Action::Status => show::status(&engine.state().borrow(), json),
        Action::Trace { ids, bus, unknown } => {
            let wanted = |id: IdArg| {
                (ids.is_empty() || ids.contains(&id)) && bus.is_none_or(|bus| bus == id.0)
            };
            let (state, trace) = (engine.state(), engine.trace());
            show::trace(&trace.borrow(), &state.borrow(), wanted, unknown, json)
        }
        Action::Start { title, goal } => {
            engine
                .run(Command::StartInvestigation { title, goal })
                .await?;
            let state = engine.state().borrow().clone();
            let investigation = state
                .investigation
                .as_ref()
                .context("the investigation ended at once")?;
            println!("recording to investigations/{}", investigation.info.name);
            Ok(())
        }
        Action::Reopen { investigation } => {
            let investigation = match investigation {
                Some(name) => name,
                None => saved(root, None).await?.investigation.info.name,
            };
            done(engine, Command::Reopen { investigation }).await
        }
        Action::End => done(engine, Command::EndInvestigation).await,
        Action::Note { text } => added(engine, Command::Note { text }).await,
        Action::Finding { text, ids } => {
            let ids = ids.iter().map(|id| (id.0, id.1)).collect();
            added(engine, Command::Finding { text, ids }).await
        }
        Action::Mark {
            label,
            ask,
            seconds,
            at,
        } => match at {
            Some(at) => {
                let started_us = open(engine)?.info.started_us;
                let from_us = later(started_us, at);
                let until_us = later(from_us, seconds.unwrap_or_default());
                let when = Try { from_us, until_us };
                added(engine, Command::MarkAt { label, when }).await
            }
            None => mark(engine, label, ask, seconds).await,
        },
        Action::Move { marker, by } => {
            let investigation = open(engine)?;
            let entry = investigation
                .entry(marker)
                .context("there is no such entry")?;
            let now = investigation.when(entry).map_err(anyhow::Error::msg)?;
            let when = Try {
                from_us: later(now.from_us, by),
                until_us: later(now.until_us, by),
            };
            let entry = marker;
            added(engine, Command::MoveMark { entry, when }).await
        }
        Action::Ask {
            text,
            expect,
            why,
            times,
            seconds,
            between,
            from_middle,
            settings,
            send,
            timeout,
        } => {
            let countdown = seconds.map(|seconds| {
                let ms = (seconds * 1000.).round() as u32;
                match <[String; 2]>::try_from(between) {
                    Ok([low, high]) => Countdown::Follow {
                        seconds: seconds.round() as u32,
                        low,
                        high,
                        from_middle,
                    },
                    Err(_) if settings.is_empty() => Countdown::Hold { times, hold_ms: ms },
                    Err(_) => Countdown::Settings {
                        settings,
                        each_ms: ms,
                    },
                }
            });
            let ask = Command::Ask {
                text,
                frames: send.iter().map(|frame| frame.0).collect(),
                expects: expect.map(Into::into),
                why,
                countdown,
            };
            let entry = add(engine, ask).await?;
            let news = wait::answer(engine, root, entry, timeout).await?;
            report(root, news, json).await
        }
        Action::Next { since, timeout } => {
            let news = wait::next(engine, root, since, timeout).await?;
            report(root, news, json).await
        }
        Action::Watch {
            ids,
            bytes,
            timeout,
        } => wait::change(engine, &ids, &bytes, timeout, json).await,
        Action::Test {
            expect,
            entries,
            why,
        } => {
            let (expects, of) = (expect.into(), entries);
            added(engine, Command::Test { expects, of, why }).await
        }
        Action::Highlight { ids } => {
            let ids: BTreeSet<_> = ids.iter().map(|id| (id.0, id.1)).collect();
            let count = ids.len();
            done(engine, Command::Highlight { ids }).await?;
            println!("{count} highlighted in the app");
            Ok(())
        }
        Action::Send { frames } => {
            let frames = frames.iter().map(|frame| frame.0).collect();
            sent(engine, Command::Send { frames }).await
        }
        Action::Repeat { frames, every } => {
            let repeat = |frame: &FrameArg| RepeatingFrame {
                frame: frame.0,
                every_ms: every,
            };
            let frames = frames.iter().map(repeat).collect();
            sent(engine, Command::SetRepeating { frames }).await
        }
        Action::Quiet => {
            for bus in Bus::ALL {
                let access = Access::Listen;
                engine.run(Command::SetAccess { bus, access }).await?;
            }
            Ok(())
        }
        Action::Connect { address } => connect(engine, address).await,
        Action::Message { action } => message(engine, action).await,
        Action::Function { action } => function(engine, root, action, json).await,
        Action::Investigations
        | Action::Log { .. }
        | Action::Compare { .. }
        | Action::History { .. }
        | Action::Narrow { .. }
        | Action::Serve { .. } => unreachable!("handled before joining"),
    }
}

fn open(engine: &Engine) -> anyhow::Result<Investigation> {
    let open = engine.state().borrow().investigation.clone();
    open.context("no investigation is open")
}

/// Earlier when negative.
fn later(at_us: u64, seconds: f64) -> u64 {
    at_us.saturating_add_signed((seconds * 1e6).round() as i64)
}

async fn done(engine: &Engine, command: Command) -> anyhow::Result<()> {
    engine.run(command).await?;
    Ok(())
}

async fn add(engine: &Engine, command: Command) -> anyhow::Result<EntryNumber> {
    match engine.run(command).await? {
        Done::Added(entry) => Ok(entry),
        Done::Done => bail!("the engine did not say which entry it added"),
    }
}

async fn added(engine: &Engine, command: Command) -> anyhow::Result<()> {
    println!("entry {}", add(engine, command).await?);
    Ok(())
}

/// The hub refuses a moment after the engine has accepted, so give it that moment.
async fn sent(engine: &Engine, command: Command) -> anyhow::Result<()> {
    engine.run(command).await?;
    let mut state = engine.state();
    let refused = state.wait_for(|state| state.refusal.is_some());
    if let Ok(state) = tokio::time::timeout(Duration::from_millis(300), refused).await {
        bail!(
            "the hub refused: {}",
            state?.refusal.as_deref().unwrap_or_default()
        );
    }
    Ok(())
}

async fn mark(
    engine: &Engine,
    label: String,
    ask: Option<EntryNumber>,
    seconds: Option<f64>,
) -> anyhow::Result<()> {
    let ongoing = seconds.is_some();
    let entry = add(
        engine,
        Command::Mark {
            label,
            ask,
            ongoing,
        },
    )
    .await?;
    println!("entry {entry}");
    if let Some(seconds) = seconds {
        tokio::time::sleep(Duration::try_from_secs_f64(seconds)?).await;
        engine.run(Command::EndMark { entry }).await?;
    }
    Ok(())
}

async fn connect(engine: &Engine, address: String) -> anyhow::Result<()> {
    engine.run(Command::Connect { address }).await?;
    let hub = wait::connected(engine).await?;
    println!("connected to {hub}");
    Ok(())
}

async fn message(engine: &Engine, action: MessageAction) -> anyhow::Result<()> {
    match action {
        MessageAction::List => {
            show::messages(&engine.state().borrow().messages);
            Ok(())
        }
        MessageAction::Show { id } => {
            let state = engine.state().borrow().clone();
            let message = state.messages.get(id.0, id.1).cloned();
            let messages = vec![message.with_context(|| format!("{id} is not known"))?];
            print!("{}", Messages { messages }.to_toml()?);
            Ok(())
        }
        MessageAction::Save => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text)?;
            let Messages { messages } = Messages::parse(&text)?;
            ensure!(!messages.is_empty(), "expected [[message]] tables on stdin");
            for message in messages {
                println!("saved {}", IdArg(message.bus, message.id));
                engine.run(Command::SaveMessage { message }).await?;
            }
            Ok(())
        }
        MessageAction::Remove { id } => {
            let IdArg(bus, id) = id;
            done(engine, Command::RemoveMessage { bus, id }).await
        }
    }
}

/// Prints what a button would send to do what was tried. Checked and named before it is proposed.
async fn copy(
    root: &Path,
    id: IdArg,
    name: Option<String>,
    investigation: Option<String>,
) -> anyhow::Result<()> {
    ensure!(id.0 == Bus::Kcan, "a button pad is only on K-CAN");
    let recording = saved(root, investigation).await?;
    let press = recording.press(id.1);
    let mut sequence = press.map_err(|why| anyhow::anyhow!("nothing to copy: {why}"))?;
    sequence.blocked_when = Some(WHILE_STABILITY_CONTROL_WORKS);
    let messages = names(root, &recording).await?;
    let known = messages.get(id.0, id.1).map(|it| it.name.clone());
    let name = name.or(known);
    let name = name.with_context(|| format!("{id} has no name, so give one with --name"))?;
    let action = CarAction {
        confidence: Confidence::Likely,
        evidence: vec![recording.investigation.info.name.clone()],
        action: action::Action {
            key: Actions::default().free_key(&name),
            name,
            description: String::new(),
            sequence,
        },
    };
    let actions = vec![action];
    print!("{}", Actions { actions }.to_toml()?);
    Ok(())
}

async fn function(
    engine: &Engine,
    root: &Path,
    action: FunctionAction,
    json: bool,
) -> anyhow::Result<()> {
    match action {
        FunctionAction::List => {
            show::functions(&engine.state().borrow().actions);
            Ok(())
        }
        FunctionAction::Copy { .. } => unreachable!("works with nothing running"),
        FunctionAction::Propose { text, timeout } => {
            let mut written = String::new();
            std::io::stdin().read_to_string(&mut written)?;
            let Actions { actions } = Actions::parse(&written)?;
            let [action] = <[CarAction; 1]>::try_from(actions)
                .ok()
                .context("expected one [[action]] table on stdin")?;
            let entry = add(engine, Command::Propose { text, action }).await?;
            let news = wait::answer(engine, root, entry, timeout).await?;
            report(root, news, json).await
        }
    }
}

/// Owns the files and the hub connection for as long as it runs, as the app otherwise would.
async fn serve(root: PathBuf, hub: String) -> anyhow::Result<()> {
    let engine = Engine::start_unattended(Project::open(root)?);
    engine.run(Command::Connect { address: hub }).await?;
    println!("ready: other cancraft commands now work. Stop with Ctrl-C");
    let mut state = engine.state();
    let mut shown = String::new();
    loop {
        let now = show::connection(&state.borrow_and_update().connection);
        if now != shown {
            println!("{now}");
            shown = now;
        }
        tokio::select! {
            changed = state.changed() => changed?,
            stop = stopped() => break stop?,
        }
    }
    drop(engine);
    // Wait for the engine to finish its files.
    while state.changed().await.is_ok() {}
    Ok(())
}

async fn stopped() -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        interrupted = tokio::signal::ctrl_c() => interrupted,
        _ = terminate.recv() => Ok(()),
    }
}

/// The named investigation, or the open one, or the latest.
async fn saved(root: &Path, name: Option<String>) -> anyhow::Result<SavedInvestigation> {
    let name = match name {
        Some(name) => name,
        None => {
            let engine = Engine::join(root).await?;
            let open = engine.and_then(|engine| {
                let state = engine.state();
                let open = state.borrow().investigation.as_ref()?.info.name.clone();
                Some(open)
            });
            match open {
                Some(open) => open,
                None => {
                    let investigations = Engine::saved_investigations(root)?;
                    let latest = investigations.first();
                    let latest = latest.context("there are no investigations yet")?;
                    latest.name.clone()
                }
            }
        }
    };
    Ok(SavedInvestigation::read(root, &name)?)
}

/// What is known about the car that was recorded. It comes from the project's files, so it is right
/// even when nothing is running. Only the running engine knows what was found in a fake car.
async fn names(root: &Path, recording: &SavedInvestigation) -> anyhow::Result<Messages> {
    let car = recording.investigation.info.car;
    if car.is_real() {
        return Ok(Project::known_messages(root)?);
    }
    let engine = Engine::join(root).await?;
    let state = engine.map(|engine| engine.state().borrow().clone());
    match state.filter(|state| state.car() == car) {
        Some(state) => Ok(state.messages.clone()),
        None if car == CarKind::Practice => Ok(Messages::default()),
        None => Ok(Project::known_messages(root)?),
    }
}

async fn narrowed(recording: &SavedInvestigation) -> anyhow::Result<Narrowing> {
    if recording.investigation.is_recording() {
        settle(recording.investigation.marked().into_iter()).await;
    }
    Ok(narrow(
        recording.follow()?.catch_up()?,
        &recording.investigation,
    ))
}

/// What the person did and where that leaves the search.
async fn report(root: &Path, news: News, json: bool) -> anyhow::Result<()> {
    let News {
        investigation,
        since_us,
        closed,
    } = news;
    let recording = SavedInvestigation::read(root, &investigation.info.name)?;
    let narrowing = narrowed(&recording).await?;
    let messages = names(root, &recording).await?;
    show::news(
        &investigation,
        since_us,
        closed,
        &narrowing,
        &messages,
        json,
    )
}

async fn run_compare(
    root: &Path,
    entries: Vec<EntryNumber>,
    name: Option<String>,
    all: bool,
    json: bool,
) -> anyhow::Result<()> {
    let recording = saved(root, name).await?;
    let entries = match entries.as_slice() {
        [] => vec![latest_request(&recording)?],
        _ => entries,
    };
    let tries = recording
        .investigation
        .tries(&entries)
        .map_err(anyhow::Error::msg)?;
    let times: Vec<Try> = tries.iter().map(|(_, when)| *when).collect();
    if recording.investigation.is_recording() {
        settle(times.iter().copied()).await;
    }
    let first = times.iter().map(|it| it.from_us).min().unwrap_or(0);
    let last = times.iter().map(|it| it.until_us).max().unwrap_or(0);
    let nearby = first.saturating_sub(NEARBY_US)..=last + NEARBY_US;
    let marked = recording.investigation.marked();
    let found = compare(recording.frames(nearby)?, &times, &marked);
    let messages = names(root, &recording).await?;
    show::comparison(
        &found,
        &tries,
        &recording.investigation,
        &messages,
        all,
        json,
    )
}

/// How much traffic on either side of the tries shows what is normal. More takes longer to read,
/// and the car may have been doing something else by then.
const NEARBY_US: u64 = 120_000_000;

/// With nothing named, the most recent request that has been tried is almost always meant.
fn latest_request(recording: &SavedInvestigation) -> anyhow::Result<EntryNumber> {
    let investigation = &recording.investigation;
    let tried = |number| investigation.tries_at(number).next().is_some();
    investigation
        .entries
        .iter()
        .rev()
        .find(|entry| matches!(entry.what, What::Ask { .. }) && tried(entry.number))
        .map(|entry| entry.number)
        .context("no request has been tried yet: name the markers to compare")
}

/// What something left behind only shows in the frames after it.
async fn settle(tries: impl Iterator<Item = Try>) {
    let last = tries.map(|it| it.until_us).max().unwrap_or(0);
    let ready = last + 2_000_000;
    tokio::time::sleep(Duration::from_micros(ready.saturating_sub(now_us()))).await;
}

async fn history(
    root: &Path,
    id: IdArg,
    entries: Vec<EntryNumber>,
    name: Option<String>,
    json: bool,
) -> anyhow::Result<()> {
    let recording = saved(root, name).await?;
    let tries = recording
        .investigation
        .tries(&entries)
        .map_err(anyhow::Error::msg)?;
    // A little either side shows what it changed from and to.
    let near = |at_us: u64| {
        let wide = 1_000_000;
        tries.is_empty()
            || tries
                .iter()
                .any(|(_, it)| it.from_us <= at_us + wide && at_us <= it.until_us + wide)
    };
    let frames = recording
        .frames(0..=u64::MAX)?
        .filter(|it| (it.frame.bus, it.frame.id) == (id.0, id.1) && near(it.at_us));
    let messages = names(root, &recording).await?;
    show::history(frames, id, &recording.investigation, &messages, json)
}
