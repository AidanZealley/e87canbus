//! The target that a hand follows, with enough of what comes next to be ready for it.

use std::ops::Range;

use cancraft_engine::Countdown;
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Bounds, IntoElement, ParentElement as _, PathBuilder, Pixels, Point, Styled as _,
    canvas, div, fill, point, px, size,
};

use crate::look::{self, Look as _, Palette};

const AHEAD_US: i64 = 4_000_000;
const BEHIND_US: i64 = 1_000_000;
/// Across what is being moved, and along the time.
const WIDE: Pixels = px(420.);
const LONG: Pixels = px(230.);
const DOT: Pixels = px(22.);
/// How often the path is drawn through.
const EVERY_US: usize = 50_000;

/// Drawn the way the hand goes: a wheel's target goes left and right while what comes next falls
/// towards it, and a pedal's goes up and down while that comes from the right.
pub(super) fn target(
    plan: &Countdown,
    low: &str,
    high: &str,
    from_middle: bool,
    into_us: i64,
    palette: &Palette,
) -> AnyElement {
    let end = |name: &str| {
        div()
            .flex_none()
            .text_size(look::TITLE)
            .font_semibold()
            .child(name.to_owned())
    };
    let drawn = path(plan, from_middle, into_us);
    if from_middle {
        v_flex()
            .gap_2()
            .w(WIDE)
            .child(div().w_full().h(LONG).child(drawn))
            .child(h_flex().justify_between().child(end(low)).child(end(high)))
    } else {
        v_flex()
            .gap_2()
            .items_start()
            .child(end(high))
            .child(div().w(WIDE).h(LONG).child(drawn))
            .child(end(low))
    }
    .text_color(palette.text)
    .into_any_element()
}

fn path(plan: &Countdown, from_middle: bool, into_us: i64) -> impl IntoElement + use<> {
    let shown: Range<i64> = into_us - BEHIND_US..into_us + AHEAD_US;
    let places: Vec<(f32, f32)> = (shown.start..=shown.end)
        .step_by(EVERY_US)
        .filter_map(|at_us| {
            let along = (at_us - shown.start) as f32 / (shown.end - shown.start) as f32;
            Some((along, plan.target(at_us)? as f32))
        })
        .collect();
    let now = BEHIND_US as f32 / (BEHIND_US + AHEAD_US) as f32;
    let here = plan.target(into_us).unwrap_or_default() as f32;
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let palette = cx.palette();
            let at = |(along, place): (f32, f32)| at(bounds, from_middle, along, place);
            for place in [0., 1.] {
                window.paint_quad(fill(rule(at((0., place)), at((1., place))), palette.line));
            }
            let line = rule(at((now, 0.)), at((now, 1.)));
            window.paint_quad(fill(line, palette.strong_line));
            let mut path = PathBuilder::stroke(px(3.));
            let mut places = places.iter().copied();
            if let Some(first) = places.next() {
                path.move_to(at(first));
            }
            places.for_each(|place| path.line_to(at(place)));
            if let Ok(path) = path.build() {
                window.paint_path(path, palette.quiet);
            }
            let middle = at((now, here));
            let corner = middle - point(DOT / 2., DOT / 2.);
            let dot = fill(Bounds::new(corner, size(DOT, DOT)), palette.good);
            window.paint_quad(dot.corner_radii(DOT / 2.));
        },
    )
    .size_full()
}

/// `along` is from what has been to what comes, and `place` from the low end to the high one.
fn at(bounds: Bounds<Pixels>, from_middle: bool, along: f32, place: f32) -> Point<Pixels> {
    let edge = DOT / 2.;
    let across = |share: f32, room: Pixels| edge + (room - edge * 2.) * share;
    let (wide, tall) = (bounds.size.width, bounds.size.height);
    let from_corner = match from_middle {
        true => point(across(place, wide), across(1. - along, tall)),
        false => point(across(along, wide), across(1. - place, tall)),
    };
    bounds.origin + from_corner
}

/// A thin line between two points that are level, or one above the other.
fn rule(from: Point<Pixels>, to: Point<Pixels>) -> Bounds<Pixels> {
    let corner = point(from.x.min(to.x), from.y.min(to.y));
    let (wide, tall) = ((from.x - to.x).abs(), (from.y - to.y).abs());
    Bounds::new(corner, size(wide.max(px(1.)), tall.max(px(1.))))
}
