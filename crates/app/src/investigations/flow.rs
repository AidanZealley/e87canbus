//! Every id as a line that runs from test to test until one rules it out.

use std::rc::Rc;
use std::time::Duration;

use cancraft_core::can::Bus;
use cancraft_engine::narrow::{Narrowed, Narrowing};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, ContentMask, Div, Hsla, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, PathBuilder, Pixels, Point,
    Size, Styled as _, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, px,
    size,
};

use crate::known::Key;
use crate::look::{Look as _, Palette};

/// Room for the names of the buses.
const LEFT: f32 = 84.;
/// Room for the names of what is left.
const RIGHT: f32 = 128.;
/// Room for what each test is called.
const TOP: f32 = 52.;
/// Room for how many each ruled out.
const BOTTOM: f32 = 46.;
/// What a test needs to be read beside its neighbours.
const APART: f32 = 88.;
pub const LEAST_HEIGHT: Pixels = px(232.);
/// The furthest apart two lines are, which leaves room for a name of two rows.
const SPREAD: f32 = 36.;
/// How tall a name of two rows is.
const NAME: f32 = 34.;
/// As many as can be named at the end.
pub const FEW: usize = 6;
/// How near the pointer has to be to a line.
const NEAR: f32 = 6.;
const ARRIVING: Duration = Duration::from_millis(900);

pub fn least_width(steps: usize) -> Pixels {
    px(LEFT + RIGHT + APART * steps as f32)
}

/// Where everything goes, in pixels from the top left.
struct Layout {
    size: (f32, f32),
    /// Where each test is.
    gates: Vec<f32>,
    /// In the order of the narrowing's ids.
    lines: Vec<Line>,
    /// Thin enough to leave a gap between lines where they are closest.
    thin: f32,
}

struct Line {
    /// How high it runs before each test it has reached, and after the last.
    levels: Vec<f32>,
    /// Where it lands once it is ruled out.
    lands: Option<f32>,
}

impl Layout {
    fn of(narrowing: &Narrowing, size: Size<Pixels>) -> Self {
        let outs = narrowing.ids.iter().map(|id| id.out.map(|out| out.step));
        let outs: Vec<Option<usize>> = outs.collect();
        Self::new(&outs, narrowing.steps.len(), size)
    }

    /// For each id, the step that ruled it out.
    fn new(outs: &[Option<usize>], count: usize, size: Size<Pixels>) -> Self {
        let (width, height) = (size.width.as_f32(), size.height.as_f32());
        let span = (width - LEFT - RIGHT) / (count as f32).max(1.);
        // Half a step before the first and after the last.
        let gates: Vec<f32> = (0..count)
            .map(|step| LEFT + span * (step as f32 + 0.5))
            .collect();
        let mut lines: Vec<Line> = outs
            .iter()
            .map(|_| Line {
                levels: Vec::new(),
                lands: None,
            })
            .collect();
        let mut closest = SPREAD;
        for column in 0..=count {
            let here = outs.iter().enumerate();
            let here: Vec<usize> = here
                .filter(|(_, out)| out.is_none_or(|out| out >= column))
                .map(|(index, _)| index)
                .collect();
            let tall = height - TOP - BOTTOM - 20.;
            let apart = (tall / here.len().max(1) as f32).min(SPREAD);
            closest = closest.min(apart);
            let first = TOP + 6. + (tall - apart * here.len().saturating_sub(1) as f32) / 2.;
            for (place, index) in here.into_iter().enumerate() {
                lines[index].levels.push(first + apart * place as f32);
            }
        }
        for (step, gate) in gates.iter().enumerate() {
            let out = outs.iter().enumerate();
            let out = out.filter(|(_, out)| **out == Some(step));
            // The lowest lands first, so that none cross.
            let out: Vec<usize> = out.map(|(index, _)| index).rev().collect();
            let apart = ((span - 24.) / out.len().max(1) as f32).min(4.);
            for (place, index) in out.into_iter().enumerate() {
                lines[index].lands = Some(gate + 12. + apart * place as f32);
            }
        }
        Self {
            size: (width, height),
            gates,
            lines,
            thin: (closest * 0.5).clamp(0.6, 1.2),
        }
    }

    fn floor(&self) -> f32 {
        self.size.1 - BOTTOM
    }

    fn end(&self) -> f32 {
        self.size.0 - RIGHT
    }

    /// The bend after each test.
    fn bend(&self) -> f32 {
        let span = (self.end() - LEFT) / (self.gates.len() as f32).max(1.);
        (span * 0.5).min(56.)
    }

