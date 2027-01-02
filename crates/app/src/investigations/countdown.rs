//! Being led through a request: what to do now, large enough to see from the driver's seat, and a
//! sound at each start and stop.

use std::time::Duration;

use cancraft_engine::narrow::Expects;
use cancraft_engine::{
    Command, Countdown, Counting, Cue, Doing, EntryNumber, Investigation, What, now_us,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Task, Window, div, px, relative, rems,
};

use super::Investigations;
use super::target::target;
use crate::look::{self, Look as _, between, button};

/// Sounds as each try starts and ends, and at each new setting. Dropping it is silence.
pub(super) fn sound(
    plan: Countdown,
    counting: Counting,
    window: &mut Window,
    cx: &mut Context<Investigations>,
) -> Task<()> {
    cx.spawn_in(window, async move |_, cx| {
        let mut before = (Doing::GetReady, None);
        while let Some(cue) = plan.cue(counting.started_us, now_us()) {
            let (setting, left_us) = match &plan {
                Countdown::Settings { each_ms, .. } if cue.doing == Doing::Now => {
                    let each_us = u64::from(*each_ms) * 1000;
                    // The last moment of a setting belongs to it, and the next one is a whole one.
                    (plan.target(cue.into_us), (cue.left_us - 1) % each_us + 1)
                }
                _ => (None, cue.left_us),
            };
            let now = (cue.doing, setting);
            if now != before && cue.doing != Doing::GetReady {
                let _ = cx.update(|window, _| window.play_system_bell());
            }
            before = now;
            let left = Duration::from_micros(left_us);
            cx.background_executor().timer(left).await;
        }
    })
}

/// `3 times, 2 s each`.
pub(super) fn plan(countdown: &Countdown) -> String {
    match countdown {
        Countdown::Hold { times: 1, hold_ms } => {
            format!("Once, for {} s", f64::from(*hold_ms) / 1000.)
        }
        Countdown::Hold { times, hold_ms } => {
            format!("{times} times, {} s each", f64::from(*hold_ms) / 1000.)
        }
        Countdown::Follow { seconds, .. } => {
            format!("Keep up with a target on the screen for {seconds} s, as well as you can")
        }
        Countdown::Settings { settings, each_ms } => {
            let settings: Vec<String> = settings.iter().map(i32::to_string).collect();
            let seconds = f64::from(*each_ms) / 1000.;
            format!("Go to {}, {seconds} s each", settings.join(", "))
        }
    }
}

fn word(doing: Doing, plan: &Countdown, expects: Option<Expects>) -> &'static str {
    match (doing, plan) {
        (Doing::GetReady, Countdown::Settings { .. }) => "Start at",
        (Doing::GetReady, _) => "Get ready",
        (Doing::Now, Countdown::Follow { .. }) => "Follow",
        (Doing::Now, Countdown::Settings { .. }) => "Set it to",
        (Doing::Now, Countdown::Hold { .. }) if expects == Some(Expects::Quiet) => "Touch nothing",
        (Doing::Now, Countdown::Hold { .. }) => "Hold",
        (Doing::LetGo, Countdown::Hold { .. }) if expects != Some(Expects::Quiet) => "Let go",
        (Doing::LetGo, _) => "Done",
    }
}

impl Investigations {
    /// Follows the countdown with sound, in the window that was in use when it began.
    pub(super) fn match_sound(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state().clone();
        if self.counting == state.counting {
            return;
        }
        self.counting = state.counting;
        self.sound = state.counting.and_then(|counting| {
            let plan = state.investigation.as_ref()?.countdown(counting.ask)?;
            let plan = plan.clone();
            let here = window.is_window_active();
            here.then(|| sound(plan, counting, window, cx))
        });
    }

