//! Where everything on the diagram goes, worked out from which buses each part is on.
//!
//! K-CAN is a bar on the left with its own parts beside it, and the other two are on the right with
//! theirs. Whatever joins the two sides is in the middle, as it is in the car.

use cancraft_core::can::Bus;
use gpui_kit::{Bounds, Pixels, Point, Size, point, px, size};

use super::Part;

/// The width below which names stop being readable. The page scrolls instead.
pub const LEAST_WIDTH: Pixels = px(560.);
const CARD_HEIGHT: f32 = 46.;
const CARD_WIDTH: f32 = 164.;
/// Between the middles of two cards. Any closer and they would touch.
const CLOSEST: f32 = 56.;
const FURTHEST: f32 = 72.;
/// Above the first card and below the last.
const MARGIN: f32 = 36.;
const BAR_WIDTH: f32 = 5.;
/// Between two lines that leave the same side of a card.
const LINE_GAP: f32 = 14.;

/// Something that is joined to buses.
#[derive(Debug, Clone, PartialEq)]
pub struct Wired {
    pub part: Part,
    pub buses: Vec<Bus>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Column {
    Left,
    Middle,
    Right,
}

#[derive(Debug, PartialEq)]
pub struct Layout {
    pub cards: Vec<(Part, Bounds<Pixels>)>,
    pub bars: Vec<(Bus, Bounds<Pixels>)>,
    pub lines: Vec<Line>,
}

/// From a card to a bus.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub part: Part,
    pub bus: Bus,
    pub card_end: Point<Pixels>,
    pub bus_end: Point<Pixels>,
}

impl Wired {
    fn column(&self) -> Column {
        let on_kcan = self.buses.contains(&Bus::Kcan);
        let elsewhere = self.buses.iter().any(|bus| *bus != Bus::Kcan);
        match (&self.part, on_kcan, elsewhere) {
            // Even when only one of its buses is fitted.
            (Part::Hub, ..) | (_, true, true) => Column::Middle,
            (_, false, true) => Column::Right,
            (_, _, false) => Column::Left,
        }
    }
}

/// The height below which cards would touch. The page scrolls instead.
pub fn least_height(parts: &[Wired]) -> Pixels {
    let tallest = [Column::Left, Column::Middle, Column::Right]
        .map(|column| parts.iter().filter(|it| it.column() == column).count())
        .into_iter()
        .max()
        .unwrap_or(0)
        .max(1);
    px((tallest - 1) as f32 * CLOSEST + CARD_HEIGHT + 2. * MARGIN)
}