    /// As far as it is still possible. Returns where that ends.
    fn trace(&self, line: &Line, path: &mut PathBuilder, from: Point<Pixels>) -> (f32, f32) {
        let at = |x: f32, y: f32| from + point(px(x), px(y));
        let mut levels = line.levels.iter();
        let mut level = *levels.next().unwrap_or(&0.);
        path.move_to(at(LEFT, level));
        let mut gates = self.gates.iter();
        for (&next, &gate) in levels.zip(gates.by_ref()) {
            let bend = self.bend();
            path.line_to(at(gate, level));
            path.cubic_bezier_to(
                at(gate + bend, next),
                at(gate + bend / 2., level),
                at(gate + bend / 2., next),
            );
            level = next;
        }
        let end = match (line.lands, gates.next()) {
            (Some(_), Some(&gate)) => gate,
            _ => self.end(),
        };
        path.line_to(at(end, level));
        (end, level)
    }

    /// From where a line was ruled out to where it lands.
    fn fall(&self, line: &Line, path: &mut PathBuilder, from: Point<Pixels>, start: (f32, f32)) {
        let Some(lands) = line.lands else { return };
        let at = |x: f32, y: f32| from + point(px(x), px(y));
        let ((gate, level), floor) = (start, self.floor());
        path.move_to(at(gate, level));
        path.cubic_bezier_to(
            at(lands, floor),
            at(gate + (lands - gate).max(14.), level),
            at(lands, level + (floor - level) * 0.35),
        );
    }

    /// The line nearest to somewhere, if any is near.
    fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        if x < LEFT || x > self.end() {
            return None;
        }
        let column = self
            .gates
            .iter()
            .filter(|gate| x > **gate + self.bend() / 2.);
        let column = column.count();
        let levels = self.lines.iter().enumerate();
        let away = levels.filter_map(|(index, line)| {
            let away = (line.levels.get(column)? - y).abs();
            (away <= NEAR).then_some((index, away))
        });
        away.min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// The middle of where a bus's ids begin.
    fn middle(&self, narrowing: &Narrowing, bus: Bus) -> Option<f32> {
        let ids = narrowing.ids.iter().zip(&self.lines);
        let levels = ids.filter(|(id, _)| id.bus == bus);
        let levels: Vec<f32> = levels.map(|(_, line)| line.levels[0]).collect();
        Some((levels.first()? + levels.last()?) / 2.)
    }
}

/// What is written around the lines.
pub struct Labels {
    pub buses: Vec<(Bus, AnyElement)>,
    /// Above each test.
    pub steps: Vec<AnyElement>,
    /// Below each.
    pub ruled_out: Vec<AnyElement>,
    /// Beside the end of each of the few that are left.
    pub left: Vec<(Key, AnyElement)>,
    /// In the corner, about the line being pointed at.
    pub about: Option<AnyElement>,
}

pub enum Pointed {
    At(Option<Key>),
    Chose(Key),
}

/// `followed` is drawn over the rest. `looked_at` is the step being looked at.
pub fn flow(
    narrowing: Rc<Narrowing>,
    followed: Option<Key>,
    looked_at: Option<usize>,
    labels: Labels,
    pointed: impl Fn(Pointed, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let drawn = {
        let narrowing = narrowing.clone();
        move |arrived: f32| lines(narrowing.clone(), followed, looked_at, arrived)
    };
    let done = narrowing.steps.iter().filter(|step| step.when.is_some());
    let arrival = ("arrival", done.count());
    let lines = div().absolute().size_full();
    let lines = if cx.reduce_motion() {
        lines.child(drawn(1.)).into_any_element()
    } else {
        let arriving = Animation::new(ARRIVING).with_easing(|time| 1. - (1. - time).powi(3));
        lines
            .with_animation(arrival, arriving, move |this, arrived| {
                this.child(drawn(arrived))
            })
            .into_any_element()
    };
    div()
        .relative()
        .size_full()
        .child(lines)
        .child(around(narrowing, labels, Rc::new(pointed)))
}

/// The latest step's lines are drawn from left to right as it arrives.
fn lines(
    narrowing: Rc<Narrowing>,
    followed: Option<Key>,
    looked_at: Option<usize>,
    arrived: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let palette = cx.palette();
            let layout = Layout::of(&narrowing, bounds.size);
            let upright = |x: f32, colour: Hsla, window: &mut Window| {
                let top = bounds.origin + point(px(x), px(TOP - 4.));
                let tall = size(px(1.), px(layout.floor() - TOP + 4.));
                window.paint_quad(fill(Bounds::new(top, tall), colour));
            };
            for (step, gate) in layout.gates.iter().enumerate() {
                let colour = if looked_at == Some(step) {
                    palette.strong_line
                } else {
                    palette.line
                };
                upright(*gate, colour.into(), window);
            }
            let floor = Bounds::new(
                bounds.origin + point(px(LEFT), px(layout.floor())),
                size(px(layout.end() - LEFT), px(1.)),
            );
            window.paint_quad(fill(floor, palette.line));

            let latest = narrowing.steps.iter().rposition(|step| step.when.is_some());
            let from = latest.map_or(LEFT, |step| layout.gates[step]);
            let wide = from + (layout.size.0 - from) * arrived;
            let mask = ContentMask {
                bounds: Bounds::new(bounds.origin, size(px(wide), bounds.size.height)),
            };
            window.with_content_mask(Some(mask), |window| {
                draw(
                    &layout,
                    &narrowing,
                    followed,
                    bounds.origin,
                    palette,
                    window,
                );
            });
        },
    )
    .size_full()
}

