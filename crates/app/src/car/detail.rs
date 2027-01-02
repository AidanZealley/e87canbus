//! One part of the car closely: what it is, how it is doing, and what it says.

use cancraft_core::can::Bus;
use cancraft_core::catalogue::Unit;
use cancraft_core::module::Node;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_engine::{Connection, Module, ModuleStatus};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div,
};

use super::{CarPage, Part, Show, bus_trouble, module_status};
use crate::inspector::{block, fact, mono, section, spaced, title};
use crate::known::{Heard, heard, known, module_name, says, sends};
use crate::live;
use crate::look::{Look as _, button};
use crate::problems::{frames, grouped};
use crate::shell::dot;
use crate::traffic::rate;

impl CarPage {
    pub(super) fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.live.read(cx).state().clone();
        match &self.selected {
            Part::Hub => self.render_hub(cx).into_any_element(),
            Part::Bus(bus) => self.render_bus(*bus, cx).into_any_element(),
            Part::Module(node) => self.render_module(*node, cx).into_any_element(),
            Part::Unit(key) => match state.units.units.iter().find(|unit| unit.key == *key) {
                Some(unit) => self.render_unit(unit, cx).into_any_element(),
                // The file changed under it.
                None => self.render_hub(cx).into_any_element(),
            },
        }
    }

    fn render_hub(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let state = self.live.read(cx).state();
        let facts = match &state.connection {
            Connection::Connected { address, hub, .. } => vec![
                ("Name", hub.name.clone()),
                ("Where", live::role(hub.role).to_owned()),
                ("Address", address.clone()),
                ("Version", hub.version.clone()),
            ],
            Connection::Connecting { .. } | Connection::Disconnected => Vec::new(),
        };
        let facts = facts.into_iter().map(|(name, value)| {
            fact(name, palette).child(div().min_w_0().truncate().child(value))
        });
        let access = live::buses(state).iter().map(|status| {
            h_flex()
                .gap_2()
                .child(dot(palette.bus(status.bus)))
                .child(div().flex_1().child(status.bus.label()))
                .child(self.access_button(status))
        });
        let boards: Vec<_> = state
            .modules
            .iter()
            .filter(|(address, _)| matches!(address, ModuleAddress::Usb(_)))
            .map(|(address, module)| {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(module_name(state, address)),
                    )
                    .child(
                        div()
                            .text_color(palette.quiet)
                            .child(module_status(Some(module))),
                    )
            })
            .collect();
        v_flex()
            .child(
                block(palette)
                    .gap_3()
                    .child(title("Hub"))
                    .child(v_flex().gap_1p5().children(facts)),
            )
            .child(section("What may be sent", palette).children(access))
            .children(
                (!boards.is_empty())
                    .then(|| section("Plugged into this computer", palette).children(boards)),
            )
    }

    fn render_bus(&self, bus: Bus, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let live = self.live.read(cx);
        let status = live::status(live.state(), bus);
        let speed = live.rate(bus);
        let health = bus_trouble(status, speed).unwrap_or("Healthy");
        let facts = [
            ("Health", health.to_owned()),
            ("Traffic", format!("{}/s", grouped(speed.round() as u64))),
            ("Lost", frames(status.map_or(0, |status| status.dropped))),
            ("Sent", frames(status.map_or(0, |status| status.sent))),
        ];
        v_flex()
            .child(
                block(palette)
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(dot(palette.bus(bus)))
                            .child(title(bus.label())),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .children(facts.map(|(name, value)| fact(name, palette).child(value))),
                    )
                    .child(
                        h_flex().child(
                            button("show-bus")
                                .label("Show in Traffic")
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Show::Bus(bus)))),
                        ),
                    ),
            )
            .child(
                section("What may be sent", palette)
                    .child(h_flex().children(status.map(|status| self.access_button(status)))),
            )
    }

    fn render_module(&self, node: Node, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let state = self.live.read(cx).state();
        let address = ModuleAddress::Can(node);
        let module = state.modules.get(&address);
        let announced = module.and_then(Module::announcement);
        let definition = announced
            .and_then(|it| state.definition(it))
            .or_else(|| state.definitions.iter().find(|it| it.node == node));
        let problem = module.and_then(|module| match &module.status {
            ModuleStatus::Unavailable { problem } => Some(live::sentence(problem)),
            _ => None,
        });
        let facts = [
            ("Status", Some(module_status(module).to_owned())),
            ("Number", Some(node.number().to_string())),
            ("Version", announced.map(|it| it.version.to_string())),
        ];
        let facts = facts
            .into_iter()
            .filter_map(|(name, value)| Some(fact(name, palette).child(value?)));
        v_flex()
            .child(
                block(palette)
                    .gap_3()
                    .child(title(module_name(state, &address)))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                fact("Bus", palette)
                                    .child(dot(palette.bus(Bus::Kcan)))
                                    .child(Bus::Kcan.label()),
                            )
                            .children(facts),
                    )
                    .child(
                        h_flex().child(
                            button("show-module").label("Settings").on_click(
                                cx.listener(move |_, _, _, cx| cx.emit(Show::Module(node))),
                            ),
                        ),
                    ),
            )
            .children(definition.map(|it| {
                block(palette)
                    .text_color(palette.text)
                    .child(it.description.clone())
            }))
            .children(problem.map(|it| block(palette).text_color(palette.warning).child(it)))
    }

    fn render_unit(&self, unit: &Unit, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let live = self.live.read(cx);
        let state = live.state().clone();
        let trace = live.trace().read(cx);
        let keys = sends(&state, trace.latest(), unit);
        let last = match heard(&state, trace, unit) {
            Heard::Never => "Never".to_owned(),
            Heard::Before { seconds } => format!("{seconds} s ago"),
            Heard::Lately => "Just now".to_owned(),
        };
        let messages: Vec<_> = keys
            .iter()
            .filter_map(|key| {
                let row = trace.latest().rows.get(key)?;
                let name = known(&state, *key)?.name(&state);
                let data = row.latest.frame.data;
                let message = state.messages.get(key.0, key.1);
                let value = message.and_then(|message| says(message, &data));
                let (key, label) = (*key, format!("{name}, {}", key.1));
                Some(
                    Button::new(SharedString::from(format!("sent-{}-{}", key.0, key.1)))
                        .ghost()
                        .w_full()
                        .h_auto()
                        .px_2()
                        .py_1p5()
                        .accessibility_label(label)
                        .tooltip("Show in Traffic")
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_left()
                                                .truncate()
                                                .child(name),
                                        )
                                        .children(value),
                                )
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .text_color(palette.quiet)
                                        .child(mono(cx).child(spaced(&data)))
                                        .child(rate(row.every_ms)),
                                ),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Show::Id(key)))),
                )
            })
            .collect();
        let count = match messages.len() {
            0 => "Nothing we know of".to_owned(),
            1 => "1 known message".to_owned(),
            count => format!("{count} known messages"),
        };
        let buses = unit.buses.iter().map(|bus| {
            h_flex()
                .gap_1p5()
                .child(dot(palette.bus(*bus)))
                .child(bus.label())
        });
        v_flex()
            .child(
                block(palette)
                    .gap_3()
                    .child(title(unit.name.clone()))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                fact("Bus", palette).child(
                                    h_flex().min_w_0().flex_wrap().gap_x_3().children(buses),
                                ),
                            )
                            .child(
                                fact("Address", palette)
                                    .child(mono(cx).child(format!("0x{:02X}", unit.address))),
                            )
                            .child(fact("Sends", palette).child(count))
                            .child(fact("Last heard", palette).child(last)),
                    ),
            )
            .children((!messages.is_empty()).then(|| {
                section("Messages", palette).child(
                    // The names line up with everything above them.
                    v_flex().mx_neg_2().children(messages),
                )
            }))
    }
}
