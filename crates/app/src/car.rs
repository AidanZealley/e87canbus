//! The car as a diagram: every control unit and module, and the buses that join them.
//!
//! Only what is true is drawn. The units come from `car/units.toml`, and anything that has not been
//! heard says so and is dim.

mod detail;
mod diagram;
mod layout;

use cancraft_core::can::{Access, Bus};
use cancraft_core::hub::{BusStatus, Link};
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Definition, Node};
use cancraft_engine::{Command, Module, ModuleStatus, State};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::{
    Anchor, App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};

use crate::known::{Heard, Key, heard, is_known_type, module_name, says, sends};
use crate::live::{self, Live};
use crate::look::{self, Look as _, button};
use crate::problems::grouped;
use layout::Wired;

/// The user asked to see something elsewhere.
pub enum Show {
    /// In Traffic.
    Bus(Bus),
    /// In Traffic.
    Id(Key),
    /// On its own page.
    Module(Node),
}

/// Anything on the diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Hub,
    Bus(Bus),
    /// By its key in `car/units.toml`.
    Unit(String),
    Module(Node),
}

pub struct CarPage {
    live: Entity<Live>,
    /// Shown beside the diagram.
    selected: Part,
    /// Its lines stand out for as long as the pointer is over it.
    pointed_at: Option<Part>,
    _live_changed: Subscription,
}

impl EventEmitter<Show> for CarPage {}

impl CarPage {
    pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
        // The trace is not watched. The hub reports once a second, which is as often as a number
        // can change and still be read.
        let _live_changed = cx.observe(&live, |_, _, cx| cx.notify());
        Self {
            live,
            selected: Part::Hub,
            pointed_at: None,
            _live_changed,
        }
    }

    pub fn select(&mut self, part: Part, cx: &mut Context<Self>) {
        self.selected = part;
        cx.notify();
    }

    fn point_at(&mut self, part: &Part, over: bool, cx: &mut Context<Self>) {
        if over {
            self.pointed_at = Some(part.clone());
        } else if self.pointed_at.as_ref() == Some(part) {
            self.pointed_at = None;
        }
        cx.notify();
    }

    /// Changes what may be sent on the bus.
    fn access_button(&self, status: &BusStatus) -> impl IntoElement + use<> {
        let (bus, current) = (status.bus, status.access);
        let live = self.live.clone();
        button(SharedString::from(format!("access-{bus}")))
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

/// Everything that is joined to a bus, in the order it is listed.
fn parts(state: &State) -> Vec<Wired> {
    let fitted = live::buses(state).iter();
    let fitted = fitted.filter(|status| status.link != Link::Missing);
    let hub = Wired {
        part: Part::Hub,
        buses: fitted.map(|status| status.bus).collect(),
    };
    let units = state.units.units.iter().map(|unit| Wired {
        part: Part::Unit(unit.key.clone()),
        buses: unit.buses.clone(),
    });
    let modules = modules(state).into_iter().map(|node| Wired {
        part: Part::Module(node),
        buses: vec![Bus::Kcan],
    });
    units.chain([hub]).chain(modules).collect()
}

/// Every module heard on K-CAN, and every one that could be there.
pub fn modules(state: &State) -> Vec<Node> {
    let heard = state.modules.keys().filter_map(|address| match address {
        ModuleAddress::Can(node) => Some(*node),
        ModuleAddress::Usb(_) => None,
    });
    let all = state.definitions.iter().map(|it| module_node(state, it));
    let mut nodes: Vec<Node> = heard.chain(all).collect();
    nodes.sort_by_key(|node| node.number());
    nodes.dedup();
    nodes
}

/// Where a module of this type is, or belongs.
pub fn module_node(state: &State, definition: &Definition) -> Node {
    let mut heard = state.modules.iter();
    heard
        .find_map(|(address, module)| match address {
            ModuleAddress::Can(node) if is_known_type(module, definition) => Some(*node),
            _ => None,
        })
        .unwrap_or(definition.node)
}

/// What a card says about itself.
struct Card {
    name: String,
    note: String,
    /// Whether anything has come from it lately.
    heard: bool,
}

fn card(part: &Part, live: &Live, cx: &App) -> Card {
    let state = live.state();
    match part {
        Part::Hub => match &state.connection {
            cancraft_engine::Connection::Connected { hub, .. } => Card {
                name: "Hub".into(),
                note: live::role(hub.role).into(),
                heard: true,
            },
            _ => Card {
                name: "Hub".into(),
                note: "Not connected".into(),
                heard: false,
            },
        },
        Part::Bus(bus) => Card {
            name: bus.label().into(),
            note: format!("{}/s", grouped(live.rate(*bus).round() as u64)),
            heard: live.rate(*bus) > 0.,
        },
        Part::Module(node) => {
            let address = ModuleAddress::Can(*node);
            let module = state.modules.get(&address);
            Card {
                name: module_name(state, &address),
                note: module_status(module).into(),
                heard: matches!(
                    module.map(|it| &it.status),
                    Some(ModuleStatus::Online { .. })
                ),
            }
        }
        Part::Unit(key) => {
            let Some(unit) = state.units.units.iter().find(|unit| unit.key == *key) else {
                return Card {
                    name: key.clone(),
                    note: String::new(),
                    heard: false,
                };
            };
            let trace = live.trace().read(cx);
            let heard = heard(state, trace, unit);
            let note = match heard {
                Heard::Never => "Not heard".into(),
                Heard::Before { .. } => "Went quiet".into(),
                Heard::Lately => {
                    let rows = &trace.latest().rows;
                    let mut keys = sends(state, trace.latest(), unit).into_iter();
                    let value = keys.find_map(|key| {
                        let message = state.messages.get(key.0, key.1)?;
                        says(message, &rows.get(&key)?.latest.frame.data)
                    });
                    value.unwrap_or_else(|| "Awake".into())
                }
            };
            Card {
                name: unit.name.clone(),
                note,
                heard: matches!(heard, Heard::Lately),
            }
        }
    }
}

/// How a bus is doing, when that is not simply well.
fn bus_trouble(status: Option<&BusStatus>, rate: f32) -> Option<&'static str> {
    Some(match status?.link {
        Link::Up if rate > 0. => return None,
        Link::Up => "Silent",
        Link::Missing => "Not fitted",
        Link::ErrorPassive => "Too many errors",
        Link::BusOff => "Shut off",
    })
}

pub fn access_label(access: Access) -> &'static str {
    match access {
        Access::Listen => "Listen only",
        Access::Modules => "Send to our modules",
        Access::Car => "Command the car",
    }
}

pub fn module_status(module: Option<&Module>) -> &'static str {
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

impl Render for CarPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("car")
            .test_support()
            .size_full()
            .items_stretch()
            .child(
                div()
                    .id("diagram")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_scroll()
                    .child(self.render_diagram(cx)),
            )
            .child(
                div()
                    .id("car-detail")
                    .flex_none()
                    .w(look::INSPECTOR)
                    .h_full()
                    .overflow_y_scroll()
                    .border_l_1()
                    .border_color(cx.palette().line)
                    .child(self.render_detail(cx)),
            )
    }
}
