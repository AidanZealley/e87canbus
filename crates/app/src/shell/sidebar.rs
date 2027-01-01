//! What is plugged in, where to go, and how busy each bus is.

use e87_core::can::Bus;
use e87_core::hub::HubRole;
use e87_engine::Connection;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};

use super::title_bar::icon;
use super::{ChangeHub, Place, Shell, dot, named};
use crate::live;
use crate::look::{self, Look as _};
use crate::problems::{frames, grouped};
use crate::sessions::words;

impl Shell {
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        v_flex()
            .flex_none()
            .w(look::SIDEBAR)
            .px_2()
            .gap_0p5()
            .child(self.render_hub(cx))
            .child(self.render_link("Car", Place::Car, cx))
            .child(self.render_link("Traffic", Place::Traffic, cx))
            .child(self.render_link(words::MANY, Place::Sessions, cx))
            .child(self.render_link("Docs", self.docs(cx), cx))
            .child(div().flex_1())
            .children(
                Bus::ALL
                    .into_iter()
                    .filter_map(|bus| self.render_flow(bus, cx)),
            )
    }

    fn render_link(
        &self,
        name: &'static str,
        place: Place,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let here = *self.tabs.place() == place;
        Button::new(name)
            .ghost()
            .w_full()
            .h(look::TAB)
            .px_2()
            .font_medium()
            .text_color(if here { palette.ink } else { palette.text })
            .when(here, |this| this.bg(palette.selected))
            .accessibility_label(name)
            .child(named(Icon::new(icon(&place)).small(), name.into()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.go(place.clone(), window, cx);
            }))
    }

    /// The name of what is plugged in, which is the car's when the hub is in one. Opens the choice
    /// of another.
    fn render_hub(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let (name, about, colour) = match &self.live.read(cx).state().connection {
            Connection::Disconnected => (
                "Not connected".into(),
                "No hub chosen".into(),
                palette.faint,
            ),
            Connection::Connecting { address, .. } => {
                ("Connecting…".into(), address.clone(), palette.warning)
            }
            Connection::Connected { address, hub, .. } => (
                hub.name.clone(),
                format!("{}, {address}", role(hub.role)),
                palette.good,
            ),
        };
        Button::new("change-hub")
            .ghost()
            .w_full()
            .h(px(32.))
            .mb_2()
            .px_2()
            .accessibility_label(format!("{name}. {about}. Change hub"))
            .tooltip_with_action(format!("{about}. Change hub…"), &ChangeHub, None)
            .child(
                named(dot(colour), name.into())
                    .id("hub")
                    .test_support()
                    .font_semibold(),
            )
            .on_click(cx.listener(|this, _, window, cx| this.change_hub(window, cx)))
    }

    fn render_flow(&self, bus: Bus, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let palette = cx.palette();
        let live = self.live.read(cx);
        let status = live::status(live.state(), bus)?;
        let rate = grouped(live.rate(bus).round() as u64);
        Some(
            h_flex()
                .flex_none()
                .h_6()
                .px_2()
                .gap_2()
                .text_color(palette.text)
                .child(dot(palette.bus(bus)))
                .child(bus.label())
                .child(div().flex_1())
                .child(if status.dropped > 0 {
                    // Lost frames are never out of sight.
                    div()
                        .text_color(palette.warning)
                        .child(format!("{} lost", frames(status.dropped)))
                } else {
                    div().text_color(palette.quiet).child(format!("{rate}/s"))
                }),
        )
    }
}

fn role(role: HubRole) -> &'static str {
    match role {
        HubRole::Car => "In the car",
        HubRole::Bench => "Bench",
        HubRole::Simulated => "Simulated",
    }
}
