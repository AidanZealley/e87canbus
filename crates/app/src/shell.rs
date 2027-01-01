//! The window around every page: what is plugged in, where to go, and anything wrong.

use std::path::PathBuf;

use e87_core::can::{Access, Bus};
use e87_core::hub::HubRole;
use e87_engine::{Command, Connection};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyUpEvent, ParentElement as _, Render, Styled as _,
    Subscription, Window, actions, div,
};

use crate::car::{CarPage, OpenBus};
use crate::docs::Docs;
use crate::hub_dialog;
use crate::live::{self, Live};
use crate::marking::{HeldBy, Marking};
use crate::preferences::{Appearance, Preferences};
use crate::problems::{Problem, frames, grouped, problems};
use crate::sessions::{OpenId, Sessions};
use crate::shortcut;
use crate::sniffer::Sniffer;

actions!(
    e87,
    [
        ShowCar,
        ShowSniffer,
        ShowSessions,
        ShowDocs,
        Mark,
        StopSending,
        ChangeHub
    ]
);

pub fn bind_keys(cx: &mut App) {
    let keys = [
        shortcut("secondary-1", ShowCar, None, cx),
        shortcut("secondary-2", ShowSniffer, None, cx),
        shortcut("secondary-3", ShowSessions, None, cx),
        shortcut("secondary-4", ShowDocs, None, cx),
        // Not while typing, where m is a letter.
        shortcut(MARK_KEY, Mark, Some("!Input"), cx),
        shortcut("secondary-.", StopSending, None, cx),
        shortcut("secondary-k", ChangeHub, None, cx),
    ];
    cx.bind_keys(keys);
}

/// Held for as long as something lasts, on any page.
const MARK_KEY: &str = "m";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Car,
    Sniffer,
    Sessions,
    Docs,
}

pub struct Shell {
    live: Entity<Live>,
    preferences: Preferences,
    page: Page,
    car: Entity<CarPage>,
    sniffer: Entity<Sniffer>,
    sessions: Entity<Sessions>,
    docs: Entity<Docs>,
    marking: Entity<Marking>,
    /// Keeps the keyboard when no control has it, so shortcuts always work.
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(
        live: Entity<Live>,
        project: PathBuf,
        preferences: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let car = cx.new(|cx| CarPage::new(live.clone(), cx));
        let sniffer = cx.new(|cx| Sniffer::new(live.clone(), window, cx));
        let marking = cx.new(|cx| Marking::new(live.clone(), cx));
        let sessions =
            cx.new(|cx| Sessions::new(live.clone(), marking.clone(), project.clone(), window, cx));
        let docs = cx.new(|cx| Docs::new(project, window, cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let _subscriptions = vec![
            cx.observe_in(&live, window, |this, _, window, cx| {
                // The page can take over once the hub is back.
                if this.focus.is_focused(window) {
                    this.take_focus(window, cx);
                }
                cx.notify();
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.preferences.appearance.apply(window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                // Another window hears the key come up.
                if !window.is_window_active() {
                    this.marking
                        .update(cx, |marking, cx| marking.release(HeldBy::Key, cx));
                }
            }),
            cx.subscribe_in(&sessions, window, |this, _, OpenId(key), window, cx| {
                this.sniffer
                    .update(cx, |sniffer, cx| sniffer.show_id(*key, cx));
                this.show(Page::Sniffer, window, cx);
            }),
            cx.on_focus_lost(window, |this, window, cx| this.take_focus(window, cx)),
            cx.subscribe_in(&car, window, |this, _, OpenBus(bus), window, cx| {
                this.sniffer
                    .update(cx, |sniffer, cx| sniffer.show_bus(*bus, cx));
                this.show(Page::Sniffer, window, cx);
            }),
        ];
        Self {
            live,
            preferences,
            page: Page::Car,
            car,
            sniffer,
            sessions,
            docs,
            marking,
            focus,
            _subscriptions,
        }
    }

    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        if page == Page::Docs {
            self.docs.update(cx, |docs, cx| docs.read(window, cx));
        }
        self.take_focus(window, cx);
        cx.notify();
    }

    /// Gives the keyboard to the page, or to the window when there is no page to have it.
    fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let connected = matches!(
            self.live.read(cx).state().connection,
            Connection::Connected { .. }
        );
        match self.page {
            Page::Sniffer if connected => window.focus(&self.sniffer.focus_handle(cx), cx),
            Page::Docs => window.focus(&self.docs.focus_handle(cx), cx),
            Page::Car | Page::Sniffer | Page::Sessions => window.focus(&self.focus, cx),
        }
    }

    fn stop_sending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.live
            .update(cx, |live, cx| live.stop_sending(window, cx));
    }

