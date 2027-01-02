//! Steering curves as a chart, where each point can be raised and lowered.
//!
//! A point stops at its neighbours, so a curve that gives more assistance at speed cannot be drawn.
//! Its speed stays where it is.

use cancraft_core::module::curve::{Curve, MAX_MILLIAMPS, POINTS};
use cancraft_core::module::{Definition, Kind, Setting, Value};
use cancraft_engine::State;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Toggle, ToggleGroup};
use gpui_kit::component::{Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, DragMoveEvent, EmptyView, EntityId, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, PathBuilder, Pixels,
    Point as Place, Role, SharedString, StatefulInteractiveElement as _, Styled, Window, actions,
    canvas, div, fill, linear_color_stop, linear_gradient, point, px, relative, size,
};

use super::settings::Edit;
use super::{ModulePage, Reach, reach};
use crate::inspector::{fact, section};
use crate::look::Look as _;
use crate::shell::dot;
use crate::shortcut;

actions!(curve, [Raise, Lower, Before, After, Finish, GiveUp]);

const CONTEXT: &str = "Curve";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        shortcut("up", Raise, Some(CONTEXT), cx),
        shortcut("down", Lower, Some(CONTEXT), cx),
        shortcut("left", Before, Some(CONTEXT), cx),
        shortcut("right", After, Some(CONTEXT), cx),
        shortcut("enter", Finish, Some(CONTEXT), cx),
        shortcut("escape", GiveUp, Some(CONTEXT), cx),
    ]);
}

/// Finer than anyone could feel.
const STEP: u16 = 5;
/// The speeds that are written under the chart, which always shows this far.
const EVERY_KPH: u16 = 40;
const SHOWS_KPH: u16 = 200;
/// Around a point, so it is easy to take hold of.
const HOLD: Pixels = px(26.);

/// A point being dragged, on the page it belongs to.
struct Held(EntityId);

impl ModulePage {
    /// The curve being looked at. The one in use, until another is chosen.
    fn curve_shown(&self, definition: &Definition, setting: &Setting, cx: &Context<Self>) -> u16 {
        let chosen = self.curve.filter(|id| setting.ids().any(|it| it == *id));
        let in_use = self.curve_in_use(definition, setting, cx).flatten();
        chosen.or(in_use).unwrap_or(setting.id)
    }

    /// The curve the module is following, or none while assistance is off. Nothing if not known.
    fn curve_in_use(
        &self,
        definition: &Definition,
        setting: &Setting,
        cx: &Context<Self>,
    ) -> Option<Option<u16>> {
        // Its choices are off and then each curve in turn, as the firmware reads them.
        let active = definition.settings.iter().find(|it| it.key == "active")?;
        let Value::Choice(choice) = self.shown(active.id, cx)? else {
            return None;
        };
        let index = u16::from(choice).checked_sub(1);
        Some(index.and_then(|index| setting.ids().nth(index.into())))
    }

    /// The curve as it is drawn, which may be part way through being changed.
    fn drawn(&self, id: u16, cx: &Context<Self>) -> Option<Curve> {
        if let Some(Edit::Drawing(curve)) = self.edits.get(&id) {
            return Some(curve.clone());
        }
        match self.shown(id, cx)? {
            Value::SteeringCurve(curve) => Some(curve),
            _ => None,
        }
    }

    /// The curve a restart would bring back.
    fn saved_curve(&self, id: u16, cx: &Context<Self>) -> Option<Curve> {
        let module = self.live.read(cx).state().modules.get(&self.address)?;
        match module.saved.get(&id)? {
            Value::SteeringCurve(curve) => Some(curve.clone()),
            _ => None,
        }
    }

    /// Takes hold of a point. Nothing moves until the pointer does.
    fn hold(&mut self, id: u16, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_drawing(window, cx);
        self.point = index;
        window.focus(&self.chart, cx);
        if self.can_change(id, cx)
            && let Some(curve) = self.drawn(id, cx)
        {
            self.edits.insert(id, Edit::Drawing(curve));
        }
        cx.notify();
    }

