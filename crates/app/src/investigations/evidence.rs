//! What the ids really did at one step, or what one of them did from the start.

use std::ops::Range;

use cancraft_engine::compare::Try;
use cancraft_engine::narrow::{Expects, Narrowing};
use cancraft_engine::{InvestigationInfo, State};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Bounds, Context, Div, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, canvas, div, fill, point, px, relative, size,
};

use super::hunt::{Chosen, Evidence, Found, Row, has_reached};
use super::{Investigations, OpenId, words};
use crate::inspector::mono;
use crate::known::{Key, known};
use crate::look::{Look as _, Palette, button};
use crate::shell::dot;

const HEIGHT: Pixels = px(216.);
/// Between these a row takes its share of the room.
const ROW: f32 = 22.;
const TALL_ROW: f32 = 46.;
const ROOM: f32 = 150.;
/// Whose line it is, and what became of it.
const NAME: Pixels = px(186.);
const OUTCOME: Pixels = px(104.);

impl Investigations {
    pub(super) fn render_evidence(
        &self,
        found: &Found,
        names: &[String],
        state: &State,
        info: &InvestigationInfo,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let Found {
            narrowing,
            evidence,
            ..
        } = found;
        let palette = cx.palette();
        let chosen = self.hunt.read(cx).chosen();
        let (title, about) = match (chosen, evidence.step) {
            (Chosen::Id(_), _) => ("From the start".into(), String::new()),
            (_, None) => return None,
            (_, Some(step)) => {
                let came_in = narrowing.ids.iter().filter(|id| has_reached(id, step));
                let (came_in, left) = (came_in.count(), narrowing.steps[step].left);
                let about = match narrowing.steps[step].expects {
                    _ if evidence.rows.is_empty() => String::new(),
                    Expects::Quiet => {
                        let (restless, _) = words::ruled_out(narrowing, step);
                        format!("{restless} of {came_in} changed by themselves")
                    }
                    Expects::Change | Expects::NoChange => {
                        format!("{came_in} came in, {left} got through")
                    }
                };
                (
                    format!("Evidence for {}", names[step].to_lowercase()),
                    about,
                )
            }
        };
        let traffic = match chosen {
            Chosen::Id(key) => Some(
                button("open-chosen")
                    .ghost()
                    .label("Show in Traffic")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenId(key)))),
            ),
            Chosen::Latest | Chosen::Step(..) => None,
        };
        let back = (chosen != Chosen::Latest).then(|| {
            button("latest")
                .ghost()
                .label("Back to the latest")
                .on_click(cx.listener(|this, _, _, cx| this.choose(Chosen::Latest, cx)))
        });
        let bands: Vec<(Try, Expects)> = narrowing
            .steps
            .iter()
            .filter_map(|step| Some((step.when?, step.expects)))
            .collect();
        let rows = evidence.rows.iter().map(|row| {
            self.render_row(row, evidence, narrowing, &bands, state, cx)
                .into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        let waiting = rows.is_empty().then(|| {
            div()
                .px_5()
                .text_color(palette.quiet)
                .child("Nothing has happened here yet.")
        });
        let more = (evidence.more > 0).then(|| {
            div()
                .px_5()
                .py_1()
                .text_color(palette.quiet)
                .child(format!("And {} more", evidence.more))
        });
        Some(
            v_flex()
                .flex_none()
                .h(HEIGHT)
                .border_t_1()
                .border_color(palette.line)
                .child(
                    h_flex()
                        .flex_none()
                        .h(px(40.))
                        .pl_5()
                        .pr_3()
                        .gap_3()
                        .child(div().flex_none().font_semibold().child(title))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(palette.quiet)
                                .child(about),
                        )
                        .children(traffic)
                        .children(back),
                )
                .child(
                    v_flex()
                        .id("evidence")
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(waiting)
                        .children(rows)
                        .children(more),
                )
                .when(!evidence.rows.is_empty(), |this| {
                    this.child(times(&evidence.between, info, palette))
                }),
        )
    }

    fn render_row(
        &self,
        row: &Row,
        evidence: &Evidence,
        narrowing: &Narrowing,
        bands: &[(Try, Expects)],
        state: &State,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let key = row.key;
        let id = narrowing.ids.iter().find(|id| (id.bus, id.id) == key);
        let out = id.and_then(|id| id.out);
        let out = out.filter(|out| evidence.step == Some(out.step));
        let outcome = match (evidence.step, out) {
            (None, _) => "",
            (Some(_), Some(out)) => words::failing(out.why),
            (Some(step), None) => match narrowing.steps[step].expects {
                Expects::Quiet if id.is_some_and(|id| id.restless) => "always changing",
                Expects::Quiet => "still",
                Expects::Change | Expects::NoChange => "got through",
            },
        };
        let colour = match out {
            Some(_) => palette.quiet,
            None => palette.ink,
        };
        let tall = match evidence.step {
            Some(_) => (ROOM / evidence.rows.len() as f32).clamp(ROW, TALL_ROW),
            None => ROOM / 2.,
        };
        let name = name(state, key);
        Button::new(SharedString::from(format!("row-{}-{}", key.0, key.1)))
            .ghost()
            .flex_none()
            .w_full()
            .h(px(tall))
            .px_5()
            .rounded_none()
            .accessibility_label(format!("{} {}, {name}, {outcome}", key.0.label(), key.1))
            .child(
                h_flex()
                    .size_full()
                    .text_color(colour)
                    .child(
                        h_flex()
                            .flex_none()
                            .w(NAME)
                            .gap_2()
                            .child(dot(palette.bus(key.0)))
                            .child(mono(cx).flex_none().child(key.1.to_string()))
                            .child(div().flex_1().min_w_0().truncate().text_left().child(name)),
                    )
                    .child(
                        line(row, evidence, bands, colour.into())
                            .flex_1()
                            .min_w_0()
                            .h_full(),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(OUTCOME)
                            .pl_3()
                            .text_xs()
                            .text_left()
                            .text_color(palette.quiet)
                            .child(outcome),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.choose(Chosen::Id(key), cx)))
    }
}

