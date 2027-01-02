//! Commands that return when something happens.

use std::collections::BTreeMap;
use std::future::Future;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use cancraft_engine::{Author, Connection, Engine, EntryNumber, HubInfo, Lasted, What, now_us};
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

pub async fn answer(
    engine: &Engine,
    number: EntryNumber,
    seconds: u64,
    as_json: bool,
) -> anyhow::Result<()> {
    let again = format!(
        "no answer yet. It is still on their screen: carry on with `cancraft wait answer {number}`"
    );
    let investigation = within(seconds, &again, async {
        let mut state = engine.state();
        loop {
            {
                let now = state.borrow_and_update();
                let investigation = now
                    .investigation
                    .as_ref()
                    .context("the investigation ended")?;
                match investigation.entry(number).map(|entry| &entry.what) {
                    Some(What::Ask { answer: None, .. }) => {}
                    Some(What::Ask { .. }) => return Ok(investigation.clone()),
                    _ => bail!("entry {number} is not a request"),
                }
            }
            state.changed().await?;
        }
    })
    .await?;
    let asked = investigation.entry(number).context("the entry has gone")?;
    let tries: Vec<_> = investigation.tries_at(number).collect();
    if as_json {
        return show::json(&serde_json::json!({ "request": asked, "tries": tries }));
    }
    println!("{}", show::entry_line(asked, &investigation));
    for marker in tries {
        println!("{}", show::entry_line(marker, &investigation));
    }
    Ok(())
}

pub async fn entry(
    engine: &Engine,
    after: Option<EntryNumber>,
    seconds: u64,
    as_json: bool,
) -> anyhow::Result<()> {
    let mut state = engine.state();
    let latest = |state: &cancraft_engine::State| {
        let investigation = state.investigation.as_ref()?;
        Some(investigation.entries.len() as EntryNumber)
    };
    let after = match after {
        Some(after) => after,
        None => latest(&state.borrow()).context("no investigation is open")?,
    };
    within(seconds, "the person added nothing", async {
        loop {
            {
                let now = state.borrow_and_update();
                let investigation = now
                    .investigation
                    .as_ref()
                    .context("the investigation ended")?;
                let finished = investigation.entries.iter().find(|entry| {
                    let held = matches!(
                        entry.what,
                        What::Marker {
                            lasted: Lasted::Ongoing,
                            ..
                        }
                    );
                    entry.number > after && entry.by == Author::Person && !held
                });
                if let Some(entry) = finished {
                    if as_json {
                        return show::json(entry);
                    }
                    println!("{}", show::entry_line(entry, investigation));
                    return Ok(());
                }
            }
            state.changed().await?;
        }
    })
    .await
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
    let state = state
        .wait_for(|state| {
            !matches!(
                state.connection,
                Connection::Connecting { problem: None, .. }
            )
        })
        .await?;
    match &state.connection {
        Connection::Connected { hub, .. } => Ok(hub.clone()),
        other => bail!("{}", show::connection(other)),
    }
}
