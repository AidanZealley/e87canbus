//! Pictures of the fake car. [`views`] works out what there is to see from what the car looks like
//! now, and this paints it to fit.

mod shape;
mod style;
mod views;

use std::borrow::Cow;

use cancraft_core::fake_car::Control;
use gpui_kit::{
    App, Bounds, IntoElement, PathBuilder, Pixels, Point, Styled, Window, canvas, point, px,
};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};

use crate::look::Look as _;
use style::{Ink, pen};
pub use views::{cabin, plan, says, side};

/// One picture. Everything in it is in millimetres from its top left, across and then down.
pub struct View {
    pub width: f32,
    pub height: f32,
    lines: Vec<Line>,
    pub labels: Vec<Label>,
    /// Later ones are in front.
    pub spots: Vec<Spot>,
}

#[derive(Debug, Clone)]
struct Line {
    /// SVG path data.
    path: Cow<'static, str>,
    at: Pose,
    ink: Ink,
}

pub struct Label {
    pub x: f32,
    pub y: f32,
    pub side: Side,
    pub name: Cow<'static, str>,
    /// What the part is doing.
    pub says: Option<String>,
}

/// Which side of its place some text is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Before,
    Around,
    After,
}

/// Somewhere that can be clicked to work a control.
pub struct Spot {
    pub control: Control,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where a shape is on the page. It is turned first, then flipped and then moved.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    /// In degrees, from across towards the shape's own second axis.
    turn: f32,
    about: (f32, f32),
    /// The shape's second axis runs up the page and not down it.
    flip: bool,
    by: (f32, f32),
}

const DOWN: Pose = Pose {
    turn: 0.,
    about: (0., 0.),
    flip: false,
    by: (0., 0.),
};
const UP: Pose = Pose { flip: true, ..DOWN };

impl Pose {
    fn turned(self, turn: f32, about: (f32, f32)) -> Self {
        Self {
            turn,
            about,
            ..self
        }
    }

    fn moved(self, x: f32, y: f32) -> Self {
        Self {
            by: (self.by.0 + x, self.by.1 + y),
            ..self
        }
    }

    fn place(&self, x: f32, y: f32) -> (f32, f32) {
        let (sin, cos) = self.turn.to_radians().sin_cos();
        let (x, y) = (x - self.about.0, y - self.about.1);
        let (x, y) = (
            x * cos - y * sin + self.about.0,
            x * sin + y * cos + self.about.1,
        );
        let y = if self.flip { -y } else { y };
        (x + self.by.0, y + self.by.1)
    }
}

impl View {
    /// The lines. It fills whatever it is put in, which should have the view's own proportions.
    pub fn paint(self) -> impl IntoElement + Styled {
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let scale = bounds.size.width.as_f32() / self.width;
                for line in &self.lines {
                    draw(line, bounds, scale, window, cx);
                }
            },
        )
    }
}

fn draw(line: &Line, bounds: Bounds<Pixels>, scale: f32, window: &mut Window, cx: &App) {
    let pen = pen(line.ink, cx.palette());
    let place = |x: f64, y: f64| -> Point<Pixels> {
        let (x, y) = line.at.place(x as f32, y as f32);
        bounds.origin + point(px(x * scale), px(y * scale))
    };
    if let Some(colour) = pen.fill
        && let Ok(path) = trace(&line.path, PathBuilder::fill(), place).build()
    {
        window.paint_path(path, colour);
    }
    if let Some(colour) = pen.line {
        let mut builder = PathBuilder::stroke(pen.width);
        if !pen.dashes.is_empty() {
            builder = builder.dash_array(pen.dashes);
        }
        if let Ok(path) = trace(&line.path, builder, place).build() {
            window.paint_path(path, colour);
        }
    }
}

fn trace(
    data: &str,
    mut path: PathBuilder,
    place: impl Fn(f64, f64) -> Point<Pixels>,
) -> PathBuilder {
    for segment in SimplifyingPathParser::from(data) {
        match segment.expect("the shapes are tested") {
            SimplePathSegment::MoveTo { x, y } => path.move_to(place(x, y)),
            SimplePathSegment::LineTo { x, y } => path.line_to(place(x, y)),
            SimplePathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => path.cubic_bezier_to(place(x, y), place(x1, y1), place(x2, y2)),
            SimplePathSegment::Quadratic { x1, y1, x, y } => {
                path.curve_to(place(x, y), place(x1, y1));
            }
            SimplePathSegment::ClosePath => path.close(),
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use cancraft_core::fake_car::{Car, Controls, Kind, Looks};

    use super::*;

    fn views(looks: &Looks) -> [View; 3] {
        [side(looks), plan(looks), cabin(looks)]
    }

    /// Every control as far as it goes, one after another.
    fn worked() -> Vec<(Control, Looks)> {
        let worked = Control::ALL.into_iter().map(|control| {
            let mut controls = Controls::default();
            controls.set(control, control.kind().worked());
            let mut car = Car::new();
            for _ in 0..20 {
                car.step(&controls);
            }
            (control, car.looks().clone())
        });
        worked.collect()
    }

    #[test]
    fn every_line_can_be_drawn_and_is_on_the_page() {
        for (control, looks) in worked() {
            for view in views(&looks) {
                for line in &view.lines {
                    for segment in SimplifyingPathParser::from(&*line.path) {
                        let (x, y) = match segment.unwrap() {
                            SimplePathSegment::MoveTo { x, y }
                            | SimplePathSegment::LineTo { x, y }
                            | SimplePathSegment::CurveTo { x, y, .. }
                            | SimplePathSegment::Quadratic { x, y, .. } => (x, y),
                            SimplePathSegment::ClosePath => continue,
                        };
                        let (x, y) = line.at.place(x as f32, y as f32);
                        let inside = (0. ..=view.width).contains(&x);
                        let inside = inside && (0. ..=view.height).contains(&y);
                        assert!(inside, "{control:?} puts {line:?} at {x}, {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn what_is_worked_can_be_seen() {
        let lines = |looks: &Looks| -> Vec<String> {
            let lines = views(looks).into_iter().flat_map(|view| view.lines);
            lines.map(|line| format!("{line:?}")).collect()
        };
        let parked = lines(Car::new().looks());
        // These are only in words.
        let unseen = [
            Control::Clutch,
            Control::Handbrake,
            Control::Fan,
            Control::SeatHeating,
            Control::Lock,
            Control::Unlock,
            Control::Dtc,
            Control::MButton,
            Control::DscFault,
        ];
        for (control, looks) in worked() {
            if !unseen.contains(&control) && control != Control::Ignition {
                assert_ne!(lines(&looks), parked, "{control:?} cannot be seen");
            }
        }
    }

    #[test]
    fn only_what_stays_where_it_is_put_is_worked_by_clicking_it() {
        for view in views(Car::new().looks()) {
            for spot in view.spots {
                assert!(
                    !matches!(spot.control.kind(), Kind::Button),
                    "{:?}",
                    spot.control
                );
                assert!(spot.x + spot.width <= view.width && spot.y + spot.height <= view.height);
            }
        }
    }
}