pub(super) fn name(state: &State, key: Key) -> String {
    known(state, key).map_or_else(|| "Unknown".into(), |known| known.name(state))
}

/// A value over time, on top of when things were tried.
fn line(row: &Row, evidence: &Evidence, bands: &[(Try, Expects)], colour: Hsla) -> Div {
    let (between, heard_us) = (evidence.between.clone(), evidence.heard_us);
    let (points, bands) = (row.points.clone(), bands.to_vec());
    let drawn = canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let palette = cx.palette();
            let across = |at_us: u64| {
                let at_us = at_us.clamp(between.start, between.end);
                bounds.left() + bounds.size.width * share(at_us, &between)
            };
            for (when, expects) in &bands {
                let (left, right) = (across(when.from_us), across(when.until_us));
                if *expects != Expects::Quiet && left < right {
                    let band = size(right - left, bounds.size.height);
                    let band = Bounds::new(point(left, bounds.top()), band);
                    window.paint_quad(fill(band, palette.selected));
                }
            }
            let room = px(6.);
            let down =
                |height: f32| bounds.bottom() - room - (bounds.size.height - room * 2.) * height;
            let mut path = PathBuilder::stroke(px(1.3));
            let Some(&(_, mut height)) = points.first() else {
                return;
            };
            path.move_to(point(across(between.start), down(height)));
            for (at_us, next) in points {
                path.line_to(point(across(at_us), down(height)));
                path.line_to(point(across(at_us), down(next)));
                height = next;
            }
            path.line_to(point(across(heard_us), down(height)));
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    );
    div().child(drawn.size_full())
}

fn share(at_us: u64, between: &Range<u64>) -> f32 {
    let long = (between.end - between.start).max(1) as f32;
    at_us.saturating_sub(between.start) as f32 / long
}

/// The time below the rows, lined up with their lines.
fn times(between: &Range<u64>, info: &InvestigationInfo, palette: &Palette) -> impl IntoElement {
    let ticks = ticks(between, info.started_us).into_iter().map(|at_us| {
        let clock = words::minutes(at_us - info.started_us);
        div()
            .absolute()
            .left(relative(share(at_us, between)))
            .ml(px(-20.))
            .w(px(40.))
            .text_center()
            .child(clock)
    });
    h_flex()
        .flex_none()
        .h(px(24.))
        .px_5()
        .text_xs()
        .text_color(palette.quiet)
        .child(div().flex_none().w(NAME))
        .child(div().relative().flex_1().h(px(16.)).children(ticks))
        .child(div().flex_none().w(OUTCOME))
}

/// A few round times, counted from the start of the investigation.
fn ticks(between: &Range<u64>, started_us: u64) -> Vec<u64> {
    const SECOND: u64 = 1_000_000;
    const MOST: u64 = 6;
    let long = between.end.saturating_sub(between.start);
    let every = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600];
    let every = every.into_iter().map(|seconds| seconds * SECOND);
    let Some(every) = every.into_iter().find(|every| long / every < MOST) else {
        return Vec::new();
    };
    let first = between.start.saturating_sub(started_us).div_ceil(every);
    (first..)
        .map(|count| started_us + count * every)
        .take_while(|at_us| *at_us <= between.end)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_round_and_few() {
        let second = 1_000_000;
        let at = |between: Range<u64>| {
            let between = between.start * second..between.end * second;
            let ticks = ticks(&between, 100 * second);
            ticks
                .iter()
                .map(|at_us| at_us / second - 100)
                .collect::<Vec<_>>()
        };
        assert_eq!(at(121..129), [22, 24, 26, 28]);
        assert_eq!(at(100..700), [0, 120, 240, 360, 480, 600]);
        assert_eq!(at(101..102), [1, 2]);
    }
}
