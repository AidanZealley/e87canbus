//! The window around every page: what is plugged in, where to go, and anything wrong.

mod footer;
mod sidebar;
mod tabs;
mod title_bar;
mod windows;

use std::collections::BTreeMap;

use cancraft_core::can::{Access, Bus};
use cancraft_core::hub::ON_THE_CABLE;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_engine::{Command, Connection};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Icon, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyUpEvent, ParentElement, Render, Rgba, SharedString,
    Styled, Subscription, Window, actions, div, px,
};

use crate::car::{self, CarPage, Part};
use crate::docs::{self, Docs, Opened};
use crate::fake_car::{self, Bar, FakeCarPage, Offer, Sort, offer};
use crate::hub_dialog;
use crate::investigations::{Investigations, OpenId, SaveValue, lists_saved, words};
use crate::known::module_name;
use crate::live;
use crate::look::{self, Look as _, button};
use crate::marking::HeldBy;
use crate::module::{ChooseAccess, ModulePage};
use crate::preferences::Preferences;
use crate::problems;
use crate::profiles::{OpenModule, ProfilesPage};
use crate::search::{Chosen, Search, Target};
use crate::shortcut;
use crate::traffic::Traffic;
pub use tabs::Place;
use tabs::Tabs;
pub use title_bar::{icon as place_icon, module_icon};
pub use windows::{Shared, options};