/// How much one line matters.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Strength {
    Out,
    Restless,
    Possible,
}

impl Strength {
    const ALL: [Self; 3] = [Self::Out, Self::Restless, Self::Possible];

    fn of(id: &Narrowed) -> Self {
        match (id.out, id.restless) {
            (Some(_), _) => Self::Out,
            (None, true) => Self::Restless,
            (None, false) => Self::Possible,
        }
    }

    fn opacity(self) -> f32 {
        match self {
            Self::Out => 0.42,
            Self::Restless => 0.65,
            Self::Possible => 1.,
        }
    }
}

fn draw(
    layout: &Layout,
    narrowing: &Narrowing,
    followed: Option<Key>,
    origin: Point<Pixels>,
    palette: &Palette,
    window: &mut Window,
) {
    let ids = || narrowing.ids.iter().zip(&layout.lines);
    // One path for all that look the same, as there can be hundreds.
    for strength in Strength::ALL {
        for bus in Bus::ALL {
            let thick = match strength {
                Strength::Possible => 1.3,
                Strength::Out | Strength::Restless => layout.thin,
            };
            let [mut path, mut falls] = [thick, layout.thin].map(|it| PathBuilder::stroke(px(it)));
            let same = ids().filter(|(id, _)| id.bus == bus && Strength::of(id) == strength);
            same.for_each(|(_, line)| {
                let end = layout.trace(line, &mut path, origin);
                layout.fall(line, &mut falls, origin, end);
            });
            let colour = Hsla::from(palette.bus(bus)).opacity(strength.opacity());
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
            // They fade as they fall, as they no longer matter.
            if let Ok(falls) = falls.build() {
                let (top, bottom) = (colour.opacity(0.7), colour.opacity(0.06));
                let fade = linear_gradient(
                    180.,
                    linear_color_stop(top, 0.),
                    linear_color_stop(bottom, 0.9),
                );
                window.paint_path(falls, fade);
            }
        }
    }
    if let Some((_, line)) = ids().find(|(id, _)| Some((id.bus, id.id)) == followed) {
        let mut path = PathBuilder::stroke(px(2.));
        let end = layout.trace(line, &mut path, origin);
        layout.fall(line, &mut path, origin, end);
        if let Ok(path) = path.build() {
            window.paint_path(path, palette.ink);
        }
    }
}

/// Where names of two rows go to be beside these, without being on top of each other.
fn apart(middles: Vec<f32>, floor: f32) -> Vec<f32> {
    let mut tops: Vec<f32> = middles.iter().map(|middle| middle - NAME / 2.).collect();
    let mut limit = floor;
    for top in tops.iter_mut().rev() {
        *top = top.min(limit - NAME);
        limit = *top;
    }
    tops
}

type OnPointed = Rc<dyn Fn(Pointed, &mut Window, &mut App)>;

