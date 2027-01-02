//! The open investigation's recording, narrowed down by its tests.
//!
//! [`narrow`] does the work. This keeps reading the recording as it grows, works the answer out
//! again, and picks what to draw for whatever the person is looking at.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cancraft_engine::compare::Try;
use cancraft_engine::narrow::{Expects, History, Narrowed, Narrowing, Step, narrow};
use cancraft_engine::{EntryNumber, Follower, Investigation, SavedInvestigation, State};
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, WeakEntity};
use tokio::sync::watch;

use crate::known::Key;
use crate::live::Live;

/// How soon a new id or the rest of a try appears.
const AGAIN: Duration = Duration::from_secs(1);
/// How much is shown on either side of a try.
const AROUND_US: u64 = 3_000_000;
/// More rows than this are only counted.
const ROWS: usize = 24;
/// The most changes drawn in one row. More would only be a solid block.
const POINTS: u64 = 400;

/// What the person is looking at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Chosen {
    /// Whatever happened last.
    #[default]
    Latest,
    /// The test's entry, and which try at it. Its place among the steps can change.
    Step(EntryNumber, usize),
    /// One id, from the start.
    Id(Key),
}

pub struct Hunt {
    state: Arc<State>,
    chosen: Chosen,
    found: Found,
    /// Says that there is something to work out again.
    changed: watch::Sender<()>,
}

/// There is another step, or one that was waiting has happened.
pub struct Arrived;

impl EventEmitter<Arrived> for Hunt {}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub narrowing: Narrowing,
    pub evidence: Evidence,
    /// Why the recording could not be read.
    pub problem: Option<String>,
}

/// What ids did over some time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Evidence {
    /// The step this is about, by its place among them. `None` when it is about one id.
    pub step: Option<usize>,
    pub between: Range<u64>,
    /// How much of that has been recorded.
    pub heard_us: u64,
    pub rows: Vec<Row>,
    /// How many more rows there would be.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: Key,
    /// When its value changed, and to what, from 0 for its lowest to 1.
    pub points: Vec<(u64, f32)>,
}

impl Hunt {
    pub fn follow(live: &Entity<Live>, project: PathBuf, cx: &mut App) -> Entity<Self> {
        let state = live.read(cx).state().clone();
        cx.new(|cx: &mut Context<Self>| {
            cx.observe(live, |this, live, cx| {
                let latest = live.read(cx).state().clone();
                let before = std::mem::replace(&mut this.state, latest);
                let said = |state: &State| {
                    let open = state.investigation.as_ref();
                    open.map(|it| (it.info.name.clone(), it.entries.clone()))
                };
                if said(&before) != said(&this.state) {
                    this.changed.send_replace(());
                }
            })
            .detach();
            let (changed, changes) = watch::channel(());
            cx.spawn(async move |this, cx| keep_up(this, project, changes, cx).await)
                .detach();
            Self {
                state,
                chosen: Chosen::default(),
                found: Found::default(),
                changed,
            }
        })
    }

    pub fn found(&self) -> &Found {
        &self.found
    }

    pub fn chosen(&self) -> Chosen {
        self.chosen
    }

    pub fn choose(&mut self, chosen: Chosen, cx: &mut Context<Self>) {
        self.chosen = chosen;
        self.changed.send_replace(());
        cx.notify();
    }

    fn show(&mut self, found: Found, cx: &mut Context<Self>) {
        if self.found != found {
            let steps = |found: &Found| {
                let steps = found.narrowing.steps.iter();
                steps.map(|step| step.when.is_some()).collect::<Vec<_>>()
            };
            if steps(&self.found) != steps(&found) {
                cx.emit(Arrived);
            }
            self.found = found;
            cx.notify();
        }
    }
}

/// The only writer of what was found, for as long as the entity lives.
async fn keep_up(
    this: WeakEntity<Hunt>,
    project: PathBuf,
    mut changes: watch::Receiver<()>,
    cx: &mut AsyncApp,
) {
    let mut reading: Option<(String, Follower)> = None;
    loop {
        let asked = this.update(cx, |this, _| {
            let investigation = this.state.investigation.clone();
            investigation.map(|investigation| (investigation, this.chosen))
        });
        let found = match asked {
            Err(_) => return,
            Ok(None) => {
                reading = None;
                // The next one numbers its own entries.
                let _ = this.update(cx, |this, _| this.chosen = Chosen::default());
                Found::default()
            }
            Ok(Some((investigation, chosen))) => {
                let (project, before) = (project.clone(), reading.take());
                let work = cx.background_spawn(async move {
                    let mut reading = before.filter(|(name, _)| *name == investigation.info.name);
                    let found = find(&project, &mut reading, &investigation, chosen);
                    (reading, found)
                });
                let found;
                (reading, found) = work.await;
                found
            }
        };
        if this.update(cx, |this, cx| this.show(found, cx)).is_err() {
            return;
        }
        tokio::select! {
            changed = changes.changed() => if changed.is_err() { return },
            () = cx.background_executor().timer(AGAIN), if reading.is_some() => {}
        }
    }
}

