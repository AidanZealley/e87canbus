//! Every bus, control unit and module, and whether each is there.
//!
//! Plain lists for now: the design for this page has not been chosen yet.

use e87_core::can::{Access, Bus};
use e87_core::hub::{BusStatus, Link};
use e87_engine::{Command, Module, ModuleStatus};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};

use crate::known::{is_awake, module_name};
use crate::live::{self, Live};
use crate::problems::{frames, grouped};

/// The user asked to see one bus's traffic.
pub struct OpenBus(pub Bus);

pub struct CarPage {
    live: Entity<Live>,
    _live_changed: Subscription,
}

impl EventEmitter<OpenBus> for CarPage {}

impl CarPage {
    pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
        // The trace is not watched. Units wake up rarely, and the hub's once-a-second report is
        // soon enough to notice.
        let _live_changed = cx.observe(&live, |_, _, cx| cx.notify());
        Self {
            live,
            _live_changed,
        }
    }

    fn render_bus(&self, status: &BusStatus, cx: &mut Context<Self>) -> impl IntoElement {
        let bus = status.bus;
        let rate = self.live.read(cx).rate(bus);
        let health = match status.link {
            Link::Up if rate > 0.0 => "Healthy",
            Link::Up => "Silent",
            Link::Missing => "Not fitted",
            Link::ErrorPassive => "Too many errors",
            Link::BusOff => "Shut off",
        };
        h_flex()
            .gap_3()
            .child(
                div().w_24().child(
                    Button::new(SharedString::from(format!("open-{bus}")))
                        .ghost()
                        .small()
                        .label(bus.label())
                        .tooltip("Show this bus in the sniffer")
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenBus(bus)))),
                ),
            )
            .child(div().w_32().child(health))
            .child(
                div()
                    .w_32()
                    .child(format!("{}/s", grouped(rate.round() as u64))),
            )
            .child(
                div()
                    .w_40()
                    .child(format!("{} lost", frames(status.dropped))),
            )
            .child(self.access_button(status))
    }

    /// Changes what may be sent on the bus.
    fn access_button(&self, status: &BusStatus) -> impl IntoElement + use<> {
        let (bus, current) = (status.bus, status.access);
        let live = self.live.clone();
        Button::new(SharedString::from(format!("access-{bus}")))
            .outline()
            .small()
            .label(access_label(current))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                [Access::Listen, Access::Modules, Access::Car]
                    .into_iter()
                    .fold(menu, |menu, access| {
                        let live = live.clone();
                        menu.item(
                            PopupMenuItem::new(access_label(access))
                                .checked(access == current)
                                .disabled(access > bus.highest_access())
                                .on_click(move |_, window, cx| {
                                    live.update(cx, |live, cx| {
                                        let command = Command::SetAccess { bus, access };
                                        live.attempt(command, window, cx);
                                    });
                                }),
                        )
                    })
            })
    }
}

pub fn access_label(access: Access) -> &'static str {
    match access {
        Access::Listen => "Listen only",
        Access::Modules => "Send to our modules",
        Access::Car => "Command the car",
    }
}

impl Render for CarPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.live.read(cx);
        let state = live.state().clone();
        let trace = live.trace().read(cx).latest().clone();
        let muted = cx.theme().muted_foreground;
        let section = |title: &'static str| {
            v_flex()
                .gap_2()
                .text_sm()
                .child(div().font_semibold().child(title))
        };
        let missing = state.definitions.iter().filter(|definition| {
            let mut seen = state.modules.values().filter_map(Module::announcement);
            !seen.any(|it| it.module_type == definition.module_type)
        });
        let modules = state
            .modules
            .iter()
            .map(|(address, module)| (module_name(&state, address), Some(module)))
            .chain(missing.map(|definition| (definition.name.clone(), None)))
            .map(|(name, module)| {
                let version = module.and_then(Module::announcement).map(|it| it.version);
                h_flex()
                    .gap_3()
                    .child(div().w_40().child(name))
                    .child(div().w_32().text_color(muted).child(status(module)))
                    .children(version.map(|version| version.to_string()))
            });
        let units = state.units.units.iter().map(|unit| {
            let buses: Vec<_> = unit.buses.iter().map(|bus| bus.label()).collect();
            let awake = is_awake(&trace, unit);
            h_flex()
                .gap_3()
                .child(div().w_40().child(unit.name.clone()))
                .child(div().w_32().text_color(muted).child(if awake {
                    "Awake"
                } else {
                    "Not heard"
                }))
                .child(div().text_color(muted).child(buses.join(", ")))
        });
        v_flex()
            .id("car")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_6()
            .child(
                section("Buses").children(
                    live::buses(&state)
                        .iter()
                        .map(|status| self.render_bus(status, cx).into_any_element())
                        .collect::<Vec<_>>(),
                ),
            )
            .child(section("Modules").children(modules))
            .child(section("Control units").children(units))
    }
}

fn status(module: Option<&Module>) -> &'static str {
    match module.map(|module| &module.status) {
        None => "Not heard",
        Some(ModuleStatus::Asking) => "Starting",
        Some(ModuleStatus::Online { .. }) => "Online",
        Some(ModuleStatus::Offline { .. }) => "Went quiet",
        Some(ModuleStatus::Silent) => "No answer",
        Some(ModuleStatus::Unavailable { .. }) => "Cannot be opened",
        Some(ModuleStatus::Installing { .. }) => "Installing firmware",
    }
}
