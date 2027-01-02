//! Beside the settings: what the module measures, what is wrong, and what it may send.

use cancraft_core::can::Access;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Definition, Kind, Value};
use cancraft_engine::{Module, ModuleRequest};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, WeakEntity, Window, div,
};

use super::{ModulePage, Reach, reach};
use crate::car::{access_label, module_status};
use crate::inspector::{block, fact, saved_as, section};
use crate::known::{module_name, readable};
use crate::look::{Look as _, button};
use crate::shell::dot;

impl ModulePage {
    pub(super) fn render_detail(
        &self,
        definition: &Definition,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let state = self.live.read(cx).state().clone();
        let module = state.modules.get(&self.address);
        let announced = module.and_then(Module::announcement);
        let ready = reach(&state, &self.address) == Reach::Ready;

        let wrong = definition.faults.iter().filter(|fault| {
            announced
                .is_some_and(|it| it.faults.checked_shr(fault.bit.into()).unwrap_or(0) & 1 == 1)
        });
        let wrong: Vec<_> = wrong
            .map(|fault| {
                h_flex()
                    .id(SharedString::from(format!("fault-{}", fault.key)))
                    .test_support()
                    .items_start()
                    .gap_2()
                    .text_color(palette.warning)
                    .child(div().pt_1p5().child(dot(palette.warning)))
                    .child(div().min_w_0().child(fault.name.clone()))
            })
            .collect();

        let readings = definition.readings.iter().map(|reading| {
            let value = module.and_then(|module| module.readings.get(&reading.id));
            let colour = if ready { palette.ink } else { palette.faint };
            h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(palette.quiet)
                        .child(reading.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(colour)
                        .child(value.map_or_else(|| "–".into(), |it| says(&reading.kind, it))),
                )
        });

        v_flex()
            .children(self.render_chosen_button(definition, cx))
            .children((!wrong.is_empty()).then(|| section("Faults", palette).children(wrong)))
            .children((!definition.readings.is_empty()).then(|| {
                let title = if ready {
                    "Live readings"
                } else {
                    "Last readings"
                };
                section(title, palette).children(readings)
            }))
            .children(self.render_chosen_point(definition, cx))
            .children(announced.map(|it| {
                let saved = module.and_then(|module| module.saved_access);
                self.render_access(definition, it.access, saved, ready, cx)
            }))
    }

    pub(super) fn render_about(
        &self,
        definition: Option<&Definition>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let state = self.live.read(cx).state();
        let module = state.modules.get(&self.address);
        let announced = module.and_then(Module::announcement);
        let how = match &self.address {
            ModuleAddress::Can(node) => format!("K-CAN, number {}", node.number()),
            ModuleAddress::Usb(port) => format!("USB, {port}"),
        };
        let facts = [
            ("Status", Some(module_status(module).to_owned())),
            ("Connected", Some(how)),
            ("Version", announced.map(|it| it.version.to_string())),
        ];
        let facts = facts.into_iter().filter_map(|(name, value)| {
            let value = div().min_w_0().truncate().child(value?);
            Some(fact(name, palette).child(value))
        });

        block(palette)
            .gap_3()
            .children(
                definition.map(|it| div().text_color(palette.text).child(it.description.clone())),
            )
            .child(v_flex().gap_1p5().children(facts))
    }