fn find(
    project: &Path,
    reading: &mut Option<(String, Follower)>,
    investigation: &Investigation,
    chosen: Chosen,
) -> Found {
    let name = &investigation.info.name;
    let mut read = || {
        let follower = match reading {
            Some((_, follower)) => follower,
            None => {
                let follower = SavedInvestigation::read(project, name)?.follow()?;
                &mut reading.insert((name.clone(), follower)).1
            }
        };
        let history = follower.catch_up()?;
        let narrowing = narrow(history, investigation);
        let evidence = evidence(history, &narrowing, investigation, chosen);
        Ok::<_, cancraft_engine::ProjectError>((narrowing, evidence))
    };
    match read() {
        Ok((narrowing, evidence)) => Found {
            narrowing,
            evidence,
            problem: None,
        },
        Err(error) => Found {
            problem: Some(error.to_string()),
            ..Found::default()
        },
    }
}

/// The step that is looked at, by its place among them.
pub fn looked_at(steps: &[Step], chosen: Chosen) -> Option<usize> {
    let chosen = match chosen {
        Chosen::Step(test, number) => steps
            .iter()
            .position(|step| (step.test, step.number) == (test, number)),
        Chosen::Latest | Chosen::Id(_) => None,
    };
    let latest = || steps.iter().rposition(|step| step.when.is_some());
    chosen.or_else(latest)
}

fn evidence(
    history: &History,
    narrowing: &Narrowing,
    investigation: &Investigation,
    chosen: Chosen,
) -> Evidence {
    if let Chosen::Id(key) = chosen {
        let between = investigation.info.started_us..history.last_us();
        let id = narrowing.ids.iter().find(|id| (id.bus, id.id) == key);
        return Evidence {
            step: None,
            heard_us: between.end,
            rows: id
                .map(|id| row(history, id, &between))
                .into_iter()
                .collect(),
            between,
            more: 0,
        };
    }
    let Some(place) = looked_at(&narrowing.steps, chosen) else {
        return Evidence::default();
    };
    let step = narrowing.steps[place];
    let Some(Try { from_us, until_us }) = step.when else {
        return Evidence {
            step: Some(place),
            ..Evidence::default()
        };
    };
    let between = match step.expects {
        Expects::Quiet => from_us..until_us,
        Expects::Change | Expects::NoChange => {
            from_us.saturating_sub(AROUND_US)..until_us + AROUND_US
        }
    };
    let came_in = narrowing.ids.iter().filter(|id| has_reached(id, place));
    let mut came_in: Vec<&Narrowed> = came_in.collect();
    came_in.sort_by_key(|id| match step.expects {
        // What changes by itself is what this step shows.
        Expects::Quiet => (false, !id.restless),
        Expects::Change | Expects::NoChange => {
            (id.out.is_some_and(|out| out.step == place), id.restless)
        }
    });
    let more = came_in.len().saturating_sub(ROWS);
    came_in.truncate(ROWS);
    Evidence {
        step: Some(place),
        rows: came_in
            .iter()
            .map(|id| row(history, id, &between))
            .collect(),
        between,
        heard_us: history.last_us(),
        more,
    }
}

/// Whether an id was still possible when a step began.
pub fn has_reached(id: &Narrowed, step: usize) -> bool {
    id.out.is_none_or(|out| out.step >= step)
}

/// Draws the bits that matter or, when none do, all of them, to show why they do not.
fn row(history: &History, id: &Narrowed, between: &Range<u64>) -> Row {
    let mask = if id.mask == 0 { u64::MAX } else { id.mask };
    let values = history.values(id.bus, id.id, mask, between.clone());
    let heights: BTreeSet<u64> = values.iter().map(|(_, value)| *value).collect();
    let heights: Vec<u64> = heights.into_iter().collect();
    let most = heights.len().saturating_sub(1).max(1) as f32;
    let apart = (between.end - between.start) / POINTS;
    let mut points: Vec<(u64, f32)> = Vec::new();
    for (at_us, value) in values {
        let height = heights.partition_point(|it| *it < value) as f32 / most;
        let crowded = points.len() > POINTS as usize / 2;
        match points.last_mut() {
            // The last of several that would share a pixel is where it ends up.
            Some(last) if crowded && at_us - last.0 < apart => last.1 = height,
            _ => points.push((at_us, height)),
        }
    }
    Row {
        key: (id.bus, id.id),
        points,
    }
}
