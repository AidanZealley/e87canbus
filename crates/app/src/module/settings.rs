//! Each setting with its control. A change is sent once, when the person has finished making it.

use cancraft_core::module::curve::Curve;
use cancraft_core::module::{Definition, Kind, Setting, Value};
use cancraft_engine::ModuleRequest;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Subscription, Window, div, px,
};

use super::detail::says;
use super::{ModulePage, Reach, kept, reach};
use crate::inspector::saved_as;
use crate::known::decimals;
use crate::look::{self, Look as _, button};

/// How a setting differs from the module's own word for it.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Being typed or dragged. Nothing has been sent.
    Changing,
    /// The same for a steering curve, as it would be if they let go now.
    Drawing(Curve),
    /// Sent, and not answered yet.
    Trying(Value),
    /// The module has its own value still, for this reason.
    Refused(String),
}

impl Edit {
    /// The module has been asked, whatever it said.
    pub fn is_sent(&self) -> bool {
        match self {
            Self::Changing | Self::Drawing(_) => false,
            Self::Trying(_) | Self::Refused(_) => true,
        }
    }
}

/// A number can be dragged or typed. Both show the module's value unless it is being changed.
pub struct NumberField {
    text: Entity<InputState>,
    slider: Entity<SliderState>,
    _changes: [Subscription; 2],
}

impl ModulePage {
    /// Typing and dragging need something to keep their place in.
    pub(super) fn make_fields(
        &mut self,
        definition: &Definition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for setting in &definition.settings {
            let Kind::Number {
                scale, min, max, ..
            } = setting.kind
            else {
                continue;
            };
            for id in setting.ids() {
                self.numbers
                    .entry(id)
                    .or_insert_with(|| NumberField::new(id, scale, min, max, window, cx));
            }
        }
    }