    fn change_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = match &self.live.read(cx).state().connection {
            Connection::Connecting { address, .. } | Connection::Connected { address, .. } => {
                address.clone()
            }
            Connection::Disconnected => self.preferences.hub.clone(),
        };
        let shell = cx.entity().downgrade();
        let connect = move |address, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |this, cx| {
                this.preferences.hub = address;
                this.remember(window, cx);
                this.connect(window, cx);
            });
        };
        hub_dialog::open(&current, connect, window, cx);
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.preferences.hub.clone();
        self.live.update(cx, |live, cx| {
            live.attempt(Command::Connect { address }, window, cx);
        });
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.live.update(cx, |live, cx| {
            live.attempt(Command::Disconnect, window, cx);
        });
    }

    fn remember(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.preferences.save() {
            let text = format!("This will be forgotten: {error}.");
            window.push_notification(Notification::warning(text), cx);
        }
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chosen = self.preferences.appearance;
        let shell = cx.entity().downgrade();
        let icon = if cx.theme().is_dark() {
            IconName::Moon
        } else {
            IconName::Sun
        };
        TitleBar::new()
            .child(div().text_sm().font_medium().child("E87"))
            .child(
                h_flex().pr_2().child(
                    Button::new("appearance")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(icon))
                        .accessibility_label("Appearance")
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            Appearance::ALL.into_iter().fold(menu, |menu, appearance| {
                                let shell = shell.clone();
                                menu.item(
                                    PopupMenuItem::new(appearance.label())
                                        .checked(appearance == chosen)
                                        .on_click(move |_, window, cx| {
                                            let _ = shell.update(cx, |this, cx| {
                                                this.preferences.appearance = appearance;
                                                appearance.apply(window, cx);
                                                this.remember(window, cx);
                                                cx.notify();
                                            });
                                        }),
                                )
                            })
                        }),
                ),
            )
    }

    /// Shown on every page for as long as anything may be sent.
    fn render_sending_warning(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let state = self.live.read(cx).state().clone();
        let on: Vec<String> = live::sending(&state)
            .map(|status| {
                let may_send = match status.access {
                    Access::Car => "may command the car",
                    Access::Modules | Access::Listen => "may send to our modules",
                };
                format!("{} {may_send}", status.bus.label())
            })
            .collect();
        if on.is_empty() {
            return None;
        }
        let theme = cx.theme();
        Some(
            h_flex()
                .id("sending-warning")
                .test_support()
                .flex_none()
                .px_4()
                .py_2()
                .gap_3()
                .bg(theme.danger)
                .text_color(theme.background)
                .text_sm()
                .child(Icon::new(IconName::RadioTower).small())
                .child(div().font_semibold().child("Sending is on"))
                .child(div().flex_1().min_w_0().truncate().child(on.join(" · ")))
                .child(
                    Button::new("stop-sending")
                        .small()
                        .label("Stop sending")
                        .tooltip_with_action("Back to listening on every bus", &StopSending, None)
                        .on_click(cx.listener(|this, _, window, cx| this.stop_sending(window, cx))),
                ),
        )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |page: Page, label: &'static str, icon: IconName, cx: &mut Context<Self>| {
            SidebarMenuItem::new(label)
                .id(label)
                .icon(Icon::new(icon))
                .active(self.page == page)
                .on_click(cx.listener(move |this, _, window, cx| this.show(page, window, cx)))
        };
        Sidebar::new("navigation")
            .w_56()
            .header(self.render_hub(cx))
            .child(
                SidebarGroup::new("Explore").child(
                    SidebarMenu::new()
                        .child(item(Page::Car, "Car", IconName::CarFront, cx))
                        .child(item(Page::Sniffer, "Sniffer", IconName::AudioWaveform, cx))
                        .child(item(Page::Sessions, "Sessions", IconName::NotebookPen, cx))
                        .child(item(Page::Docs, "Docs", IconName::BookOpen, cx)),
                ),
            )
    }

    /// What is plugged in. Opens the choices for changing it.
    fn render_hub(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let state = self.live.read(cx).state();
        let (title, detail, color) = match &state.connection {
            Connection::Disconnected => (
                "Not connected".to_owned(),
                "No hub chosen".to_owned(),
                theme.muted_foreground,
            ),
            Connection::Connecting { address, .. } => {
                ("Connecting…".to_owned(), address.clone(), theme.warning)
            }
            Connection::Connected { address, hub, .. } => (
                hub.name.clone(),
                format!("{} · {address}", role_label(hub.role)),
                theme.success,
            ),
        };
        SidebarHeader::new().p_0().child(
            h_flex()
                .id("hub")
                .test_support()
                .w_full()
                .px_2()
                .py_1()
                .gap_3()
                .child(div().flex_none().size_2().rounded_full().bg(color))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_sm().font_medium().child(title))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(detail),
                        ),
                )
                .child(
                    Button::new("change-hub")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::Settings2))
                        .accessibility_label("Change hub")
                        .tooltip_with_action("Change hub…", &ChangeHub, None)
                        .on_click(cx.listener(|this, _, window, cx| this.change_hub(window, cx))),
                ),
        )
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        match (self.page, &self.live.read(cx).state().connection) {
            (Page::Docs, _) => self.docs.clone().into_any_element(),
            (Page::Sessions, _) => self.sessions.clone().into_any_element(),
            (Page::Car, Connection::Connected { .. }) => self.car.clone().into_any_element(),
            (Page::Sniffer, Connection::Connected { .. }) => {
                self.sniffer.clone().into_any_element()
            }
            (_, Connection::Connecting { address, problem }) => {
                let (title, text) = match problem {
                    None => (format!("Connecting to {address}"), String::new()),
                    Some(problem) => (
                        format!("No hub at {address}"),
                        format!(
                            "{} Check the USB-C cable, and give the hub half a minute to start. \
                             Still trying.",
                            live::sentence(problem)
                        ),
                    ),
                };
                no_hub(title, text)
                    .content(
                        EmptyContent::new()
                            .flex_row()
                            .justify_center()
                            .gap_2()
                            .child(
                                Button::new("another-hub")
                                    .label("Change address…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.change_hub(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("stop-trying")
                                    .ghost()
                                    .label("Stop trying")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.disconnect(window, cx)
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            (_, Connection::Disconnected) => no_hub(
                "No hub connected".into(),
                "Plug the hub into this computer with one USB-C cable.".into(),
            )
            .content(
                EmptyContent::new()
                    .flex_row()
                    .justify_center()
                    .gap_2()
                    .child(
                        Button::new("connect-again")
                            .primary()
                            .label(format!("Connect to {}", self.preferences.hub))
                            .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
                    )
                    .child(
                        Button::new("another-hub")
                            .label("Change address…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.change_hub(window, cx);
                            })),
                    ),
            )
            .into_any_element(),
        }
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.render_waiting(cx).map(IntoElement::into_any_element);
        let live = self.live.read(cx);
        let theme = cx.theme();
        let found = problems(live.state());
        let flows = Bus::ALL.into_iter().filter_map(|bus| {
            let status = live::status(live.state(), bus)?;
            let rate = live.rate(bus);
            Some(
                h_flex()
                    .gap_1()
                    .child(bus.label())
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .child(format!("{}/s", grouped(rate.round() as u64))),
                    )
                    .when(status.dropped > 0, |this| {
                        this.child(
                            div()
                                .text_color(theme.danger)
                                .child(format!("{} lost", frames(status.dropped))),
                        )
                    }),
            )
        });
        StatusBar::new()
            .left(
                h_flex()
                    .gap_2()
                    .child(problem_button(found, cx))
                    .children(waiting),
            )
            .right(h_flex().gap_4().children(flows))
    }
}

