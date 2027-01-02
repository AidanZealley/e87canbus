//! Commands that return when something happens.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use cancraft_engine::{
    Author, Connection, Engine, EntryNumber, HubInfo, Investigation, SavedInvestigation, What,
    now_us,
};
use tokio::time::timeout;

use crate::args::IdArg;
use crate::show;

/// A byte that changed this recently before a wait is taken to be always changing.
const BUSY_US: u64 = 2_500_000;

async fn within<T>(
    seconds: u64,
    what: &str,
    waiting: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    timeout(Duration::from_secs(seconds), waiting)
        .await
        .map_err(|_| anyhow!("waited {seconds} s: {what}"))?
}

/// Waits for an investigation that satisfies `ready`, or for this one to be closed.
async fn investigation(
    engine: &Engine,
    root: &Path,
    seconds: u64,
    nothing_yet: &str,
    since_us: u64,
    ready: impl Fn(&Investigation) -> bool,
) -> anyhow::Result<News> {
    let mut state = engine.state();
    let open = state.borrow().investigation.clone();
    let name = open.context("no investigation is open")?.info.name;
    let news = |investigation, closed| News {
        investigation,
        since_us,
        closed,
    };
    within(seconds, nothing_yet, async {
        loop {
            {
                let state = state.borrow_and_update();
                match &state.investigation {
                    Some(now) if now.info.name == name => {
                        // Halfway through a countdown they can neither be asked nor told anything.
                        if state.counting.is_none() && ready(now) {
                            return Ok(news(now.clone(), false));
                        }
                    }
                    _ => {
                        let saved = SavedInvestigation::read(root, &name)?;
                        return Ok(news(saved.investigation, true));
                    }
                }
            }
            state.changed().await?;
        }
    })
    .await
}

/// Until the person answers this, or writes something instead.
pub async fn answer(
    engine: &Engine,
    root: &Path,
    number: EntryNumber,
    seconds: u64,
) -> anyhow::Result<News> {
    let asked = engine.state().borrow().investigation.clone();
    let asked = asked.as_ref().and_then(|it| it.entry(number));
    let since_us = asked.context("the investigation ended")?.at_us;
    let nothing_yet = "no answer yet. It is still on their screen: carry on with `cancraft next`";
    investigation(engine, root, seconds, nothing_yet, since_us, |now| {
        now.news(since_us)
            .iter()
            .any(|(_, entry)| entry.number == number || matches!(entry.what, What::Note { .. }))
    })
    .await
}

/// Until the person has done anything. They may still be halfway through something else.
pub async fn next(
    engine: &Engine,
    root: &Path,
    since: Option<f64>,
    seconds: u64,
) -> anyhow::Result<News> {
    let mut state = engine.state();
    let opened = state.wait_for(|state| state.investigation.is_some());
    let nothing_yet = "no investigation is open yet: run this again";
    let open = within(seconds, nothing_yet, async { Ok(opened.await?.clone()) }).await?;
    let open = open.investigation.as_ref().context("it has ended")?;
    let since_us = match since {
        Some(since) => open.info.started_us + (since * 1e6).round() as u64,
        None => {
            let mine = open.entries.iter().filter(|it| it.by == Author::Agent);
            let mine = mine.map(|entry| entry.at_us).max();
            // What was done before it was reopened is no news.
            let earliest = open.info.ended_us.unwrap_or(open.info.started_us);
            mine.unwrap_or(earliest).max(earliest)
        }
    };
    let since = show::since(since_us, open);
    let nothing_yet = format!("nothing yet: carry on with `cancraft next --since {since}`");
    investigation(engine, root, seconds, &nothing_yet, since_us, |now| {
        !now.news(since_us).is_empty() && !now.is_marking()
    })
    .await
}

/// An investigation in which something has happened.
pub struct News {
    pub investigation: Investigation,
    pub since_us: u64,
    /// It ended, or was closed.
    pub closed: bool,
}

pub async fn change(
    engine: &Engine,
    ids: &[IdArg],
    bytes: &[usize],
    seconds: u64,
    as_json: bool,
) -> anyhow::Result<()> {
    let mut trace = engine.trace();
    let first = trace.borrow_and_update().clone();
    let started = now_us();
    let watched = |IdArg(bus, id): &IdArg, byte: &usize| match bytes {
        [] => first.rows.get(&(*bus, *id)).is_none_or(|row| {
            let changed = row.changed_us[*byte];
            changed == 0 || changed + BUSY_US < started
        }),
        bytes => bytes.contains(byte),
    };
    if let Some(id) = ids.iter().find(|id| !(0..8).any(|byte| watched(id, &byte))) {
        bail!("every byte of {id} is always changing: choose some with --bytes");
    }
    let changes = within(seconds, "nothing changed", async {
        loop {
            let changes: BTreeMap<_, _> = {
                let now = trace.borrow_and_update();
                ids.iter()
                    .filter_map(|id| {
                        let key = (id.0, id.1);
                        let row = now.rows.get(&key)?;
                        let before = first.rows.get(&key);
                        // By when it changed, because it may already have changed back.
                        let since = |byte: &usize| {
                            row.changed_us[*byte] > before.map_or(0, |it| it.changed_us[*byte])
                        };
                        let changed = before.is_none()
                            || (0..8).filter(|byte| watched(id, byte)).any(|it| since(&it));
                        let data = row.latest.frame.data;
                        changed.then_some((key, (before.map(|it| it.latest.frame.data), data)))
                    })
                    .collect()
            };
            if !changes.is_empty() {
                return Ok(changes);
            }
            trace.changed().await?;
        }
    })
    .await?;
    show::changed(&changes, &engine.state().borrow().messages, as_json)
}

/// Fails on the first problem instead of retrying, since someone is waiting at a terminal.
pub async fn connected(engine: &Engine) -> anyhow::Result<HubInfo> {
    let mut state = engine.state();
    let settled = state.wait_for(|state| {
        !matches!(
            state.connection,
            Connection::Connecting { problem: None, .. }
        )
    });
    // With no hub plugged in there is never an answer.
    let _ = tokio::time::timeout(Duration::from_secs(5), settled).await;
    match &engine.state().borrow().connection {
        Connection::Connected { hub, .. } => Ok(hub.clone()),
        other => bail!("{}", show::connection(other)),
    }
}
