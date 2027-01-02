//! Whether traffic is being recorded, anything wrong, and what to do next, on every page.

use cancraft_engine::{Investigation, What};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, Context, IntoElement, Keystroke, ParentElement as _, Styled as _,
    Window, div,
};

use super::{MARK_KEY, Place, Shell, dot};
use crate::investigations::words::minutes;
use crate::look::{self, Look as _, button};
use crate::marking::HeldBy;
use crate::preferences::Appearance;
use crate::problems::{Problem, problems};

impl Shell {
    pub(super) fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let state = self.live.read(cx).state().clone();
        let state = state.as_ref();
        let investigation = state.investigation.as_ref();
        let (colour, recording) = match investigation {
            Some(investigation) => {
                let now_us = self.live.read(cx).trace().read(cx).now_us();
                let clock = minutes(now_us.saturating_sub(investigation.info.started_us));
                (palette.warning, format!("Recording {clock}"))
            }
            None => (palette.faint, "Not recording".into()),
        };
        let found = problems(state);
        let next = investigation.and_then(|investigation| self.render_next(investigation, cx));
        // Silence is worth saying only when there is room for it.
        let problems = (!found.is_empty() || next.is_none()).then(|| problem_button(found, cx));
        let mark = investigation.map(|_| self.render_mark(cx));
        h_flex()
            .flex_none()
            .h(look::FOOTER)
            .pr_3()
            .text_color(palette.quiet)
            .child(
                h_flex()
                    .flex_none()
                    .w(look::SIDEBAR)
                    .px_4()
                    .gap_2()
                    .child(dot(colour))
                    .child(recording),
            )
            .gap_2()
            .children(problems)
            .child(h_flex().flex_1().min_w_0().children(next))
            .child(self.render_appearance(cx))
            .children(mark)
    }

    /// The request that has waited longest. They queue here whichever page is open.
    fn render_next(
        &self,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let palette = cx.palette();
        let mut waiting = investigation.unanswered();
        let first = waiting.next()?;
        let more = waiting.count();
        let What::Ask { text, .. } = &first.what else {
            return None;
        };
        Some(
            Button::new("waiting")
                .ghost()
                .small()
                .max_w_full()
                .accessibility_label(format!("Next for you: {text}"))
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .text_color(palette.quiet)
                                .child("Next for you"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(palette.ink)
                                .font_semibold()
                                .child(text.clone()),
                        )
                        .children((more > 0).then(|| {
                            div()
                                .flex_none()
                                .text_color(palette.quiet)
                                .child(format!("{more} more waiting"))
                        })),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.go(Place::Investigations, window, cx);
                })),
        )
    }

    /// Starts a marker at one click and ends it at the next. Holding the key does both.
    fn render_mark(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let held = self.marking.read(cx).is_held();
        button("mark")
            .label(if held { "Stop marking" } else { "Mark" })
            .when(held, |this| this.primary())
            .child(Kbd::new(Keystroke::parse(MARK_KEY).expect("it is one key")))
            .tooltip("Click at the start and again at the end, or hold the key")
            .on_click(cx.listener(|this, _, window, cx| {
                this.marking.update(cx, |marking, cx| {
                    if marking.is_held() {
                        marking.release(HeldBy::Click, cx);
                    } else {
                        marking.press(HeldBy::Click, window, cx);
                    }
                });
            }))
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chosen = self.preferences.appearance;
        let shell = cx.entity().downgrade();
        let icon = if cx.theme().is_dark() {
            IconName::Moon
        } else {
            IconName::Sun
        };
        Button::new("appearance")
            .ghost()
            .small()
            .icon(Icon::new(icon))
            .accessibility_label("Appearance")
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                Appearance::ALL.into_iter().fold(menu, |menu, appearance| {
                    let shell = shell.clone();
                    menu.item(
                        PopupMenuItem::new(appearance.label())
                            .checked(appearance == chosen)
                            .on_click(move |_, window, cx| {
                                let _ = shell.update(cx, |this, cx| {
                                    this.preferences.appearance = appearance;
                                    appearance.apply(window, cx);
                                    this.remember(window, cx);
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
    }
}

fn problem_button(found: Vec<Problem>, cx: &App) -> AnyElement {
    if found.is_empty() {
        return h_flex()
            .gap_1()
            .px_1()
            .child(Icon::new(IconName::CircleCheck).xsmall())
            .child("No problems")
            .into_any_element();
    }
    let label = match found.len() {
        1 => "1 problem".into(),
        count => format!("{count} problems"),
    };
    Popover::new("problem-list")
        .anchor(Anchor::BottomLeft)
        .trigger(
            Button::new("problems")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
                .label(label),
        )
        .child(
            v_flex()
                .w_96()
                .gap_3()
                .children(found.into_iter().map(problem_row)),
        )
        .into_any_element()
}

fn problem_row(problem: Problem) -> impl IntoElement {
    ProblemRow(problem)
}

#[derive(IntoElement)]
struct ProblemRow(Problem);

impl gpui_kit::RenderOnce for ProblemRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .items_start()
            .gap_2()
            .text_sm()
            .child(
                div().pt_0p5().child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .text_color(theme.warning),
                ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_medium().child(self.0.what))
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(self.0.advice),
                    ),
            )
    }
}