impl Shell {
    /// Requests from the agent, seen from any page.
    fn render_waiting(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let session = self.live.read(cx).state().session.as_ref()?;
        let label = match session.unanswered().count() {
            0 => return None,
            1 => "1 request waiting for you".into(),
            count => format!("{count} requests waiting for you"),
        };
        Some(
            Button::new("waiting")
                .ghost()
                .xsmall()
                .label(label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show(Page::Sessions, window, cx);
                })),
        )
    }
}

fn no_hub(title: String, text: String) -> Empty {
    Empty::new().header(
        EmptyHeader::new()
            .media(
                EmptyMedia::new()
                    .with_variant(EmptyMediaVariant::Icon)
                    .child(Icon::new(IconName::Cable)),
            )
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text)),
    )
}

fn role_label(role: HubRole) -> &'static str {
    match role {
        HubRole::Car => "In the car",
        HubRole::Bench => "Bench",
        HubRole::Simulated => "Simulated",
    }
}

fn problem_button(found: Vec<Problem>, cx: &App) -> AnyElement {
    if found.is_empty() {
        return h_flex()
            .gap_1()
            .px_1()
            .child(Icon::new(IconName::CircleCheck).xsmall())
            .child("No problems")
            .into_any_element();
    }
    let label = match found.len() {
        1 => "1 problem".into(),
        count => format!("{count} problems"),
    };
    Popover::new("problem-list")
        .anchor(Anchor::BottomLeft)
        .trigger(
            Button::new("problems")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
                .label(label),
        )
        .child(
            v_flex()
                .w_96()
                .gap_3()
                .children(found.into_iter().map(problem_row)),
        )
        .into_any_element()
}

fn problem_row(problem: Problem) -> impl IntoElement {
    ProblemRow(problem)
}

#[derive(IntoElement)]
struct ProblemRow(Problem);

impl gpui_kit::RenderOnce for ProblemRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .items_start()
            .gap_2()
            .text_sm()
            .child(
                div().pt_0p5().child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .text_color(theme.warning),
                ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_medium().child(self.0.what))
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(self.0.advice),
                    ),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &ShowCar, window, cx| this.show(Page::Car, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowSniffer, window, cx| {
                this.show(Page::Sniffer, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowSessions, window, cx| {
                this.show(Page::Sessions, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Mark, window, cx| {
                this.marking
                    .update(cx, |marking, cx| marking.press(HeldBy::Key, window, cx));
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == MARK_KEY {
                    this.marking
                        .update(cx, |marking, cx| marking.release(HeldBy::Key, cx));
                }
            }))
            .on_action(
                cx.listener(|this, _: &ShowDocs, window, cx| this.show(Page::Docs, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &StopSending, window, cx| this.stop_sending(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ChangeHub, window, cx| this.change_hub(window, cx)))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(cx))
            .children(self.render_sending_warning(cx))
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.render_page(cx)),
                    ),
            )
            .child(self.render_status_bar(cx))
    }
}