    /// Puts what the module says in every field that nobody is changing.
    pub(super) fn show_numbers(&self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, field) in &self.numbers {
            if self.edits.get(id) == Some(&Edit::Changing) {
                continue;
            }
            let number = match self.shown(*id, cx) {
                Some(Value::Number(number)) => Some(number),
                _ => None,
            };
            let text = number
                .zip(self.setting(*id, cx))
                .map(|(number, setting)| written(&setting.kind, number))
                .unwrap_or_default();
            if field.text.read(cx).value() != text {
                field
                    .text
                    .update(cx, |field, cx| field.set_value(text, window, cx));
            }
            let place = number.unwrap_or_default() as f32;
            if field.slider.read(cx).value().end() != place {
                field
                    .slider
                    .update(cx, |slider, cx| slider.set_value(place, window, cx));
            }
        }
    }

    fn setting(&self, id: u16, cx: &Context<Self>) -> Option<Setting> {
        let state = self.live.read(cx).state();
        super::definition(state, &self.address)?
            .setting(id)
            .cloned()
    }

    /// What the module is using, or is about to be.
    pub(super) fn shown(&self, id: u16, cx: &Context<Self>) -> Option<Value> {
        if let Some(Edit::Trying(value)) = self.edits.get(&id) {
            return Some(value.clone());
        }
        let module = self.live.read(cx).state().modules.get(&self.address)?;
        module.settings.get(&id).cloned()
    }

    /// What a restart would bring back, if that is not what is in use.
    pub(super) fn saved_instead(&self, id: u16, cx: &Context<Self>) -> Option<Value> {
        let module = self.live.read(cx).state().modules.get(&self.address)?;
        let saved = module.saved.get(&id)?;
        (self.shown(id, cx)? != *saved).then(|| saved.clone())
    }

    pub(super) fn can_change(&self, id: u16, cx: &Context<Self>) -> bool {
        let state = self.live.read(cx).state();
        reach(state, &self.address) == Reach::Ready && self.shown(id, cx).is_some()
    }

    fn changing(&mut self, id: u16, cx: &mut Context<Self>) {
        if self.can_change(id, cx) {
            self.edits.insert(id, Edit::Changing);
            cx.notify();
        }
    }

    /// The person has finished with this setting. False when the value makes no sense, which they
    /// are told.
    pub(super) fn finish(
        &mut self,
        id: u16,
        value: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(setting) = self.setting(id, cx).filter(|_| self.can_change(id, cx)) else {
            return false;
        };
        self.edits.remove(&id);
        let value = value.and_then(|value| kept(&setting.kind, &value));
        let makes_sense = value.is_some();
        match value {
            None => {
                self.edits
                    .insert(id, Edit::Refused(not_changed(&setting.kind)));
            }
            Some(value) if self.shown(id, cx).as_ref() == Some(&value) => {}
            Some(value) => {
                self.edits.insert(id, Edit::Trying(value.clone()));
                self.ask(ModuleRequest::Try { id, value });
            }
        }
        self.show_numbers(window, cx);
        cx.notify();
        makes_sense
    }

    /// Finishes with a field if someone is part way through it.
    pub(super) fn finish_typing(
        &mut self,
        id: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.edits.get(&id) != Some(&Edit::Changing) {
            return true;
        }
        let Some(field) = self.numbers.get(&id) else {
            return true;
        };
        let typed = field.text.read(cx).value().trim().parse();
        self.finish(id, typed.ok().map(Value::Number), window, cx)
    }

    fn give_up(&mut self, id: u16, window: &mut Window, cx: &mut Context<Self>) {
        self.edits.remove(&id);
        self.show_numbers(window, cx);
        cx.notify();
    }

    pub(super) fn render_settings(
        &self,
        definition: &Definition,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut rows = Vec::new();
        let mut curves = None;
        for setting in &definition.settings {
            if let Kind::Button = setting.kind {
                rows.push(self.render_pad(setting, window, cx).into_any_element());
                continue;
            }
            if let Kind::SteeringCurve { .. } = setting.kind {
                curves = Some(self.render_curves(definition, setting, window, cx));
                continue;
            }
            for (index, id) in setting.ids().enumerate() {
                let (name, about) = match setting.count {
                    1 => (setting.name.clone(), setting.description.clone()),
                    _ => (format!("{} {}", setting.name, index + 1), String::new()),
                };
                rows.push(self.render_setting(id, name, about, &setting.kind, cx));
            }
        }
        v_flex()
            .min_h_full()
            .child(
                v_flex()
                    .flex_none()
                    .max_w(look::ARTICLE)
                    .px_4()
                    .py_2()
                    .children(rows),
            )
            .children(curves)
    }

    fn render_setting(
        &self,
        id: u16,
        name: String,
        about: String,
        kind: &Kind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let problem = match self.edits.get(&id) {
            Some(Edit::Refused(problem)) => Some(problem.clone()),
            _ => None,
        };
        let saved = self.saved_instead(id, cx).map(|it| {
            h_flex().justify_end().child(
                saved_as(says(kind, &it), palette)
                    .id(SharedString::from(format!("saved-{id}")))
                    .test_support(),
            )
        });
        let about = (!about.is_empty()).then(|| div().text_color(palette.quiet).child(about));
        v_flex()
            .id(SharedString::from(format!("setting-{id}")))
            .test_support()
            .flex_none()
            .gap_1()
            .py_2p5()
            .border_b_1()
            .border_color(palette.line)
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_medium().child(name.clone()))
                            .children(about),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .when(matches!(kind, Kind::Number { .. }), |it| it.w(px(320.)))
                            .min_h(look::BUTTON)
                            .justify_end()
                            .child(self.render_control(id, name, kind, cx)),
                    ),
            )
            .children(saved)
            .children(problem.map(|problem| {
                div()
                    .id(SharedString::from(format!("refused-{id}")))
                    .test_support()
                    .text_right()
                    .text_color(palette.warning)
                    .child(problem)
            }))
            .into_any_element()
    }

    fn render_control(
        &self,
        id: u16,
        name: String,
        kind: &Kind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let disabled = !self.can_change(id, cx);
        let control = SharedString::from(format!("control-{id}"));
        let Some(value) = self.shown(id, cx) else {
            return div()
                .text_color(palette.faint)
                .child("Not read yet")
                .into_any_element();
        };
        let page = cx.entity().downgrade();
        match (kind, value) {
            (Kind::Toggle { .. }, Value::Toggle(on)) => Switch::new(control)
                .checked(on)
                .disabled(disabled)
                .accessibility_label(name)
                .on_change(cx.listener(move |this, on: &bool, window, cx| {
                    this.finish(id, Some(Value::Toggle(*on)), window, cx);
                }))
                .into_any_element(),
            (Kind::Choice { options, .. }, Value::Choice(chosen)) => {
                let options = options.clone();
                let current = options.iter().find(|it| it.value == chosen);
                button(control)
                    .label(match current {
                        Some(option) => option.name.clone(),
                        None => format!("Unknown choice {chosen}"),
                    })
                    .dropdown_caret(true)
                    .disabled(disabled)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        options.iter().fold(menu, |menu, option| {
                            let (page, value) = (page.clone(), option.value);
                            menu.item(
                                PopupMenuItem::new(option.name.clone())
                                    .checked(value == chosen)
                                    .on_click(move |_, window, cx| {
                                        let _ = page.update(cx, |this, cx| {
                                            let value = Value::Choice(value);
                                            this.finish(id, Some(value), window, cx);
                                        });
                                    }),
                            )
                        })
                    })
                    .into_any_element()
            }
            (Kind::Number { unit, .. }, Value::Number(_)) => {
                let Some(field) = self.numbers.get(&id) else {
                    return div().into_any_element();
                };
                h_flex()
                    .w_full()
                    .gap_3()
                    .on_action(cx.listener(move |this, _: &Escape, window, cx| {
                        this.give_up(id, window, cx);
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("slider-{id}")))
                            .test_support()
                            .flex_1()
                            .child(
                                Slider::new(&field.slider)
                                    .disabled(disabled)
                                    .accessibility_label(name),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(84.))
                            .id(control)
                            .test_support()
                            .child(look::input(&field.text).disabled(disabled)),
                    )
                    .children((!unit.is_empty()).then(|| {
                        div()
                            .flex_none()
                            .text_color(palette.quiet)
                            .child(unit.clone())
                    }))
                    .into_any_element()
            }
            // The file changed under it.
            _ => div().into_any_element(),
        }
    }
}

