//! The car's controls as things to press and drag. Each shows where the control is, whoever moved it.

use cancraft_core::fake_car::{Control, Dsc, Kind, Looks};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Toggle, ToggleGroup};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Styled as _, Subscription, Window, div, px,
};

use super::FakeCar;
use crate::look::{self, Look as _};

/// The controls that a page shows. A slider needs somewhere to keep its place, and can only be in one
/// place, so every page has its own.
pub struct Deck {
    car: Entity<FakeCar>,
    dials: Vec<(Control, Entity<SliderState>)>,
    _turned: Vec<Subscription>,
}

/// Whether it is dragged and not clicked.
pub fn is_dial(control: Control) -> bool {
    match control.kind() {
        Kind::Dial { .. } => true,
        Kind::Choice(names) => names.len() > 3,
        Kind::Button | Kind::Switch => false,
    }
}

impl Deck {
    pub fn new<V: 'static>(
        car: Entity<FakeCar>,
        controls: impl IntoIterator<Item = Control>,
        cx: &mut Context<V>,
    ) -> Self {
        let (mut dials, mut turned) = (Vec::new(), Vec::new());
        let parked = car.read(cx).controls();
        for control in controls.into_iter().filter(|it| is_dial(*it)) {
            let (most, step) = match control.kind() {
                Kind::Choice(names) => ((names.len() - 1) as f32, 1.),
                _ => (1., 0.005),
            };
            let slider = cx.new(|_| {
                let slider = SliderState::new().min(0.).max(most).step(step);
                slider.default_value(parked.get(control))
            });
            let worked = car.clone();
            turned.push(cx.subscribe(&slider, move |_, _, event, cx| {
                if let SliderEvent::Change(value) = event {
                    let position = value.end();
                    worked.update(cx, |car, cx| car.work(control, position, cx));
                }
            }));
            dials.push((control, slider));
        }
        Self {
            car,
            dials,
            _turned: turned,
        }
    }

    /// Call when the car changes, as another page or a click on the picture may have moved one.
    pub fn follow(&self, window: &mut Window, cx: &mut App) {
        let controls = self.car.read(cx).controls();
        for (control, slider) in &self.dials {
            let position = controls.get(*control);
            if slider.read(cx).value().end() != position {
                slider.update(cx, |slider, cx| slider.set_value(position, window, cx));
            }
        }
    }

    /// Without its name, except on a button.
    pub fn render(&self, control: Control, cx: &App) -> AnyElement {
        let car = self.car.read(cx);
        let disabled = car.looks().is_none();
        let at = car.controls();
        let name = control.name();
        let worked = self.car.clone();
        let id = ("work", control as usize);
        if let Some((_, slider)) = self.dials.iter().find(|(it, _)| *it == control) {
            let label = match control.kind() {
                Kind::Dial { from, to, .. } => format!("{name}, from {from} to {to}"),
                _ => name.into(),
            };
            return div()
                .id(id)
                .test_support()
                .w_full()
                .child(
                    Slider::new(slider)
                        .disabled(disabled)
                        .accessibility_label(label),
                )
                .into_any_element();
        }
        match control.kind() {
            Kind::Choice(names) => {
                let chosen = at.choice(control);
                let choices = names
                    .iter()
                    .enumerate()
                    .map(|(index, name)| Toggle::new(*name).label(*name).checked(index == chosen));
                ToggleGroup::new(id)
                    .segmented()
                    .single()
                    .small()
                    .disabled(disabled)
                    .accessibility_label(name)
                    .children(choices)
                    .on_click(move |checked: &Vec<bool>, _, cx| {
                        // Clicking the chosen one again leaves it chosen.
                        if let Some(index) = checked.iter().position(|it| *it) {
                            worked.update(cx, |car, cx| car.work(control, index as f32, cx));
                        }
                    })
                    .into_any_element()
            }
            Kind::Switch | Kind::Dial { .. } => Switch::new(id)
                .checked(at.is_on(control))
                .disabled(disabled)
                .accessibility_label(name)
                .on_change(move |on: &bool, _, cx| {
                    let position = f32::from(u8::from(*on));
                    worked.update(cx, |car, cx| car.work(control, position, cx));
                })
                .into_any_element(),
            Kind::Button => self.render_button(control, at.is_on(control), disabled, cx),
        }
    }

    fn render_button(&self, control: Control, down: bool, disabled: bool, cx: &App) -> AnyElement {
        let palette = cx.palette();
        let work = |position: f32| {
            let car = self.car.clone();
            move |cx: &mut App| car.update(cx, |car, cx| car.work(control, position, cx))
        };
        let (press, release, release_outside) = (work(1.), work(0.), work(0.));
        // Not a `Button`, which only knows about a whole click.
        div()
            .id(("work", control as usize))
            .test_support()
            .flex_none()
            .h(look::BUTTON)
            .px_2p5()
            .content_center()
            .rounded(px(6.))
            .border_1()
            .border_color(palette.strong_line)
            .font_medium()
            .when(disabled, |this| this.text_color(palette.faint))
            .map(|this| match down {
                true => this.bg(palette.button).text_color(palette.on_button),
                false => this.hover(|this| this.bg(palette.hover)),
            })
            .child(control.name())
            .when(!disabled, |this| {
                this.on_mouse_down(MouseButton::Left, move |_, _, cx| press(cx))
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| release(cx))
            })
            .when(down, |this| {
                this.on_mouse_up_out(MouseButton::Left, move |_, _, cx| release_outside(cx))
            })
            .into_any_element()
    }
}

/// What pressing a button has come to, where that is more than being held.
pub fn result(control: Control, looks: &Looks) -> Option<String> {
    let on = |on: bool| if on { "On" } else { "Off" };
    let text = match control {
        Control::Hazards => on(looks.hazards),
        Control::FrontFogs => on(looks.lamps().front_fogs),
        Control::RearFogs => on(looks.lamps().rear_fogs),
        Control::MButton => on(looks.m_mode),
        Control::Lock => match looks.locked {
            true => "Locked",
            false => "Unlocked",
        },
        Control::Dtc => match looks.dsc() {
            Dsc::On => "DSC on",
            Dsc::Dtc => "DTC",
            Dsc::Off => "DSC off",
            Dsc::Fault => "DSC broken",
        },
        Control::SeatHeating => match looks.seat_heating {
            0 => "Off",
            level => return Some(format!("Level {level}")),
        },
        _ => return None,
    };
    Some(text.into())
}
