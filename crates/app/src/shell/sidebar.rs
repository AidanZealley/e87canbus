//! What is plugged in, where to go, and how busy each bus is.

use std::path::Path;

use cancraft_core::can::Bus;
use cancraft_core::hub::ON_THE_CABLE;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_engine::{Command, Connection, Module};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::title_bar::icon;
use super::{ChangeHub, Place, Shell, ShowSearch, dot, named};
use crate::car::modules;
use crate::fake_car::{Offer, offer};
use crate::live;
use crate::look::{self, Look as _};
use crate::module::is_unsaved;
use crate::problems::{frames, grouped};

impl Shell {
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let fake = offer(self.shared.live.read(cx).state()) != Offer::Never;
        v_flex()
            .flex_none()
            .w(look::SIDEBAR)
            .px_2()
            .gap_0p5()
            .child(
                h_flex()
                    .mb_2()
                    .gap_0p5()
                    .child(div().flex_1().min_w_0().child(self.render_hub(cx)))
                    .child(
                        Button::new("search-everything")
                            .ghost()
                            .small()
                            .text_color(cx.palette().quiet)
                            .icon(Icon::new(IconName::Search))
                            .accessibility_label("Search")
                            .tooltip_with_action("Search", &ShowSearch, None)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ShowSearch), cx);
                            }),
                    ),
            )
            .child(self.render_link("Car", Place::Car, cx))
            .child(self.render_link("Traffic", Place::Traffic, cx))
            .child(self.render_link("Investigations", Place::Investigations, cx))
            .children(fake.then(|| self.render_link("Fake car", Place::FakeCar, cx)))
            .child(self.render_link("Profiles", Place::Profiles, cx))
            .child(self.render_docs(cx))
            .child(self.render_docs_list(cx))
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .pt_4()
                    .pb_1()
                    .text_xs()
                    .font_medium()
                    .text_color(cx.palette().quiet)
                    .child("Modules"),
            )
            .children(self.render_modules(cx))
            .child(self.render_usb(cx))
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
        let ways = Self::ways_to_open(place.clone(), cx);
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
            .context_menu(ways)
    }

    /// Every module that could be on K-CAN, and every board plugged into this computer.
    pub(super) fn modules_listed(&self, cx: &App) -> Vec<ModuleAddress> {
        let state = self.shared.live.read(cx).state();
        let on_usb = state.modules.keys();
        let on_usb = on_usb.filter(|address| matches!(address, ModuleAddress::Usb(_)));
        modules(state)
            .into_iter()
            .map(ModuleAddress::Can)
            .chain(on_usb.cloned())
            .collect()
    }

    fn render_modules(&self, cx: &mut Context<Self>) -> Vec<impl IntoElement + use<>> {
        let palette = cx.palette();
        let state = self.shared.live.read(cx).state().clone();
        let listed = self.modules_listed(cx).into_iter();
        listed
            .map(|address| {
                let place = Place::Module(address.clone());
                let here = *self.tabs.place() == place;
                let online = state.modules.get(&address).is_some_and(Module::is_online);
                let unsaved = is_unsaved(&state, &address);
                let name = self.title(&place, cx);
                let on_usb = matches!(address, ModuleAddress::Usb(_));
                let about = match (online, unsaved) {
                    (_, true) => "has unsaved changes",
                    (true, false) => "online",
                    (false, false) => "not online",
                };
                let colour = match (here, online) {
                    (true, _) => palette.ink,
                    (false, true) => palette.text,
                    (false, false) => palette.faint,
                };
                let id = SharedString::from(format!("module-{address}"));
                let ways = Self::ways_to_open(place.clone(), cx);
                Button::new(id)
                    .ghost()
                    .w_full()
                    .h(look::TAB)
                    .px_2()
                    .font_medium()
                    .text_color(colour)
                    .when(here, |this| this.bg(palette.selected))
                    .accessibility_label(format!("{name}, {about}"))
                    .child(
                        named(Icon::new(icon(&place)).small(), name)
                            .child(div().flex_1())
                            .children(
                                on_usb.then(|| {
                                    div().flex_none().text_color(palette.quiet).child("USB")
                                }),
                            )
                            .children(unsaved.then(|| {
                                dot(palette.text)
                                    .id(SharedString::from(format!("unsaved-{address}")))
                                    .test_support()
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go(place.clone(), window, cx);
                    }))
                    .context_menu(ways)
            })
            .collect()
    }

    /// Whether boards plugged in by USB are listed too. Never turned on by itself, as that opens
    /// every board's port.
    fn render_usb(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let on = self.shared.live.read(cx).state().usb;
        let (name, about) = match on {
            false => (
                "Look for USB boards",
                "Opens the port of any module plugged into this computer, which can restart it",
            ),
            true => (
                "Looking for USB boards…",
                "Click to stop, so another program can use their ports",
            ),
        };
        Button::new("use-usb")
            .ghost()
            .w_full()
            .h(look::TAB)
            .px_2()
            .text_color(palette.quiet)
            .accessibility_label(name)
            .tooltip(about)
            .child(named(Icon::new(IconName::Usb).small(), name.into()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.shared.live.update(cx, |live, cx| {
                    live.attempt(Command::UseUsb { on: !on }, window, cx);
                });
            }))
    }

    /// Opens and closes the list of docs. It shows none itself, so looking for a page loses nothing.
    fn render_docs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let listed = self.docs_listed;
        // The list marks the page itself.
        let here = matches!(self.tabs.place(), Place::Docs(_)) && !listed;
        Button::new("Docs")
            .ghost()
            .w_full()
            .h(look::TAB)
            .px_2()
            .font_medium()
            .text_color(if here { palette.ink } else { palette.text })
            .when(here, |this| this.bg(palette.selected))
            .accessibility_label(if listed {
                "Hide the docs"
            } else {
                "List the docs"
            })
            .child(
                named(Icon::new(IconName::BookOpen).small(), "Docs".into())
                    .child(div().flex_1())
                    .child(
                        Icon::new(if listed {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small()
                        .text_color(palette.quiet),
                    ),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.docs_listed = !this.docs_listed;
                if this.docs_listed {
                    this.docs.update(cx, |docs, cx| docs.reload(window, cx));
                }
                cx.notify();
            }))
    }

    /// Every page, each folder's after its name. Scrolls rather than push anything else away.
    fn render_docs_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let pages = match self.docs_listed {
            true => self.docs.read(cx).library().pages.clone(),
            false => Vec::new(),
        };
        let mut rows = Vec::new();
        let mut folder = None;
        for page in pages {
            let inside = page.path.parent().filter(|it| !it.as_os_str().is_empty());
            if inside != folder.as_deref() {
                folder = inside.map(Path::to_path_buf);
                let name = folder
                    .iter()
                    .map(|it| capitalised(&it.display().to_string()));
                rows.extend(name.map(|name| {
                    h_flex()
                        .flex_none()
                        .h(look::BUTTON)
                        .px_3()
                        .text_color(palette.quiet)
                        .child(name)
                        .into_any_element()
                }));
            }
            let indent = if folder.is_some() { px(30.) } else { px(12.) };
            let place = Place::Docs(Some(page.path.clone()));
            let here = *self.tabs.place() == place;
            let id = SharedString::from(format!("doc-{}", page.path.display()));
            rows.push(
                Button::new(id)
                    .ghost()
                    .w_full()
                    .h(look::BUTTON)
                    .pl(indent)
                    .pr_2()
                    .text_color(if here { palette.ink } else { palette.text })
                    .when(here, |this| this.bg(palette.selected))
                    .accessibility_label(page.title.clone())
                    .child(div().w_full().min_w_0().truncate().child(page.title))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go(place.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        div()
            .id("docs-list")
            .flex_initial()
            .min_h_0()
            .overflow_y_scroll()
            .when(!rows.is_empty(), |this| {
                this.child(
                    v_flex()
                        // Below the middle of the icon above it.
                        .ml(px(15.))
                        .pl_1()
                        .border_l_1()
                        .border_color(palette.line)
                        .children(rows),
                )
            })
    }

    /// The name of what is plugged in, which is the car's when the hub is in one. Opens the choice
    /// of another.
    fn render_hub(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let (name, about, colour) = match &self.shared.live.read(cx).state().connection {
            Connection::Disconnected => (
                "Not connected".into(),
                "No hub chosen".into(),
                palette.faint,
            ),
            Connection::Connecting {
                address,
                problem: None,
            } if address == ON_THE_CABLE => (
                "No hub plugged in".into(),
                "Finds one by itself".into(),
                palette.faint,
            ),
            Connection::Connecting {
                address,
                problem: Some(_),
            } => ("Hub not answering".into(), address.clone(), palette.warning),
            Connection::Connecting { address, .. } => {
                ("Connecting…".into(), address.clone(), palette.warning)
            }
            Connection::Connected { address, hub, .. } => (
                hub.name.clone(),
                format!("{}, {address}", live::role(hub.role)),
                palette.good,
            ),
        };
        Button::new("change-hub")
            .ghost()
            .w_full()
            .h(px(32.))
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
        let live = self.shared.live.read(cx);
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

fn capitalised(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}
