use std::collections::BTreeSet;
use std::thread;
use std::time::{Duration, Instant};

use cancraft_core::can::{Bus, Frame, TimedFrame};
use cancraft_core::hub::ToHub;
use cancraft_core::module::is_module_id;
use tokio::sync::mpsc;

use crate::project::ProjectError;
use crate::recording::SavedInvestigation;

/// Frames due within one of these go to the hub together. Nothing in the car repeats faster than
/// every 10 ms.
const TICK: Duration = Duration::from_millis(5);
const REPORT_EVERY: Duration = Duration::from_millis(250);

/// A recording being sent to a bench, as though the car were there. Dropping it stops it within one
/// tick.
pub struct Playback {
    pub buses: BTreeSet<Bus>,
    /// How far into the recording it is, in microseconds. Closes at the end.
    position: mpsc::Receiver<u64>,
}

impl Playback {
    pub fn start(
        recording: &SavedInvestigation,
        buses: BTreeSet<Bus>,
        hub: mpsc::Sender<ToHub>,
    ) -> Result<Self, ProjectError> {
        let (reports, position) = mpsc::channel(1);
        let played = buses.clone();
        let frames = recording.frames(0..=u64::MAX)?;
        let frames = frames.filter(move |frame| belongs_to_the_car(frame, &played));
        thread::spawn(move || play(frames, &hub, &reports));
        Ok(Self { buses, position })
    }

    /// `None` once it has finished.
    pub async fn progress(&mut self) -> Option<u64> {
        self.position.recv().await
    }
}

/// Leaves out what the hub sent at the time, and our own modules, which are on the bench to speak
/// for themselves.
fn belongs_to_the_car(seen: &TimedFrame, buses: &BTreeSet<Bus>) -> bool {
    !seen.sent && buses.contains(&seen.frame.bus) && !is_module_id(seen.frame.id)
}

fn play(
    frames: impl Iterator<Item = TimedFrame>,
    hub: &mpsc::Sender<ToHub>,
    reports: &mpsc::Sender<u64>,
) {
    let mut frames = frames.peekable();
    let Some(first) = frames.peek().map(|frame| frame.at_us) else {
        return;
    };
    let started = Instant::now();
    let mut reported = started;
    while frames.peek().is_some() && !reports.is_closed() {
        let position = started.elapsed().as_micros() as u64;
        let mut due: Vec<Frame> = Vec::new();
        while let Some(next) = frames.next_if(|next| next.at_us.saturating_sub(first) <= position) {
            due.push(next.frame);
        }
        if !due.is_empty() && hub.blocking_send(ToHub::Play { frames: due }).is_err() {
            return;
        }
        if reported.elapsed() > REPORT_EVERY {
            reported = Instant::now();
            // The last report may not have been read yet, and the next one will do.
            let _ = reports.try_send(position);
        }
        thread::sleep(TICK);
    }
}