impl NumberField {
    fn new(
        id: u16,
        scale: f64,
        min: f64,
        max: f64,
        window: &mut Window,
        cx: &mut Context<ModulePage>,
    ) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx));
        let slider = cx.new(|_| {
            SliderState::new()
                .max(max as f32)
                .min(min as f32)
                .step(scale as f32)
        });
        let typed = cx.subscribe_in(&text, window, move |this, text, event, window, cx| {
            match event {
                InputEvent::Change => this.changing(id, cx),
                // Also said when another app comes to the front, with half a number here still.
                InputEvent::Blur if text.focus_handle(cx).is_focused(window) => {}
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.finish_typing(id, window, cx);
                }
                InputEvent::Focus => {}
            }
        });
        let dragged = cx.subscribe_in(
            &slider,
            window,
            move |this, _, event, window, cx| match event {
                SliderEvent::Change(value) => {
                    this.changing(id, cx);
                    this.follow_slider(id, value.end(), window, cx);
                }
                // Unless what it belonged to went away before it was let go.
                SliderEvent::Release(value) => {
                    if this.edits.get(&id) == Some(&Edit::Changing) {
                        let value = Value::Number(f64::from(value.end()));
                        this.finish(id, Some(value), window, cx);
                    }
                }
            },
        );
        Self {
            text,
            slider,
            _changes: [typed, dragged],
        }
    }
}

impl ModulePage {
    /// The number moves with the thumb, so a value can be aimed for.
    fn follow_slider(&self, id: u16, place: f32, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(field), Some(setting)) = (self.numbers.get(&id), self.setting(id, cx)) else {
            return;
        };
        let text = written(&setting.kind, f64::from(place));
        field
            .text
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }
}

/// A number as precisely as the setting can hold it.
fn written(kind: &Kind, number: f64) -> String {
    match kind {
        Kind::Number { scale, .. } => format!("{number:.*}", decimals(*scale)),
        _ => number.to_string(),
    }
}

fn not_changed(kind: &Kind) -> String {
    match kind {
        Kind::Number { min, max, unit, .. } => {
            let range = format!("{} to {} {unit}", written(kind, *min), written(kind, *max));
            format!("Not changed. It can be {}.", range.trim_end())
        }
        _ => "Not changed. The module has no such value.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: &str = include_str!("../../../../modules/button-pad.toml");

    #[test]
    fn a_value_out_of_range_is_never_kept() {
        let brightness = &Definition::parse(PAD).unwrap().settings[0].kind;
        let number = |number| kept(brightness, &Value::Number(number));
        assert_eq!(number(50.4), Some(Value::Number(50.)));
        assert_eq!(number(129.), None);
        assert_eq!(number(f64::NAN), None);
        assert_eq!(not_changed(brightness), "Not changed. It can be 0 to 128.");
    }
}
