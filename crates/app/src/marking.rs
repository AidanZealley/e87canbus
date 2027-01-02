//! Marking when something happens in the car, by holding a key for as long as it lasts.

use std::time::Duration;

use cancraft_engine::{Command, Done, EntryNumber, Investigation, What};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{Context, Entity, Subscription, Window};
use tokio::sync::oneshot;

use crate::live::{Live, sentence};

/// What a quick tap lasts. An id may be sent only a few times a second, so a shorter marker could
/// end before the car has said anything.
const SHORTEST: Duration = Duration::from_millis(500);

/// The marker being made, if any.
pub struct Marking {
    live: Entity<Live>,
    /// The request someone chose to try. See [`Marking::trying`].
    chosen: Option<EntryNumber>,
    held: Option<Held>,
    _ended: Subscription,
}

struct Held {
    by: HeldBy,
    /// The folder name of the investigation it belongs to.
    investigation: String,
    /// Sending here is letting go. One task starts the marker, waits for that, then ends the
    /// marker, so it does not matter which comes first: the release or the engine's reply.
    /// Dropping it leaves the marker alone. It is closed from the other end if the marker could not
    /// be made.
    until: oneshot::Sender<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBy {
    /// Ends when the key comes up.
    Key,
    /// Ends at the next click.
    Click,
}

impl Marking {
    pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
        // Ending an investigation ends its markers, and the next investigation numbers its own from
        // 1.
        let _ended = cx.observe(&live, |this, live, cx| {
            let investigation = live.read(cx).state().investigation.as_ref();
            let open = investigation.map(|investigation| &investigation.info.name);
            if this
                .held
                .as_ref()
                .is_some_and(|held| Some(&held.investigation) != open)
            {
                this.held = None;
                cx.notify();
            }
        });
        Self {
            live,
            chosen: None,
            held: None,
            _ended,
        }
    }

    pub fn is_held(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| !held.until.is_closed())
    }

    /// Makes the next markers tries at this request.
    pub fn choose(&mut self, request: EntryNumber, cx: &mut Context<Self>) {
        self.chosen = Some(request);
        cx.notify();
    }

    /// The request that a marker made now is a try at: the chosen one while it is waiting for an
    /// answer, otherwise the only one it could be.
    pub fn trying(&self, investigation: &Investigation) -> Option<EntryNumber> {
        let waiting = investigation.unanswered().filter(|entry| {
            // Being asked for permission is nothing to try, and a target marks itself.
            matches!(&entry.what, What::Ask { frames, .. } if frames.is_empty())
                && investigation.led_by(entry.number).is_none()
        });
        let waiting: Vec<EntryNumber> = waiting.map(|entry| entry.number).collect();
        match (self.chosen, waiting.as_slice()) {
            (Some(chosen), waiting) if waiting.contains(&chosen) => Some(chosen),
            (_, [only]) => Some(*only),
            _ => None,
        }
    }

    pub fn press(&mut self, by: HeldBy, window: &mut Window, cx: &mut Context<Self>) {
        // A held key repeats, even when its marker failed.
        if self.is_held()
            || self
                .held
                .as_ref()
                .is_some_and(|held| held.by == HeldBy::Key)
        {
            return;
        }
        let live = self.live.read(cx);
        let open = live.state().investigation.as_ref();
        let Some(investigation) = open.filter(|it| it.is_recording()) else {
            let text = "Nothing is being recorded. Start under Investigations first.";
            window.push_notification(Notification::info(text), cx);
            return;
        };
        let investigation_name = investigation.info.name.clone();
        let ask = self.trying(investigation);
        let label = match ask {
            Some(ask) => format!("Try {}", investigation.tries_at(ask).count() + 1),
            None => "Marker".into(),
        };
        let start = live.run(
            Command::Mark {
                label,
                ask,
                ongoing: true,
            },
            cx,
        );
        let (until, released) = oneshot::channel::<()>();
        self.held = Some(Held {
            by,
            investigation: investigation_name,
            until,
        });
        cx.notify();
        let shortest = cx.background_executor().timer(SHORTEST);
        cx.spawn_in(window, async move |this, cx| {
            let marked = async {
                let Done::Added(entry) = start.await? else {
                    return Ok(());
                };
                shortest.await;
                if released.await.is_err() {
                    return Ok(());
                }
                let end = this.update(cx, |this, cx| {
                    this.live.read(cx).run(Command::EndMark { entry }, cx)
                });
                match end {
                    Ok(end) => end.await.map(drop),
                    Err(_) => Ok(()),
                }
            };
            let result = marked.await;
            let _ = this.update_in(cx, |_, window, cx| {
                if let Err(error) = result {
                    window.push_notification(Notification::error(sentence(&error)), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets go, if it was held this way.
    pub fn release(&mut self, by: HeldBy, cx: &mut Context<Self>) {
        if let Some(held) = self.held.take_if(|held| held.by == by) {
            // Nobody is listening if the marker could not be made.
            let _ = held.until.send(());
            cx.notify();
        }
    }
}