/// The words, and the pointer.
fn around(narrowing: Rc<Narrowing>, labels: Labels, pointed: OnPointed) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let layout = Layout::of(&narrowing, bounds.size);
            let mut words = Vec::new();
            let mut place = |mut element: AnyElement, x: f32, y: f32, wide: f32, tall: f32| {
                let space = size(px(wide), px(tall)).map(Into::into);
                let at = bounds.origin + point(px(x), px(y));
                element.prepaint_as_root(at, space, window, cx);
                words.push(element);
            };
            let (buses, names): (Vec<Bus>, Vec<AnyElement>) = labels.buses.into_iter().unzip();
            let middles = buses.into_iter();
            let middles = middles.filter_map(|bus| layout.middle(&narrowing, bus));
            let tops = apart(middles.collect(), layout.floor());
            for (label, top) in names.into_iter().zip(tops) {
                place(label, 20., top, LEFT - 24., NAME);
            }
            for (label, gate) in labels.steps.into_iter().zip(&layout.gates) {
                place(label, gate - APART / 2., 4., APART, 40.);
            }
            for (label, gate) in labels.ruled_out.into_iter().zip(&layout.gates) {
                place(label, gate - APART / 2., layout.floor() + 6., APART, 36.);
            }
            for (key, label) in labels.left {
                let mut ids = narrowing.ids.iter().zip(&layout.lines);
                let line = ids.find(|(id, _)| (id.bus, id.id) == key);
                if let Some(level) = line.and_then(|(_, line)| line.levels.last()) {
                    place(label, layout.end() + 4., level - 17., RIGHT - 12., 34.);
                }
            }
            if let Some(about) = labels.about {
                place(about, 20., 8., LEFT + 60., 34.);
            }
            (narrowing, layout, words)
        },
        move |bounds, (narrowing, layout, words), window, cx| {
            for mut element in words {
                element.paint(window, cx);
            }
            let layout = Rc::new(layout);
            let near = {
                let (narrowing, layout) = (narrowing.clone(), layout.clone());
                move |at: Point<Pixels>| {
                    let (x, y) = (
                        (at.x - bounds.left()).as_f32(),
                        (at.y - bounds.top()).as_f32(),
                    );
                    let inside = y > TOP - NEAR && y < layout.floor();
                    let id = &narrowing.ids[layout.nearest(x, y).filter(|_| inside)?];
                    Some((id.bus, id.id))
                }
            };
            let (moved, near_move) = (pointed.clone(), near.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    let now =
                        near_move(event.position).filter(|_| bounds.contains(&event.position));
                    moved(Pointed::At(now), window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase.bubble()
                    && event.button == MouseButton::Left
                    && bounds.contains(&event.position)
                    && let Some(key) = near(event.position)
                {
                    pointed(Pointed::Chose(key), window, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_goes_as_far_as_the_test_that_ruled_it_out() {
        let outs = [None, Some(0), Some(1), None];
        let layout = Layout::new(&outs, 2, size(px(800.), px(300.)));
        let levels: Vec<usize> = layout.lines.iter().map(|line| line.levels.len()).collect();
        assert_eq!(levels, [3, 1, 2, 3]);
        let lands: Vec<bool> = layout.lines.iter().map(|it| it.lands.is_some()).collect();
        assert_eq!(lands, [false, true, true, false]);
        // Each lands between the test that ruled it out and the next.
        let lands = layout.lines[1].lands.unwrap();
        assert!(layout.gates[0] < lands && lands < layout.gates[1]);
    }

    #[test]
    fn lines_keep_their_order_and_stay_inside() {
        let outs: Vec<Option<usize>> = (0..200).map(|index| (index % 3 > 0).then_some(0)).collect();
        let layout = Layout::new(&outs, 1, size(px(700.), LEAST_HEIGHT));
        for column in 0..2 {
            let lines = layout.lines.iter();
            let levels: Vec<f32> = lines
                .filter_map(|it| it.levels.get(column).copied())
                .collect();
            assert!(levels.is_sorted());
            assert!(levels[0] > TOP && *levels.last().unwrap() < layout.floor());
        }
    }

    #[test]
    fn names_stay_near_their_lines_and_off_each_other() {
        assert_eq!(apart(vec![50., 100.], 200.), [33., 83.]);
        assert_eq!(apart(vec![80., 130., 150.], 200.), [63., 99., 133.]);
        assert_eq!(apart(vec![190.], 200.), [166.]);
    }

    #[test]
    fn the_pointer_finds_the_line_under_it() {
        let layout = Layout::new(&[None, Some(0), None], 1, size(px(800.), px(300.)));
        let start = LEFT + 5.;
        assert_eq!(
            layout.nearest(start, layout.lines[1].levels[0] + 2.),
            Some(1)
        );
        let after = layout.end() - 5.;
        assert_eq!(layout.nearest(after, layout.lines[2].levels[1]), Some(2));
        assert_eq!(layout.nearest(after, layout.lines[2].levels[1] + 9.), None);
        assert_eq!(layout.nearest(LEFT - 5., layout.lines[0].levels[0]), None);
    }
}