pub fn lay_out(parts: &[Wired], area: Size<Pixels>) -> Layout {
    let (width, height) = (area.width.as_f32(), area.height.as_f32());
    let card = CARD_WIDTH.min(width * 0.21);
    let middle = (CARD_WIDTH * 0.8).min(width * 0.16);
    let margin = (width * 0.035).max(16.);

    let mut cards: Vec<(Part, Bounds<Pixels>)> = Vec::new();
    let mut stack = |column: Column, x: f32, width: f32, furthest: f32| {
        let mut stacked: Vec<&Wired> = parts.iter().filter(|it| it.column() == column).collect();
        // By where their buses are, so that fewer lines cross. Equal ones keep their order.
        stacked.sort_by(|a, b| {
            let bus = |it: &Wired| {
                let along: f32 = it.buses.iter().map(|bus| bar(*bus).1).sum();
                along / it.buses.len().max(1) as f32
            };
            bus(a).total_cmp(&bus(b))
        });
        let last = stacked.len().saturating_sub(1) as f32;
        let room = (height - CARD_HEIGHT - 2. * MARGIN) / last.max(1.);
        let apart = furthest.min(room).max(CLOSEST);
        for (index, it) in stacked.into_iter().enumerate() {
            let y = height / 2. + (index as f32 - last / 2.) * apart - CARD_HEIGHT / 2.;
            let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(CARD_HEIGHT)));
            cards.push((it.part.clone(), bounds));
        }
    };
    stack(Column::Left, margin, card, FURTHEST);
    stack(Column::Right, width - margin - card, card, height * 0.27);
    stack(Column::Middle, (width - middle) / 2., middle, height * 0.32);

    let bars: Vec<(Bus, Bounds<Pixels>)> = Bus::ALL
        .into_iter()
        .map(|bus| {
            let (x, y, length) = bar(bus);
            let length = length * height;
            let corner = point(px(x * width - BAR_WIDTH / 2.), px(y * height - length / 2.));
            (bus, Bounds::new(corner, size(px(BAR_WIDTH), px(length))))
        })
        .collect();

    let mut lines = Vec::new();
    for (bus, bar) in &bars {
        // Lines share the bar's height in the order of their cards, on each side of it.
        for side in [Side::Left, Side::Right] {
            let mut joined: Vec<&(Part, Bounds<Pixels>)> = cards
                .iter()
                .filter(|(part, card)| {
                    let on_bus = parts.iter().find(|it| it.part == *part);
                    on_bus.is_some_and(|it| it.buses.contains(bus)) && side == Side::of(card, bar)
                })
                .collect();
            joined.sort_by(|a, b| a.1.center().y.as_f32().total_cmp(&b.1.center().y.as_f32()));
            let share = if joined.len() > 4 { 1. } else { 0.62 };
            let length = (bar.size.height - px(10.)) * share;
            let steps = joined.len().saturating_sub(1).max(1) as f32;
            let first = if joined.len() > 1 { -0.5 } else { 0. };
            for (index, (part, card)) in joined.into_iter().enumerate() {
                let along = first + index as f32 / steps;
                lines.push(Line {
                    part: part.clone(),
                    bus: *bus,
                    card_end: match side {
                        Side::Left => point(card.right(), card.center().y),
                        Side::Right => point(card.left(), card.center().y),
                    },
                    bus_end: point(bar.center().x, bar.center().y + length * along),
                });
            }
        }
    }
    spread(&mut lines);
    Layout { cards, bars, lines }
}

/// Which side of a bar a card is on.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn of(card: &Bounds<Pixels>, bar: &Bounds<Pixels>) -> Self {
        if card.center().x < bar.center().x {
            Self::Left
        } else {
            Self::Right
        }
    }
}

/// The middle of each bus's bar, then its length, as shares of the whole.
fn bar(bus: Bus) -> (f32, f32, f32) {
    match bus {
        Bus::Kcan => (0.332, 0.5, 0.34),
        Bus::Ptcan => (0.668, 0.335, 0.23),
        Bus::Fcan => (0.668, 0.665, 0.17),
    }
}

/// Moves apart the lines that leave the same side of one card.
fn spread(lines: &mut [Line]) {
    let ends: Vec<(Point<Pixels>, Pixels)> = lines
        .iter()
        .map(|line| (line.card_end, line.bus_end.y))
        .collect();
    for line in lines {
        let together = ends.iter().filter(|(end, _)| *end == line.card_end);
        let count = together.clone().count() as f32;
        let above = together.filter(|(_, y)| *y < line.bus_end.y).count() as f32;
        line.card_end.y += px((above - (count - 1.) / 2.) * LINE_GAP);
    }
}

/// A smooth curve, as its two ends and what pulls each.
pub type Curve = [Point<Pixels>; 4];

impl Line {
    pub fn curve(&self) -> Curve {
        let reach = point((self.bus_end.x - self.card_end.x) * 0.52, px(0.));
        [
            self.card_end,
            self.card_end + reach,
            self.bus_end - reach,
            self.bus_end,
        ]
    }
}

/// The part of a curve between two shares of the way along it.
pub fn stretch(curve: Curve, from: f32, to: f32) -> Curve {
    // Cuts off the end, then the start of what is left. De Casteljau's construction.
    let (start, _) = cut(curve, to);
    let (_, stretch) = cut(start, if to > 0. { from / to } else { 0. });
    stretch
}

fn cut([a, b, c, d]: Curve, at: f32) -> (Curve, Curve) {
    let mix = |from: Point<Pixels>, to: Point<Pixels>| from + (to - from) * at;
    let (ab, bc, cd) = (mix(a, b), mix(b, c), mix(c, d));
    let (abc, bcd) = (mix(ab, bc), mix(bc, cd));
    let middle = mix(abc, bcd);
    ([a, ab, abc, middle], [middle, bcd, cd, d])
}