    fn drag(&mut self, id: u16, share: f32, cx: &mut Context<Self>) {
        // Given up on with the Escape key, or the module went away.
        let Some(Edit::Drawing(curve)) = self.edits.get_mut(&id) else {
            return;
        };
        let steps = share * f32::from(MAX_MILLIAMPS) / f32::from(STEP);
        *curve = with_point(curve, self.point, steps.round().max(0.) as u16 * STEP);
        cx.notify();
    }

    fn nudge(&mut self, id: u16, up: bool, cx: &mut Context<Self>) {
        let Some(curve) = self.drawn(id, cx).filter(|_| self.can_change(id, cx)) else {
            return;
        };
        let now = curve.points()[self.point].milliamps;
        let next = match up {
            true => (now / STEP + 1) * STEP,
            false => now.saturating_sub(1) / STEP * STEP,
        };
        let curve = with_point(&curve, self.point, next);
        self.edits.insert(id, Edit::Drawing(curve));
        cx.notify();
    }

    /// The person has let go, so the module tries the whole curve, once.
    pub(super) fn finish_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let drawn = self.edits.iter().find_map(|(id, edit)| match edit {
            Edit::Drawing(curve) => Some((*id, curve.clone())),
            _ => None,
        });
        if let Some((id, curve)) = drawn {
            self.finish(id, Some(Value::SteeringCurve(curve)), window, cx);
        }
    }

    fn give_up_drawing(&mut self, cx: &mut Context<Self>) {
        self.edits
            .retain(|_, edit| !matches!(edit, Edit::Drawing(_)));
        cx.notify();
    }

    pub(super) fn render_curves(
        &self,
        definition: &Definition,
        setting: &Setting,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let id = self.curve_shown(definition, setting, cx);
        let in_use = match self.curve_in_use(definition, setting, cx) {
            Some(Some(it)) if it == id => "In use now",
            Some(Some(_)) => "Not in use",
            Some(None) => "Not in use, as assistance is off",
            None => "",
        };
        let ids: Vec<_> = setting.ids().collect();
        let tabs = ids.iter().enumerate().map(|(index, it)| {
            Toggle::new(SharedString::from(format!("curve-{}", index + 1)))
                .label(format!("{} {}", setting.name, index + 1))
                .children(
                    self.saved_instead(*it, cx)
                        .map(|_| dot(palette.quiet).ml_1p5()),
                )
                .checked(*it == id)
        });
        let choose = ToggleGroup::new("choose-curve")
            .segmented()
            .single()
            .small()
            .accessibility_label("Which curve to look at")
            .children(tabs)
            .on_click(cx.listener(move |this, checked: &Vec<bool>, window, cx| {
                this.finish_drawing(window, cx);
                // Clicking the chosen one again leaves it chosen.
                if let Some(index) = checked.iter().position(|it| *it) {
                    this.curve = Some(ids[index]);
                }
                cx.notify();
            }));
        let refused = match self.edits.get(&id) {
            Some(Edit::Refused(why)) => Some(why.clone()),
            _ => None,
        };
        let drawn = self.drawn(id, cx);
        let differs = drawn
            .as_ref()
            .zip(self.saved_curve(id, cx))
            .is_some_and(|(drawn, saved)| *drawn != saved);
        let chart = match drawn {
            Some(curve) => self.render_chart(definition, setting, id, &curve, window, cx),
            None => div()
                .py_4()
                .text_color(palette.faint)
                .child("Not read yet")
                .into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_h(px(340.))
            .px_4()
            .pt_4()
            .pb_3()
            .gap_3()
            .child(
                h_flex()
                    .flex_none()
                    .gap_3()
                    .child(choose)
                    .child(div().text_color(palette.quiet).child(in_use)),
            )
            .children(refused.map(|why| {
                div()
                    .id(SharedString::from(format!("refused-{id}")))
                    .test_support()
                    .text_color(palette.warning)
                    .child(why)
            }))
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(div().font_medium().child("Valve current"))
                    .child(
                        div()
                            .text_color(palette.quiet)
                            .child("mA, against road speed. More is lighter."),
                    )
                    .children(differs.then(|| {
                        div()
                            .id("dashed")
                            .test_support()
                            .text_color(palette.quiet)
                            .child("The dashed line is what is saved.")
                    })),
            )
            .child(chart)
            .into_any_element()
    }

    fn render_chart(
        &self,
        definition: &Definition,
        setting: &Setting,
        id: u16,
        curve: &Curve,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let widest = widest(curve);
        let has_keyboard = self.chart.is_focused(window);
        let across = |kph: f32| kph / f32::from(widest);
        let down = |milliamps: f32| 1. - milliamps / f32::from(MAX_MILLIAMPS);

        let levels = (0..=MAX_MILLIAMPS).step_by(200).map(|milliamps| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(relative(down(milliamps.into())))
                .h(px(1.))
                .bg(palette.line)
                .child(
                    div()
                        .absolute()
                        .left(px(-48.))
                        .top(px(-9.))
                        .w(px(36.))
                        .text_right()
                        .text_xs()
                        .text_color(palette.quiet)
                        .child(milliamps.to_string()),
                )
        });
        let speeds = (0..=widest).step_by(EVERY_KPH.into()).map(|kph| {
            div()
                .absolute()
                .left(relative(across(kph.into())))
                .ml(px(-32.))
                .bottom(px(-28.))
                .w(px(64.))
                .text_center()
                .text_xs()
                .text_color(palette.quiet)
                .child(match kph == widest {
                    true => format!("{kph} km/h"),
                    false => kph.to_string(),
                })
        });

        let marks = curve.points().iter().enumerate().map(|(index, it)| {
            let chosen = index == self.point;
            let wide = if chosen { px(11.) } else { px(8.) };
            let mark = div()
                .size(wide)
                .rounded_full()
                .border_2()
                .border_color(if chosen && has_keyboard {
                    palette.focus
                } else {
                    palette.ink
                })
                .bg(if chosen { palette.ink } else { palette.panel });
            let point = div()
                .id(("point", index))
                .test_support()
                .absolute()
                .left(relative(across(it.kph)))
                .top(relative(down(it.milliamps.into())))
                .ml(-HOLD / 2.)
                .mt(-HOLD / 2.)
                .size(HOLD)
                .flex()
                .items_center()
                .justify_center()
                .child(mark)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.hold(id, index, window, cx)),
                );
            match self.can_change(id, cx) {
                true => point
                    .cursor_ns_resize()
                    .on_drag(Held(cx.entity_id()), |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| EmptyView)
                    }),
                false => point.cursor_pointer(),
            }
        });
        let marks: Vec<_> = marks.collect();

        let places = |curve: &Curve| {
            curve.points().map(|it| {
                let (x, y) = (across(it.kph), down(it.milliamps.into()));
                point(x, y)
            })
        };
        let saved = self.saved_curve(id, cx).filter(|saved| saved != curve);
        let saved = saved.map(|saved| places(&saved));
        let places = places(curve);
        let now = self
            .car_now(definition, setting, id, cx)
            .map(|(kph, milliamps)| point(across(kph.min(widest.into())), down(milliamps)));
        let (ink, aside) = (Hsla::from(palette.ink), Hsla::from(palette.faint));
        let line = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                shade(&places, bounds, ink, window);
                if let Some(now) = now {
                    let at = place(now, bounds);
                    let corner = point(at.x, bounds.top());
                    let upright = Bounds::new(corner, size(px(1.), bounds.size.height));
                    window.paint_quad(fill(upright, aside));
                    let corner = at - point(px(4.), px(4.));
                    let dot = Bounds::new(corner, size(px(9.), px(9.)));
                    window.paint_quad(fill(dot, aside).corner_radii(px(4.5)));
                }
                if let Some(saved) = &saved {
                    let dashes = PathBuilder::stroke(px(1.25)).dash_array(&[px(4.), px(4.)]);
                    stroke(dashes, saved, bounds, aside, window);
                }
                stroke(PathBuilder::stroke(px(1.5)), &places, bounds, ink, window);
            },
        )
        .absolute()
        .size_full();

        let chosen = curve.points()[self.point];
        div()
            .id("chart")
            .test_support()
            .track_focus(&self.chart)
            .key_context(CONTEXT)
            .role(Role::Slider)
            .aria_label(format!("Current at {} km/h", chosen.kph))
            .aria_value(format!("{} mA", chosen.milliamps))
            .on_action(cx.listener(move |this, _: &Raise, _, cx| this.nudge(id, true, cx)))
            .on_action(cx.listener(move |this, _: &Lower, _, cx| this.nudge(id, false, cx)))
            .on_action(cx.listener(|this, _: &Before, window, cx| {
                this.finish_drawing(window, cx);
                this.point = this.point.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &After, window, cx| {
                this.finish_drawing(window, cx);
                this.point = (this.point + 1).min(POINTS - 1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Finish, window, cx| this.finish_drawing(window, cx)))
            .on_action(cx.listener(|this, _: &GiveUp, _, cx| this.give_up_drawing(cx)))
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("plot")
                    .test_support()
                    .absolute()
                    .left(px(48.))
                    .right(px(28.))
                    .top(px(12.))
                    .bottom(px(34.))
                    .children(levels)
                    .children(speeds)
                    .child(line)
                    .children(marks)
                    .on_drag_move(
                        cx.listener(move |this, event: &DragMoveEvent<Held>, _, cx| {
                            if event.drag(cx).0 != cx.entity_id() {
                                return;
                            }
                            let from_bottom = event.bounds.bottom() - event.event.position.y;
                            this.drag(id, from_bottom / event.bounds.size.height, cx);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.finish_drawing(window, cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.finish_drawing(window, cx)),
                    ),
            )
            .into_any_element()
    }

    /// The speed and the current the module is asking for, when it is following this curve.
    fn car_now(
        &self,
        definition: &Definition,
        setting: &Setting,
        id: u16,
        cx: &Context<Self>,
    ) -> Option<(f32, f32)> {
        let state: &State = self.live.read(cx).state();
        let module = state.modules.get(&self.address)?;
        let in_use = self.curve_in_use(definition, setting, cx).flatten();
        if in_use != Some(id) || reach(state, &self.address) != Reach::Ready {
            return None;
        }
        let no_speed = definition.faults.iter().find(|it| it.key == "speed")?;
        if module.announcement()?.faults & 1 << no_speed.bit != 0 {
            return None;
        }
        let reading = |key: &str| {
            let reading = definition.readings.iter().find(|it| it.key == key)?;
            match module.readings.get(&reading.id)? {
                Value::Number(number) => Some(*number as f32),
                _ => None,
            }
        };
        Some((reading("speed")?, reading("target")?))
    }

    /// Beside the chart.
    pub(super) fn render_chosen_point(
        &self,
        definition: &Definition,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut settings = definition.settings.iter();
        let setting = settings.find(|it| matches!(it.kind, Kind::SteeringCurve { .. }))?;
        let id = self.curve_shown(definition, setting, cx);
        let palette = cx.palette();
        let saved = self.saved_curve(id, cx);
        let saved = saved.map(|it| it.points()[self.point].milliamps);
        let chosen = self
            .drawn(id, cx)
            .map(|curve| curve.points()[self.point])
            .map(|it| {
                section("Selected point", palette)
                    .child(fact("Speed", palette).child(format!("{} km/h", it.kph)))
                    .child(fact("Current", palette).child(format!("{} mA", it.milliamps)))
                    .children(saved.map(|saved| {
                        fact("Saved", palette)
                            .child(div().text_color(palette.quiet).child(format!("{saved} mA")))
                    }))
                    .children(self.can_change(id, cx).then(|| {
                        div().text_color(palette.quiet).child(
                            "Drag it, or use the arrow keys and then Enter. It stops at the \
                             points beside it, so the steering never gets lighter with speed.",
                        )
                    }))
            });
        let without = section("Without a speed signal", palette).child(
            div()
                .text_color(palette.text)
                .child("Assistance goes off, which is the heaviest steering, and a fault shows."),
        );
        Some(v_flex().children(chosen).child(without).into_any_element())
    }
}

/// The curve with one point moved, as far as the points beside it allow.
fn with_point(curve: &Curve, index: usize, milliamps: u16) -> Curve {
    let mut points = *curve.points();
    let most = match index {
        0 => MAX_MILLIAMPS,
        _ => points[index - 1].milliamps,
    };
    let least = points.get(index + 1).map_or(0, |it| it.milliamps);
    points[index].milliamps = milliamps.clamp(least, most);
    Curve::new(points).unwrap_or_else(|_| curve.clone())
}

/// How far the chart goes, which is somewhere a speed is written.
fn widest(curve: &Curve) -> u16 {
    let last = curve.points()[POINTS - 1].kph.ceil() as u16;
    last.next_multiple_of(EVERY_KPH).max(SHOWS_KPH)
}

/// From shares of the chart to somewhere in the window.
fn place(share: Place<f32>, bounds: Bounds<Pixels>) -> Place<Pixels> {
    let (width, height) = (bounds.size.width, bounds.size.height);
    bounds.origin + point(width * share.x, height * share.y)
}

fn stroke(
    mut path: PathBuilder,
    shares: &[Place<f32>],
    bounds: Bounds<Pixels>,
    colour: Hsla,
    window: &mut Window,
) {
    path.move_to(place(shares[0], bounds));
    for share in &shares[1..] {
        path.line_to(place(*share, bounds));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn shade(shares: &[Place<f32>], bounds: Bounds<Pixels>, colour: Hsla, window: &mut Window) {
    let (first, last) = (shares[0], shares[shares.len() - 1]);
    let mut path = PathBuilder::fill();
    path.move_to(place(point(first.x, 1.), bounds));
    for share in shares {
        path.line_to(place(*share, bounds));
    }
    path.line_to(place(point(last.x, 1.), bounds));
    path.close();
    if let Ok(path) = path.build() {
        let fade = linear_gradient(
            180.,
            linear_color_stop(colour.opacity(0.07), 0.),
            linear_color_stop(colour.opacity(0.), 1.),
        );
        window.paint_path(path, fade);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmw() -> Curve {
        let file = include_str!("../../../../modules/steering.toml");
        let definition = Definition::parse(file).unwrap();
        let mut kinds = definition.settings.into_iter().map(|it| it.kind);
        kinds
            .find_map(|kind| match kind {
                Kind::SteeringCurve { default } => Some(default),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn a_point_stops_at_the_points_beside_it() {
        let curve = bmw();
        let moved = |index, to| with_point(&curve, index, to).points()[index].milliamps;
        assert_eq!(moved(6, 350), 350);
        assert_eq!(moved(6, 0), 317);
        assert_eq!(moved(6, 860), 423);
        // The ends stop at what the valve is given at most, and at nothing.
        assert_eq!(moved(0, 2_000), MAX_MILLIAMPS);
        assert_eq!(moved(9, 0), 0);
        assert_eq!(moved(9, 900), 68);
    }

    #[test]
    fn the_chart_is_as_wide_as_the_curve() {
        let mut points = *bmw().points();
        assert_eq!(widest(&bmw()), 200);
        points[9].kph = 250.5;
        assert_eq!(widest(&Curve::new(points).unwrap()), 280);
    }
}