actions!(
    cancraft,
    [
        ShowCar,
        ShowTraffic,
        ShowInvestigations,
        ShowDocs,
        ShowFakeCar,
        ShowProfiles,
        Mark,
        Back,
        Forward,
        NextTab,
        PreviousTab,
        CloseTab,
        ToggleSidebar,
        ShowSearch,
        StopSending,
        ChangeHub,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let keys = [
        shortcut("secondary-1", ShowCar, None, cx),
        shortcut("secondary-2", ShowTraffic, None, cx),
        shortcut("secondary-3", ShowInvestigations, None, cx),
        shortcut("secondary-4", ShowDocs, None, cx),
        shortcut("secondary-5", ShowFakeCar, None, cx),
        shortcut("secondary-6", ShowProfiles, None, cx),
        // Not while typing, where m is a letter.
        shortcut(MARK_KEY, Mark, Some("!Input"), cx),
        shortcut("secondary-[", Back, None, cx),
        shortcut("secondary-]", Forward, None, cx),
        shortcut("ctrl-tab", NextTab, None, cx),
        shortcut("ctrl-shift-tab", PreviousTab, None, cx),
        shortcut("secondary-w", CloseTab, None, cx),
        shortcut("secondary-b", ToggleSidebar, None, cx),
        shortcut("secondary-k", ShowSearch, None, cx),
        // Traffic has its own, which narrows the table.
        shortcut("secondary-f", ShowSearch, Some(docs::CONTEXT), cx),
        shortcut("secondary-.", StopSending, None, cx),
    ];
    cx.bind_keys(keys);
}

/// Held for as long as something lasts, on any page.
const MARK_KEY: &str = "m";

pub struct Shell {
    shared: Shared,
    /// The one record of what is on screen. Pages ask to go somewhere by event.
    tabs: Tabs,
    sidebar: bool,
    /// Whether the sidebar lists the docs.
    docs_listed: bool,
    car: Entity<CarPage>,
    traffic: Entity<Traffic>,
    investigations: Entity<Investigations>,
    docs: Entity<Docs>,
    fake_car_page: Entity<FakeCarPage>,
    fake_car_bar: Entity<Bar>,
    profiles: Entity<ProfilesPage>,
    /// Those that have been opened, because someone may be part way through a change.
    modules: BTreeMap<ModuleAddress, Entity<ModulePage>>,
    search: Entity<Search>,
    /// Keeps the keyboard when no control has it, so shortcuts always work.
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(shared: Shared, opens: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Shared {
            live,
            marking,
            fake_car,
            project,
            ..
        } = shared.clone();
        // The rest are for one or two pages, which need the room.
        let sidebar = shared.open(cx).is_empty();
        shared.add(cx.entity().downgrade(), cx);
        let car = cx.new(|cx| CarPage::new(live.clone(), cx));
        let traffic = cx.new(|cx| Traffic::new(live.clone(), shared.history.clone(), window, cx));
        let investigations = cx.new(|cx| {
            let (marking, hunt) = (marking.clone(), shared.hunt.clone());
            Investigations::new(live.clone(), marking, hunt, project.clone(), window, cx)
        });
        let docs = cx.new(|cx| Docs::new(project.clone(), cx));
        let search = cx.new(|cx| Search::new(live.clone(), docs.clone(), window, cx));
        let fake_car_page =
            cx.new(|cx| FakeCarPage::new(live.clone(), fake_car.clone(), window, cx));
        let fake_car_bar = cx.new(|cx| Bar::new(live.clone(), fake_car.clone(), window, cx));
        let profiles = cx.new(|cx| ProfilesPage::new(live.clone(), cx));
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
            cx.observe_window_appearance(window, |this, window, cx| this.apply_look(window, cx)),
            cx.observe_in(&shared.preferences, window, |this, _, window, cx| {
                this.apply_look(window, cx);
                cx.notify();
            }),
            cx.observe(&marking, |_, _, cx| cx.notify()),
            cx.observe(&fake_car, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &investigations,
                window,
                |this, _, _: &ChooseAccess, window, cx| {
                    this.choose_access(window, cx);
                },
            ),
            cx.subscribe_in(
                &profiles,
                window,
                |this, _, _: &ChooseAccess, window, cx| {
                    this.choose_access(window, cx);
                },
            ),
            cx.subscribe_in(
                &profiles,
                window,
                |this, _, OpenModule(address), window, cx| {
                    this.go(Place::Module(address.clone()), window, cx);
                },
            ),
            cx.subscribe_in(
                &fake_car_page,
                window,
                |this, _, _: &ChooseAccess, window, cx| {
                    this.choose_access(window, cx);
                },
            ),
            cx.observe_window_activation(window, |this, window, cx| {
                // Another window hears the key come up.
                if !window.is_window_active() {
                    this.shared
                        .marking
                        .update(cx, |marking, cx| marking.release(HeldBy::Key, cx));
                }
            }),
            cx.subscribe_in(
                &investigations,
                window,
                |this, _, OpenId(key), window, cx| {
                    this.traffic
                        .update(cx, |traffic, cx| traffic.show_id(*key, cx));
                    this.go(Place::Traffic, window, cx);
                },
            ),
            cx.subscribe_in(
                &investigations,
                window,
                |this, _, SaveValue(key, signal), window, cx| {
                    this.go(Place::Traffic, window, cx);
                    this.traffic.update(cx, |traffic, cx| {
                        traffic.save_value(*key, signal, window, cx);
                    });
                },
            ),
            cx.on_focus_lost(window, |this, window, cx| this.take_focus(window, cx)),
            cx.subscribe_in(&car, window, |this, _, show, window, cx| {
                let place = match show {
                    car::Show::Bus(bus) => {
                        this.traffic
                            .update(cx, |traffic, cx| traffic.show_bus(*bus, cx));
                        Place::Traffic
                    }
                    car::Show::Id(key) => {
                        this.traffic
                            .update(cx, |traffic, cx| traffic.show_id(*key, cx));
                        Place::Traffic
                    }
                    car::Show::Module(node) => Place::Module(ModuleAddress::Can(*node)),
                };
                this.go(place, window, cx);
            }),
            cx.observe(&traffic, |_, _, cx| cx.notify()),
            cx.subscribe_in(&docs, window, |this, _, Opened(page), window, cx| {
                this.go(Place::Docs(Some(page.clone())), window, cx);
            }),
            cx.subscribe_in(&search, window, |this, _, chosen, window, cx| {
                this.open_found(chosen, window, cx);
            }),
        ];
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = this.update(cx, |this, cx| this.give_back(cx));
            true
        });
        let mut this = Self {
            shared,
            tabs: Tabs::new(opens),
            sidebar,
            docs_listed: false,
            car,
            traffic,
            investigations,
            docs,
            fake_car_page,
            fake_car_bar,
            profiles,
            modules: BTreeMap::new(),
            search,
            focus,
            _subscriptions,
        };
        this.show_tab(window, cx);
        this
    }

    fn apply_look(&self, window: &mut Window, cx: &mut Context<Self>) {
        let appearance = self.shared.preferences.read(cx).appearance;
        appearance.apply(window, cx);
    }

    fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.change_tabs(|tabs| tabs.go(place), window, cx);
    }

    fn open_found(&mut self, chosen: &Chosen, window: &mut Window, cx: &mut Context<Self>) {
        let place = match &chosen.target {
            Target::Doc { page, .. } => Place::Docs(Some(page.clone())),
            Target::Message(_) => Place::Traffic,
            Target::Part(_) => Place::Car,
            Target::Profile(_) => Place::Profiles,
            Target::Place(place) => place.clone(),
        };
        let open = if chosen.new_tab {
            Tabs::open_beside
        } else {
            Tabs::go
        };
        self.change_tabs(|tabs| open(tabs, place), window, cx);
        match &chosen.target {
            Target::Doc { words, .. } => self
                .docs
                .update(cx, |docs, cx| docs.point_out(words.clone(), cx)),
            Target::Message(key) => self
                .traffic
                .update(cx, |traffic, cx| traffic.show_id(*key, cx)),
            Target::Part(part) => self.car.update(cx, |car, cx| car.select(part.clone(), cx)),
            Target::Profile(name) => self
                .profiles
                .update(cx, |profiles, cx| profiles.show(name.clone(), cx)),
            Target::Place(_) => {}
        }
    }

    /// Every change to what is on screen goes through here.
    fn change_tabs(
        &mut self,
        change: impl FnOnce(&mut Tabs),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.tabs);
        self.show_tab(window, cx);
    }

    fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Place::Docs(page) = self.tabs.place().clone() {
            self.docs.update(cx, |docs, cx| docs.show(page, window, cx));
        }
        if let Place::Module(address) = self.tabs.place().clone() {
            self.open_module(address, window, cx);
        }
        window.set_window_title(&self.title(self.tabs.place(), cx));
        self.take_focus(window, cx);
        cx.notify();
    }

    fn open_module(&mut self, address: ModuleAddress, window: &mut Window, cx: &mut Context<Self>) {
        if self.modules.contains_key(&address) {
            return;
        }
        let (live, project) = (self.shared.live.clone(), self.shared.project.clone());
        let page = cx.new(|cx| ModulePage::new(live, address.clone(), project, window, cx));
        let choose = cx.subscribe_in(&page, window, |this, _, _: &ChooseAccess, window, cx| {
            this.choose_access(window, cx);
        });
        self._subscriptions.push(choose);
        self.modules.insert(address, page);
    }

    /// Goes to where a person chooses what may be sent.
    fn choose_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.car.update(cx, |car, cx| car.select(Part::Hub, cx));
        self.go(Place::Car, window, cx);
    }

    /// The docs at whichever page was open last.
    fn docs(&self, cx: &App) -> Place {
        Place::Docs(self.docs.read(cx).page())
    }

    /// Gives the keyboard to the page, or to the window when there is no page to have it.
    fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let connected = matches!(
            self.shared.live.read(cx).state().connection,
            Connection::Connected { .. }
        );
        match self.tabs.place() {
            Place::Traffic if connected => window.focus(&self.traffic.focus_handle(cx), cx),
            Place::Docs(_) => window.focus(&self.docs.focus_handle(cx), cx),
            Place::Profiles => window.focus(&self.profiles.focus_handle(cx), cx),
            Place::Module(address) => {
                let page = self.module_page(address, cx);
                let focus = page.map_or(self.focus.clone(), |page| page.focus_handle(cx));
                window.focus(&focus, cx);
            }
            Place::Car | Place::Traffic | Place::Investigations | Place::FakeCar => {
                window.focus(&self.focus, cx);
            }
        }
    }

    fn title(&self, place: &Place, cx: &App) -> SharedString {
        match place {
            Place::Car => "Car".into(),
            Place::Traffic => "Traffic".into(),
            Place::Investigations => match &self.shared.live.read(cx).state().investigation {
                Some(investigation) => investigation.info.title.clone().into(),
                None => "Investigations".into(),
            },
            Place::FakeCar => "Fake car".into(),
            Place::Profiles => "Profiles".into(),
            Place::Docs(page) => {
                let title = self.docs.read(cx).title(page.as_deref());
                title.unwrap_or("Docs").to_owned().into()
            }
            Place::Module(address) => {
                module_name(self.shared.live.read(cx).state(), address).into()
            }
        }
    }

    fn stop_sending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shared
            .live
            .update(cx, |live, cx| live.stop_sending(window, cx));
    }

    fn change_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = match &self.shared.live.read(cx).state().connection {
            Connection::Connecting { address, .. } | Connection::Connected { address, .. }
                if !self.shared.fake_car.read(cx).is_in_this_app() =>
            {
                address.clone()
            }
            _ => self.shared.preferences.read(cx).hub.clone(),
        };
        let shell = cx.entity().downgrade();
        let connect = move |address, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |this, cx| {
                this.remember(|it| it.hub = address, window, cx);
                this.connect(window, cx);
            });
        };
        let fake_car = self.start_fake_car(cx);
        hub_dialog::open(&current, connect, fake_car, window, cx);
    }

    #[cfg(test)]
    pub fn traffic(&self) -> &Entity<Traffic> {
        &self.traffic
    }

    #[cfg(test)]
    pub fn fake_car(&self) -> &Entity<fake_car::FakeCar> {
        &self.shared.fake_car
    }

    /// Gets into a fake car, and goes to its page unless the point is to find what it hides.
    fn start_fake_car(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(Sort, &mut Window, &mut App) + Clone + use<> {
        let shell = cx.entity().downgrade();
        move |sort, window, cx| {
            let _ = shell.update(cx, |this, cx| {
                let car = this.shared.fake_car.clone();
                car.update(cx, |car, cx| car.start(sort, window, cx));
                if sort != Sort::Practice {
                    this.go(Place::FakeCar, window, cx);
                }
            });
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.shared.preferences.read(cx).hub.clone();
        self.shared.live.update(cx, |live, cx| {
            live.attempt(Command::Connect { address }, window, cx);
        });
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shared.live.update(cx, |live, cx| {
            live.attempt(Command::Disconnect, window, cx);
        });
    }

    fn remember(
        &self,
        change: impl FnOnce(&mut Preferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.shared.preferences.update(cx, |preferences, cx| {
            change(preferences);
            cx.notify();
            preferences.save()
        });
        if let Err(error) = saved {
            let text = format!("This will be forgotten: {error}.");
            window.push_notification(Notification::warning(text), cx);
        }
    }

    fn render_heading(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let place = self.tabs.place();
        let detail = match place {
            Place::Traffic => self.traffic.read(cx).summary(cx),
            Place::Investigations => {
                let investigation = self.shared.live.read(cx).state().investigation.as_ref();
                let goal = investigation.map(|it| it.info.goal.clone());
                goal.filter(|goal| !goal.is_empty()).map(SharedString::from)
            }
            Place::Module(address) => {
                let page = self.module_page(address, cx);
                let summary = page.and_then(|page| page.read(cx).summary(cx));
                summary.map(SharedString::from)
            }
            Place::Car | Place::FakeCar | Place::Profiles | Place::Docs(_) => None,
        };
        let page = match place {
            Place::Module(address) => self.module_page(address, cx).cloned(),
            _ => None,
        };
        let actions = match place {
            Place::Investigations => self
                .investigations
                .update(cx, |page, cx| page.render_actions(cx)),
            _ => page.and_then(|page| {
                let actions = page.update(cx, |page, cx| page.render_actions(cx));
                actions.map(IntoElement::into_any_element)
            }),
        };
        h_flex()
            .flex_none()
            .h(look::BAR)
            .pl_4()
            .pr_3()
            .gap_3()
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .flex_none()
                    .max_w_1_2()
                    .truncate()
                    .font_semibold()
                    .child(self.title(place, cx)),
            )
            .children(detail.map(|detail| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.quiet)
                    .child(detail)
            }))
            .child(div().flex_1())
            .children(self.render_pretending(cx))
            .children(self.render_playing(cx))
            .children(self.render_sending_warning(cx))
            .children(actions)
    }

    /// None on K-CAN without a hub, which is then what to sort out first.
    fn module_page(&self, address: &ModuleAddress, cx: &App) -> Option<&Entity<ModulePage>> {
        let connection = &self.shared.live.read(cx).state().connection;
        let in_reach = match address {
            ModuleAddress::Can(_) => matches!(connection, Connection::Connected { .. }),
            ModuleAddress::Usb(_) => true,
        };
        self.modules.get(address).filter(|_| in_reach)
    }

    /// Shown on every page for as long as anything may be sent.
    fn render_sending_warning(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let state = self.shared.live.read(cx).state();
        let on: Vec<String> = live::sending(state)
            .map(|status| {
                let may_send = match status.access {
                    Access::Car => "can command the car",
                    Access::Modules | Access::Listen => "can send to our modules",
                };
                format!("{} {may_send}", status.bus.label())
            })
            .collect();
        if on.is_empty() {
            return None;
        }
        let warning = cx.palette().warning;
        let stop = button("stop-sending")
            .label("Stop")
            .tooltip_with_action("Back to listening on every bus", &StopSending, None)
            .on_click(cx.listener(|this, _, window, cx| this.stop_sending(window, cx)));
        Some(
            under_way("sending-warning", warning, on.join(", "), stop)
                .text_color(warning)
                .font_medium(),
        )
    }

    /// Shown on every page but its own, which has the same button.
    fn render_pretending(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if *self.tabs.place() == Place::FakeCar {
            return None;
        }
        let car = self.shared.fake_car.read(cx);
        let looks = car.looks().filter(|_| car.is_on_bench())?;
        let text = format!("The fake car is the car here, {:.0} km/h", looks.kph);
        let stop = button("stop-pretending")
            .label("Stop")
            .tooltip("Modules stop hearing a car")
            .on_click(cx.listener(|this, _, window, cx| {
                let car = this.shared.fake_car.clone();
                car.update(cx, |car, cx| car.stop(window, cx));
            }));
        let colour = cx.palette().bus(Bus::Kcan);
        Some(under_way("pretending", colour, text, stop))
    }

    /// Shown wherever the saved investigation itself is not.
    fn render_playing(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let state = self.shared.live.read(cx).state();
        let playing = state.playing()?;
        if *self.tabs.place() == Place::Investigations && lists_saved(state) {
            return None;
        }
        let mut saved = state.investigations.iter();
        let title = saved.find(|it| it.name == playing.investigation);
        let title = title.map_or(&playing.investigation, |it| &it.title);
        let text = format!("Playing {title}, {}", words::played(playing, state));
        let stop = button("stop-playing")
            .label("Stop")
            .tooltip("Modules stop hearing the recording")
            .on_click(cx.listener(|this, _, window, cx| {
                this.shared.live.update(cx, |live, cx| {
                    live.attempt(Command::StopPlaying, window, cx);
                });
            }));
        let colour = cx.palette().text;
        Some(under_way("playing", colour, text, stop))
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Place::Module(address) = self.tabs.place()
            && let Some(page) = self.module_page(address, cx)
        {
            return page.clone().into_any_element();
        }
        match (
            self.tabs.place(),
            &self.shared.live.read(cx).state().connection,
        ) {
            // Every page is made before its tab is shown.
            (Place::Module(_), Connection::Connected { .. }) => div().into_any_element(),
            (Place::Docs(_), _) => self.docs.clone().into_any_element(),
            (Place::Profiles, _) => self.profiles.clone().into_any_element(),
            (Place::Investigations, _) => self.investigations.clone().into_any_element(),
            (Place::FakeCar, _) => self.fake_car_page.clone().into_any_element(),
            (Place::Car, Connection::Connected { .. }) => self.car.clone().into_any_element(),
            (Place::Traffic, Connection::Connected { .. }) => {
                self.traffic.clone().into_any_element()
            }
            (_, Connection::Connecting { address, problem }) => {
                let (title, text) = match problem {
                    None if address == ON_THE_CABLE => (
                        "Plug in a hub".into(),
                        "Connect it to this computer with one USB-C cable. It takes about a minute \
                         to start, and then appears here by itself."
                            .into(),
                    ),
                    None => (format!("Connecting to {address}"), String::new()),
                    Some(problem) => (
                        problems::no_hub_at(address),
                        format!(
                            "{} Check the USB-C cable, and give the hub a minute to start. \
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
                            .child(Button::new("another-hub").label("Use another…").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.change_hub(window, cx);
                                }),
                            ))
                            .children(fake_car::buttons(self.start_fake_car(cx)))
                            .child(if address == ON_THE_CABLE {
                                Button::new("not-found")
                                    .ghost()
                                    .label("It is plugged in…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let page = Some("hub-setup.md".into());
                                        this.go(Place::Docs(page), window, cx);
                                    }))
                            } else {
                                Button::new("stop-trying")
                                    .ghost()
                                    .label("Stop trying")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.disconnect(window, cx)
                                    }))
                            }),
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
                            .label(match self.shared.preferences.read(cx).hub.as_str() {
                                ON_THE_CABLE => "Look for a hub".into(),
                                address => format!("Connect to {address}"),
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
                    )
                    .child(
                        Button::new("another-hub")
                            .label("Use another…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.change_hub(window, cx);
                            })),
                    )
                    .children(fake_car::buttons(self.start_fake_car(cx))),
            )
            .into_any_element(),
        }
    }
}