#[cfg(test)]
mod tests {
    use cancraft_core::module::Node;

    use super::*;

    fn unit(key: &str, buses: &[Bus]) -> Wired {
        Wired {
            part: Part::Unit(key.into()),
            buses: buses.into(),
        }
    }

    fn car(more: usize) -> Vec<Wired> {
        let mut parts = vec![
            unit("switches", &[Bus::Ptcan, Bus::Fcan]),
            unit("junction box", &Bus::ALL),
            unit("lights", &[Bus::Kcan]),
            unit("engine", &[Bus::Ptcan]),
            Wired {
                part: Part::Hub,
                buses: Bus::ALL.into(),
            },
        ];
        parts.extend((1..=more).map(|number| Wired {
            part: Part::Module(Node::new(number as u8)),
            buses: vec![Bus::Kcan],
        }));
        parts
    }

    fn area(parts: &[Wired]) -> Size<Pixels> {
        size(LEAST_WIDTH, least_height(parts))
    }

    #[test]
    fn nothing_overlaps_however_many_there_are() {
        for more in [0, 2, 15] {
            let parts = car(more);
            let area = area(&parts);
            let layout = lay_out(&parts, area);
            assert_eq!(layout.cards.len(), parts.len());
            let mut boxes: Vec<_> = layout.cards.iter().map(|(_, card)| *card).collect();
            boxes.extend(layout.bars.iter().map(|(_, bar)| *bar));
            for (index, first) in boxes.iter().enumerate() {
                assert!(first.top() >= px(0.) && first.bottom() <= area.height);
                assert!(first.left() >= px(0.) && first.right() <= area.width);
                for second in &boxes[index + 1..] {
                    assert!(!first.intersects(second), "{first:?} and {second:?}");
                }
            }
        }
    }

    #[test]
    fn every_connection_has_one_line_that_reaches_both_ends() {
        let parts = car(2);
        let layout = lay_out(&parts, area(&parts));
        let connections: usize = parts.iter().map(|it| it.buses.len()).sum();
        assert_eq!(layout.lines.len(), connections);
        for line in &layout.lines {
            let card = layout.cards.iter().find(|(part, _)| *part == line.part);
            let bar = layout.bars.iter().find(|(bus, _)| *bus == line.bus);
            let (card, bar) = (card.unwrap().1, bar.unwrap().1);
            let edge = line.card_end;
            assert!(edge.x == card.left() || edge.x == card.right());
            assert!(edge.y > card.top() && edge.y < card.bottom());
            assert!(line.bus_end.y >= bar.top() && line.bus_end.y <= bar.bottom());
        }
        // No two leave a card from the same point.
        for (index, line) in layout.lines.iter().enumerate() {
            let others = &layout.lines[index + 1..];
            assert!(others.iter().all(|other| other.card_end != line.card_end));
        }
    }

    #[test]
    fn parts_sit_by_the_buses_they_are_on() {
        let parts = car(0);
        let layout = lay_out(&parts, area(&parts));
        let middle = |part: Part| {
            let card = layout.cards.iter().find(|(it, _)| *it == part).unwrap();
            card.1.center()
        };
        let named = |key: &str| middle(Part::Unit(key.into()));
        assert!(named("lights").x < middle(Part::Hub).x);
        assert_eq!(named("junction box").x, middle(Part::Hub).x);
        assert!(named("engine").x > middle(Part::Hub).x);
        // Nearer its only bus, whatever order the file is in.
        assert!(named("engine").y < named("switches").y);
    }

    #[test]
    fn a_stretch_of_a_curve_stays_on_it() {
        let at = |x: f32, y: f32| point(px(x), px(y));
        let curve = [at(0., 0.), at(52., 0.), at(48., 100.), at(100., 100.)];
        assert_eq!(stretch(curve, 0., 1.), curve);
        let half = stretch(curve, 0.5, 1.);
        assert_eq!(half[0], at(50., 50.));
        assert_eq!(half[3], curve[3]);
        assert_eq!(stretch(curve, 0., 0.)[3], curve[0]);
    }
}