    /// Why this could leave the module out of reach. Going back to a saved `listen` silences it as
    /// surely as choosing that.
    pub(super) fn may_go_silent(&self, request: &ModuleRequest, cx: &App) -> Option<&'static str> {
        let goes_back = matches!(request, ModuleRequest::Revert | ModuleRequest::Restart);
        if !goes_back || matches!(self.address, ModuleAddress::Usb(_)) {
            return None;
        }
        let module = self.live.read(cx).state().modules.get(&self.address)?;
        match module.saved_access {
            Some(Access::Listen) => Some("It is saved as listen only, so it goes silent at once."),
            Some(Access::Modules | Access::Car) => None,
            None => Some(
                "What it may send once it has gone back is not known, as that has not been read. \
                 If it is saved as listen only, it goes silent at once.",
            ),
        }
    }

    pub(super) fn confirm_silence(
        &self,
        request: ModuleRequest,
        why: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = module_name(self.live.read(cx).state(), &self.address);
        let (title, go) = match request {
            ModuleRequest::Restart => (format!("Restart {name}?"), "Restart"),
            _ => (format!("Revert {name}?"), "Revert"),
        };
        let page = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (page, request) = (page.clone(), request.clone());
            dialog
                .title(title.clone())
                .description(
                    div()
                        .id("may-go-silent")
                        .test_support()
                        .child(format!("{why} {ONLY_USB}")),
                )
                .confirm()
                .ok_text(go)
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = page.update(cx, |this, cx| {
                        this.replace_settings(request.clone(), window, cx);
                    });
                    true
                })
        });
    }

    /// Kept away from the settings, because it decides what reaches the car.
    fn render_access(
        &self,
        definition: &Definition,
        current: Access,
        saved: Option<Access>,
        ready: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let (page, name) = (cx.entity().downgrade(), definition.name.clone());
        let over_can = matches!(self.address, ModuleAddress::Can(_));
        section("What this module may send on K-CAN", palette)
            .child(
                h_flex().child(
                    button("module-access")
                        .label(access_label(current))
                        .dropdown_caret(true)
                        .disabled(!ready)
                        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                            [Access::Listen, Access::Modules, Access::Car]
                                .into_iter()
                                .fold(menu, |menu, access| {
                                    let (page, name) = (page.clone(), name.clone());
                                    menu.item(
                                        PopupMenuItem::new(access_label(access))
                                            .checked(access == current)
                                            .disabled(access == current)
                                            .on_click(move |_, window, cx| {
                                                let page = page.clone();
                                                confirm(page, &name, access, over_can, window, cx);
                                            }),
                                    )
                                })
                        }),
                ),
            )
            .children(saved.filter(|it| *it != current).map(|it| {
                saved_as(access_label(it).to_owned(), palette)
                    .id("saved-access")
                    .test_support()
            }))
            .child(
                div()
                    .text_color(palette.quiet)
                    .child("This is the module's own limit, whether or not a hub is connected."),
            )
    }
}

const ONLY_USB: &str = "K-CAN cannot reach it after that, and only a USB cable can change it back.";

fn confirm(
    page: WeakEntity<ModulePage>,
    name: &str,
    access: Access,
    over_can: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, text, change) = match access {
        Access::Listen if over_can => (
            format!("Make {name} listen only?"),
            "It goes silent at once, and K-CAN cannot reach it any more. Only a USB cable can \
             change it back, unless the module restarts with a higher level saved.",
            "Silence it",
        ),
        Access::Listen => (
            format!("Make {name} listen only?"),
            "It sends nothing at all on K-CAN, so the hub will not see it either.",
            "Silence it",
        ),
        Access::Modules => (
            format!("Let {name} send to our modules?"),
            "It says it is there and can send to our other modules. It sends nothing that the \
             car's own units act on.",
            "Allow",
        ),
        Access::Car => (
            format!("Let {name} command the car?"),
            "It can send messages that the car's own units act on, even with no hub or computer \
             connected.",
            "Allow",
        ),
    };
    let variant = match access {
        Access::Modules => ButtonVariant::Primary,
        // Enter on its own does not agree to these.
        Access::Listen | Access::Car => ButtonVariant::Danger,
    };
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let page = page.clone();
        dialog
            .title(title.clone())
            .description(text)
            .confirm()
            .ok_text(change)
            .ok_variant(variant)
            .on_ok(move |_, _, cx| {
                let _ = page.update(cx, |this, _| {
                    this.ask(ModuleRequest::SetAccess { access });
                });
                true
            })
    });
}

/// `13.8 V`. Long times are in hours and minutes.
pub(super) fn says(kind: &Kind, value: &Value) -> String {
    match (kind, value) {
        (Kind::Number { unit, .. }, Value::Number(seconds)) if unit == "s" && *seconds >= 60. => {
            let minutes = (*seconds / 60.) as u64;
            match (minutes / 60, minutes % 60) {
                (0, minutes) => format!("{minutes} min"),
                (hours, minutes) => format!("{hours} h {minutes} min"),
            }
        }
        (Kind::Number { unit, scale, .. }, Value::Number(number)) => {
            let text = format!("{number:.*} {unit}", readable(*scale, *number));
            text.trim_end().to_owned()
        }
        (Kind::Choice { options, .. }, Value::Choice(chosen)) => {
            let option = options.iter().find(|option| option.value == *chosen);
            option.map_or_else(|| chosen.to_string(), |option| option.name.clone())
        }
        (_, Value::Toggle(on)) => if *on { "On" } else { "Off" }.into(),
        _ => "–".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_are_written_for_people() {
        let pad = Definition::parse(include_str!("../../../../modules/button-pad.toml")).unwrap();
        let uptime = |seconds| says(&pad.readings[0].kind, &Value::Number(seconds));
        assert_eq!(uptime(59.), "59 s");
        assert_eq!(uptime(150.), "2 min");
        assert_eq!(uptime(7_260.), "2 h 1 min");
        let supply = &pad.readings[1].kind;
        assert_eq!(says(supply, &Value::Number(13.8)), "13.8 V");
    }
}