/// An icon or a dot and then a name, from the left, for a button that is as wide as its place.
/// Buttons centre their own.
fn named(mark: impl IntoElement, name: SharedString) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(h_flex().flex_none().w_3p5().justify_center().child(mark))
        .child(div().min_w_0().truncate().child(name))
}

/// Something that goes on whichever page is open, and the button that ends it.
fn under_way(
    id: &'static str,
    colour: Rgba,
    text: String,
    stop: Button,
) -> impl ParentElement + IntoElement + Styled + use<> {
    h_flex()
        .id(id)
        .test_support()
        .min_w_0()
        .gap_2()
        .child(dot(colour))
        .child(div().min_w_0().truncate().child(text))
        .child(stop)
}

/// A small round mark in a bus's colour, or another that means something.
pub fn dot(colour: Rgba) -> Div {
    div().flex_none().size(look::DOT).rounded_full().bg(colour)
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

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        // A slider can only be in one place.
        let bar = self.is_first(cx) && *self.tabs.place() != Place::FakeCar;
        let bar = bar.then(|| self.fake_car_bar.clone());
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ShowCar, window, cx| this.go(Place::Car, window, cx)))
            .on_action(cx.listener(|this, _: &ShowTraffic, window, cx| {
                this.go(Place::Traffic, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowInvestigations, window, cx| {
                this.go(Place::Investigations, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Mark, window, cx| {
                this.shared
                    .marking
                    .update(cx, |marking, cx| marking.press(HeldBy::Key, window, cx));
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == MARK_KEY {
                    this.shared
                        .marking
                        .update(cx, |marking, cx| marking.release(HeldBy::Key, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ShowDocs, window, cx| {
                this.docs_listed = true;
                this.go(this.docs(cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowFakeCar, window, cx| {
                if offer(this.shared.live.read(cx).state()) != Offer::Never {
                    this.go(Place::FakeCar, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowProfiles, window, cx| {
                this.go(Place::Profiles, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Back, window, cx| {
                this.change_tabs(Tabs::go_back, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Forward, window, cx| {
                this.change_tabs(Tabs::go_forward, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                this.change_tabs(|tabs| tabs.step(1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                this.change_tabs(|tabs| tabs.step(-1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                // The last window keeps its last tab.
                if this.tabs.open().len() == 1 && this.shared.open(cx).len() > 1 {
                    this.give_back(cx);
                    window.remove_window();
                } else {
                    this.change_tabs(|tabs| tabs.close(tabs.active()), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowSearch, window, cx| {
                this.search.update(cx, |search, cx| search.open(window, cx));
            }))
            .on_action(
                cx.listener(|this, _: &StopSending, window, cx| this.stop_sending(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ChangeHub, window, cx| this.change_hub(window, cx)))
            .bg(palette.window)
            .text_color(palette.ink)
            .text_sm()
            .child(self.render_title_bar(window, cx))
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .pr(look::GUTTER)
                    .when(self.sidebar, |this| this.child(self.render_sidebar(cx)))
                    .when(!self.sidebar, |this| this.pl(look::GUTTER))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .bg(palette.panel)
                            .border_1()
                            .border_color(palette.line)
                            .rounded(px(8.))
                            .child(self.render_heading(cx))
                            .child(div().flex_1().min_h_0().child(self.render_page(cx)))
                            .children(bar),
                    ),
            )
            .child(self.render_footer(cx))
    }
}