    /// Takes the place of the search. Nothing when none is under way.
    pub(super) fn render_countdown(
        &self,
        counting: Counting,
        investigation: &Investigation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let plan = investigation.countdown(counting.ask)?;
        let What::Ask { text, .. } = &investigation.entry(counting.ask)?.what else {
            return None;
        };
        let expects = investigation.test_of(counting.ask).map(|(it, _)| it);
        window.request_animation_frame();
        let Cue {
            doing,
            number,
            left_us,
            into_us,
        } = plan.cue(counting.started_us, now_us())?;
        let palette = cx.palette();
        let now = doing == Doing::Now;
        let left = match doing {
            Doing::GetReady => 0.,
            Doing::Now => left_us as f32 / plan.try_us() as f32,
            Doing::LetGo => 0.,
        };
        let figure = match (doing, plan) {
            (Doing::LetGo, _) => String::new(),
            (_, Countdown::Settings { .. }) => plan
                .target(into_us)
                .map_or_else(String::new, |setting| setting.to_string()),
            _ => left_us.div_ceil(1_000_000).to_string(),
        };
        let figure = div()
            .h(px(120.))
            .text_size(px(112.))
            .line_height(px(120.))
            .font_semibold()
            .text_color(if now { palette.ink } else { palette.quiet })
            .child(figure);
        let (figure, soon) = match plan {
            Countdown::Follow {
                low,
                high,
                from_middle,
                ..
            } => {
                let target = target(plan, low, high, *from_middle, into_us, palette);
                let soon = (doing == Doing::GetReady)
                    .then(|| format!("Starts in {}", left_us.div_ceil(1_000_000)));
                (target, soon.or(Some(String::new())))
            }
            Countdown::Settings { each_ms, .. } => {
                let next = plan.target(into_us + i64::from(*each_ms) * 1000);
                let here = plan.target(into_us);
                let soon = match doing {
                    Doing::GetReady => format!("Begins in {}", left_us.div_ceil(1_000_000)),
                    Doing::Now if next != here => {
                        next.map_or_else(String::new, |next| format!("{next} is next"))
                    }
                    Doing::Now | Doing::LetGo => String::new(),
                };
                (figure.into_any_element(), Some(soon))
            }
            Countdown::Hold { .. } => (figure.into_any_element(), None),
        };
        let soon = soon.map(|soon| {
            div()
                .h(px(20.))
                .text_size(look::TITLE)
                .text_color(palette.quiet)
                .child(soon)
        });
        let tries = (1..=plan.times()).map(|this| {
            let done = this < number || (this == number && doing == Doing::LetGo);
            div().size(px(10.)).rounded_full().map(|dot| match done {
                true => dot.bg(palette.ink),
                false => dot.border_1().border_color(match this == number {
                    true => palette.ink,
                    false => palette.faint,
                }),
            })
        });
        let several = plan.times() > 1;
        let countdown = v_flex()
            .id("countdown")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .gap_4()
            .items_center()
            .justify_center()
            .when(now, |this| {
                this.bg(between(palette.panel, palette.good, 0.16))
            })
            .child(
                div()
                    .max_w(rems(34.))
                    .text_center()
                    .text_size(look::TITLE)
                    .text_color(palette.text)
                    .child(text.clone()),
            )
            .child(
                div()
                    .text_size(px(64.))
                    .line_height(px(72.))
                    .font_semibold()
                    .whitespace_nowrap()
                    .child(word(doing, plan, expects)),
            )
            .child(figure)
            .children(soon)
            .child(
                div()
                    .w(px(320.))
                    .max_w_full()
                    .h(px(6.))
                    .rounded_full()
                    .bg(palette.line)
                    .child(
                        div()
                            .h_full()
                            .w(relative(left))
                            .rounded_full()
                            .bg(palette.good),
                    ),
            )
            .children(several.then(|| {
                h_flex()
                    .gap_3()
                    .children(tries)
                    .child(format!("{number} of {}", plan.times()))
            }))
            .child(
                button("stop-countdown")
                    .label("Stop")
                    .tooltip("Keeps none of it. You can start again")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run(Command::StopCountdown, window, cx);
                    })),
            );
        Some(countdown.into_any_element())
    }

    /// For a request that was done, in case it did not go as it should have.
    pub(super) fn render_again(
        &self,
        test: EntryNumber,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let What::Test { of, .. } = &investigation.entry(test)?.what else {
            return None;
        };
        let &[entry] = of.as_slice() else {
            return None;
        };
        let What::Ask { answer, .. } = &investigation.entry(entry)?.what else {
            return None;
        };
        answer.as_ref()?;
        let again = button("again")
            .label("Do it again")
            .tooltip("If it did not go as it should have. What was tried before no longer counts")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run(Command::Again { entry }, window, cx);
            }));
        Some(again.into_any_element())
    }
}
