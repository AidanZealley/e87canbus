//! One of our own modules: its settings, what it measures and what is wrong with it.
//!
//! The module owns its settings. This page shows what the module says it is using, and asks for a
//! change once the person has finished making it. Whether anything is unsaved is the module's own
//! word too. What a person is part way through, and a change the module has not answered yet, are
//! all this page knows by itself.

mod buttons;
mod curve;
mod detail;
mod firmware;
mod log;
mod settings;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use cancraft_core::can::{Access, Bus};
use cancraft_core::hub::HubRole;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Definition, Kind, Value};
use cancraft_engine::{
    Command, CommandError, Connection, Module, ModuleRequest, ModuleStatus, State,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Disableable as _, Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, actions, div, px,
};
use tokio::sync::mpsc;

use crate::known::module_name;
use crate::live::{Live, sentence};
use crate::look::{self, Look as _, button};
use crate::shell::dot;
use crate::shortcut;
use firmware::{Builds, Install, Looking};
use settings::{Edit, NumberField};

actions!(module, [Save]);

const CONTEXT: &str = "ModulePage";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([shortcut("secondary-s", Save, Some(CONTEXT), cx)]);
    buttons::bind_keys(cx);
    curve::bind_keys(cx);
}

/// The user wants to change what may be sent on K-CAN.
pub struct ChooseAccess;

impl EventEmitter<ChooseAccess> for ModulePage {}

/// Often enough to watch a value move.
const READ_AGAIN: Duration = Duration::from_millis(250);

pub struct ModulePage {
    live: Entity<Live>,
    address: ModuleAddress,
    /// Done one at a time and in order, so a save comes after the changes made before it.
    requests: mpsc::UnboundedSender<ModuleRequest>,
    /// Settings that a person is changing, by id. The rest show the module's own value.
    edits: BTreeMap<u16, Edit>,
    numbers: BTreeMap<u16, NumberField>,
    tries: Tries,
    first_read: FirstRead,
    /// The button being looked at, by its setting id.
    chosen: Option<u16>,
    /// The pad is one stop for the Tab key, and the arrows go round it.
    pad: FocusHandle,
    project: PathBuf,
    /// Chosen to go on the board next, by its definition key.
    firmware: Option<String>,
    builds: Builds,
    /// How the last one went, until the next.
    install: Option<Install>,
    /// Where the debug log is scrolled to.
    log: ScrollHandle,
    /// The steering curve being looked at, by its setting id, and the point on it.
    curve: Option<u16>,
    point: usize,
    /// One stop too. The arrows choose a point and move it.
    chart: FocusHandle,
    focus: FocusHandle,
    _live_changed: Subscription,
    _left_chart: Subscription,
    _asking: Task<()>,
}

/// What became of values that were tried and not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tries {
    /// The module's settings are here, and this is what it says of them.
    Known { unsaved: bool },
    /// Its settings have to be read again. It may have restarted, or only been out of reach.
    OutOfSight { unsaved: bool },
    /// It came back without them.
    Gone,
}

impl Tries {
    /// The engine empties `settings` whenever the module may no longer have the same ones.
    fn next(self, module: Option<&Module>) -> Self {
        let here = module.filter(|it| !it.settings.is_empty());
        let unsaved = here.and_then(Module::announcement).map(|it| it.unsaved);
        match (self, unsaved) {
            (Self::Known { unsaved }, None) => Self::OutOfSight { unsaved },
            (Self::OutOfSight { unsaved: true }, Some(false)) => Self::Gone,
            // Said until something new is tried.
            (Self::Gone, None | Some(false)) => Self::Gone,
            (Self::OutOfSight { .. }, None) => self,
            (_, Some(unsaved)) => Self::Known { unsaved },
        }
    }
}

/// Reading the settings for the first time. The engine keeps them up to date from then on, so they
/// are only asked for once. Asking again and again would repeat the same refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FirstRead {
    NotYet,
    Asked,
    Failed(String),
}

/// Whether the module can be asked anything now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Ready,
    /// The hub may not send on K-CAN, so neither can we.
    HubOnlyListens,
    /// Another laptop on the same hub is the one that may.
    HeldByAnother,
    /// It was here and has gone quiet.
    Quiet,
    /// It has not said what it is, or it is not there.
    Unknown,
}

fn reach(state: &State, address: &ModuleAddress) -> Reach {
    match state.modules.get(address).map(|module| &module.status) {
        Some(ModuleStatus::Online { .. }) => match address {
            ModuleAddress::Usb(_) => Reach::Ready,
            ModuleAddress::Can(_) if state.reaches_modules() => Reach::Ready,
            ModuleAddress::Can(_) if state.access(Bus::Kcan) < Access::Modules => {
                Reach::HubOnlyListens
            }
            ModuleAddress::Can(_) => Reach::HeldByAnother,
        },
        Some(ModuleStatus::Offline { .. }) => Reach::Quiet,
        _ => Reach::Unknown,
    }
}

/// What the module at this address says it is.
fn definition<'a>(state: &'a State, address: &ModuleAddress) -> Option<&'a Definition> {
    state.definition(state.modules.get(address)?.announcement()?)
}

pub fn is_unsaved(state: &State, address: &ModuleAddress) -> bool {
    let module = state.modules.get(address);
    let announcement = module.and_then(Module::announcement);
    announcement.is_some_and(|it| it.unsaved)
}

/// Whether a change here is felt at the steering wheel.
fn steers_the_car(state: &State, definition: &Definition) -> bool {
    let in_the_car = matches!(
        &state.connection,
        Connection::Connected { hub, .. } if hub.role == HubRole::Car
    );
    let mut settings = definition.settings.iter();
    in_the_car && settings.any(|it| matches!(it.kind, Kind::SteeringCurve { .. }))
}

impl ModulePage {
    pub fn new(
        live: Entity<Live>,
        address: ModuleAddress,
        project: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (requests, mut asked) = mpsc::unbounded_channel();
        let _asking = cx.spawn_in(window, async move |this, cx| {
            while let Some(request) = asked.recv().await {
                let Ok(Some(task)) = this.update(cx, |this, cx| this.start(&request, cx)) else {
                    continue;
                };
                let result = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.finished(request, result, window, cx);
                });
            }
        });
        let _live_changed = cx.observe_in(&live, window, |this, _, window, cx| {
            this.follow(window, cx);
        });
        let chart = cx.focus_handle().tab_stop(true);
        let _left_chart = cx.on_blur(&chart, window, |this, window, cx| {
            // Also said when another app comes to the front.
            if !this.chart.is_focused(window) {
                this.finish_drawing(window, cx);
            }
        });
        let mut page = Self {
            live,
            address,
            requests,
            edits: BTreeMap::new(),
            numbers: BTreeMap::new(),
            tries: Tries::Known { unsaved: false },
            first_read: FirstRead::NotYet,
            chosen: None,
            pad: cx.focus_handle().tab_stop(true),
            project,
            firmware: None,
            builds: Builds::new(),
            install: None,
            log: ScrollHandle::new(),
            curve: None,
            point: 0,
            chart,
            focus: cx.focus_handle(),
            _live_changed,
            _left_chart,
            _asking,
        };
        page.follow(window, cx);
        page
    }

    /// Catches up with what the module says.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state().clone();
        let module = state.modules.get(&self.address);
        self.tries = self.tries.next(module);
        if reach(&state, &self.address) != Reach::Ready {
            // Never sent later, when it might surprise someone.
            self.edits.retain(|_, edit| edit.is_sent());
        }
        if module.is_none_or(|module| module.settings.is_empty()) {
            self.edits.clear();
        }
        if module.is_none() && matches!(self.install, Some(Install::Done { .. })) {
            // The next board on this port may be another one.
            self.install = None;
        }
        self.read_once(&state);
        if let Some(definition) = definition(&state, &self.address) {
            self.make_fields(definition, window, cx);
        }
        self.show_numbers(window, cx);
        cx.notify();
    }

    fn read_once(&mut self, state: &State) {
        if definition(state, &self.address).is_none() {
            // Whatever comes back is a new conversation for the engine too.
            self.first_read = FirstRead::NotYet;
        } else if self.first_read == FirstRead::NotYet
            && reach(state, &self.address) == Reach::Ready
        {
            self.read_settings();
        }
    }

    fn read_settings(&mut self) {
        self.first_read = FirstRead::Asked;
        self.ask(ModuleRequest::ReadSettings);
    }

    fn ask(&self, request: ModuleRequest) {
        // Fails only while the page is being closed.
        let _ = self.requests.send(request);
    }

    fn start(
        &self,
        request: &ModuleRequest,
        cx: &App,
    ) -> Option<Task<Result<cancraft_engine::Done, CommandError>>> {
        // A newer value for the same setting is already on its way.
        if let ModuleRequest::Try { id, value } = request
            && self.edits.get(id) != Some(&Edit::Trying(value.clone()))
        {
            return None;
        }
        let (address, request) = (self.address.clone(), request.clone());
        let command = Command::Module { address, request };
        Some(self.live.read(cx).run(command, cx))
    }

    fn finished(
        &mut self,
        request: ModuleRequest,
        result: Result<cancraft_engine::Done, CommandError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let problem = result.err().map(|error| sentence(&error));
        match request {
            ModuleRequest::Try { id, value } => {
                // Someone may have changed it again meanwhile.
                if self.edits.get(&id) == Some(&Edit::Trying(value)) {
                    match problem {
                        None => self.edits.remove(&id),
                        Some(problem) => self.edits.insert(id, Edit::Refused(problem)),
                    };
                    self.follow(window, cx);
                }
            }
            ModuleRequest::ReadSettings => {
                self.first_read = problem.map_or(FirstRead::Asked, FirstRead::Failed);
                self.follow(window, cx);
            }
            ModuleRequest::Install { module } => self.install_finished(&module, problem, cx),
            _ => {
                if let Some(problem) = problem {
                    window.push_notification(Notification::error(problem), cx);
                }
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state();
        if reach(state, &self.address) != Reach::Ready {
            return;
        }
        self.finish_drawing(window, cx);
        // A number still being typed is part of what they want saved. If it makes no sense they
        // need to see that first.
        let mut changing = self.numbers.keys().copied().collect::<Vec<_>>().into_iter();
        if changing.all(|id| self.finish_typing(id, window, cx)) {
            self.ask(ModuleRequest::Save);
        }
    }

    /// Everything the person was part way through goes, along with what was tried.
    fn replace_settings(
        &mut self,
        request: ModuleRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edits.clear();
        self.ask(request);
        self.follow(window, cx);
    }

    /// For the heading of the window.
    pub fn summary(&self, cx: &App) -> Option<&'static str> {
        is_unsaved(self.live.read(cx).state(), &self.address).then_some("Unsaved change")
    }

    /// For the heading of the window too.
    pub fn render_actions(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let state = self.live.read(cx).state();
        definition(state, &self.address)?;
        let ready = reach(state, &self.address) == Reach::Ready;
        let unsaved = is_unsaved(state, &self.address);
        let page = cx.entity().downgrade();
        let replace = move |request: ModuleRequest| {
            let page = page.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = page.update(cx, |this, cx| match this.may_go_silent(&request, cx) {
                    Some(why) => this.confirm_silence(request.clone(), why, window, cx),
                    None => this.replace_settings(request.clone(), window, cx),
                });
            }
        };
        let revert = button("revert-module")
            .label("Revert")
            .disabled(!ready)
            .tooltip("Go back to the settings saved in the module")
            .on_click(replace(ModuleRequest::Revert));
        let save = button("save-module")
            .primary()
            .label("Save to module")
            .disabled(!ready)
            .tooltip_with_action("Keep these settings after a restart", &Save, None)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let more = Button::new("more-module")
            .ghost()
            .h(look::BUTTON)
            .icon(Icon::new(IconName::Ellipsis))
            .accessibility_label("More")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let item = |name: &'static str, request| {
                    PopupMenuItem::new(name)
                        .disabled(!ready)
                        .on_click(replace(request))
                };
                menu.item(item("Use the default settings", ModuleRequest::Defaults))
                    .item(item("Restart the module", ModuleRequest::Restart))
            });
        Some(
            h_flex()
                .flex_none()
                .gap_2()
                .children(unsaved.then_some(revert))
                .children(unsaved.then_some(save))
                .child(more),
        )
    }

    /// Anything to know before changing a setting.
    fn render_notices(&self, definition: &Definition, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let palette = cx.palette();
        let state = self.live.read(cx).state();
        let read = state
            .modules
            .get(&self.address)
            .is_some_and(|module| !module.settings.is_empty());
        let notice = |id: &'static str, text: String| {
            h_flex()
                .id(id)
                .test_support()
                .flex_none()
                .gap_3()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(palette.line)
                .child(dot(palette.warning))
                .child(div().flex_1().min_w_0().child(text))
        };
        let mut notices = Vec::new();
        match reach(state, &self.address) {
            Reach::HubOnlyListens => {
                let text = match read {
                    true => {
                        "These are the last known values. Allow sending to our modules on K-CAN \
                         to change them."
                    }
                    false => "Allow sending to our modules on K-CAN to see these settings.",
                };
                let choose = button("choose-access")
                    .label("Choose what may be sent")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ChooseAccess)));
                notices.push(notice("only-listening", text.into()).child(choose));
            }
            Reach::HeldByAnother => {
                let values = if read {
                    " These are the last known values."
                } else {
                    ""
                };
                let text = format!(
                    "Another computer on this hub is using K-CAN, so nothing can be read or \
                     changed from here.{values}"
                );
                notices.push(notice("held-by-another", text));
            }
            Reach::Quiet => {
                let values = if read {
                    " These are its last known values."
                } else {
                    ""
                };
                let text = format!("{} has gone quiet.{values}", definition.name);
                notices.push(notice("gone-quiet", text));
            }
            Reach::Ready => match &self.first_read {
                FirstRead::Failed(why) if !read => {
                    let text = format!("The settings could not be read. {why}");
                    let again = button("read-again")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.read_settings();
                            cx.notify();
                        }));
                    notices.push(notice("not-read", text).child(again));
                }
                _ if steers_the_car(state, definition) => {
                    let text = "Changing a value here changes how the car steers straight away.";
                    notices.push(notice("steers-the-car", text.into()));
                }
                _ => {}
            },
            Reach::Unknown => {}
        }
        if self.tries == Tries::Gone {
            let text = format!(
                "Changes that were not saved are gone. {} probably restarted.",
                definition.name
            );
            let close =
                button("seen-gone")
                    .label("OK")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.tries = Tries::Known { unsaved: false };
                        this.follow(window, cx);
                    }));
            notices.push(notice("tries-gone", text).child(close));
        }
        let notices = notices.into_iter();
        notices.map(IntoElement::into_any_element).collect()
    }

    /// Shown instead of the settings until the module says what it is.
    fn render_unknown(&self, cx: &mut Context<Self>) -> Empty {
        let state = self.live.read(cx).state().clone();
        let name = module_name(&state, &self.address);
        let status = state.modules.get(&self.address).map(|it| &it.status);
        let (title, text) = match (status, &self.address) {
            (None, ModuleAddress::Can(_)) => (
                format!("{name} has not been heard"),
                "It may not be fitted or have power. A new module also stays silent on K-CAN until \
                 it is allowed to send, which takes a USB cable."
                    .into(),
            ),
            (None, ModuleAddress::Usb(_)) => (
                "Nothing is plugged in here".into(),
                "Plug the board back in, and it will be on the left.".into(),
            ),
            (Some(ModuleStatus::Asking), _) => (
                "Asking what this is".into(),
                "A board takes a few seconds to start.".into(),
            ),
            (Some(ModuleStatus::Silent), _) => (
                "No answer".into(),
                "It may be a blank board, or something else entirely. Installing firmware replaces \
                 whatever is on it."
                    .into(),
            ),
            (Some(ModuleStatus::Unavailable { problem }), _) => {
                ("This cannot be opened".into(), sentence(problem))
            }
            (Some(ModuleStatus::Installing { module, progress }), _) => {
                let mut definitions = state.definitions.iter();
                let firmware = definitions.find(|it| it.key == *module);
                (
                    format!("Installing {}", firmware.map_or(module, |it| &it.name)),
                    format!("{:.0}% done. Leave the cable in.", progress * 100.),
                )
            }
            (Some(ModuleStatus::Online { .. } | ModuleStatus::Offline { .. }), _) => (
                "This kind of module is not known".into(),
                "No file in the modules folder describes it.".into(),
            ),
        };
        let more = match status {
            Some(ModuleStatus::Installing { progress, .. }) => Some(
                Progress::new("install-progress")
                    .w(px(240.))
                    .value(progress * 100.)
                    .accessibility_label("Installing")
                    .into_any_element(),
            ),
            Some(ModuleStatus::Silent) => Some(
                button("ask-again")
                    .label("Ask again")
                    .on_click(cx.listener(|this, _, _, _| this.ask(ModuleRequest::Identify)))
                    .into_any_element(),
            ),
            _ => None,
        };
        let empty = Empty::new().header(
            EmptyHeader::new()
                .media(
                    EmptyMedia::new()
                        .with_variant(EmptyMediaVariant::Icon)
                        .child(Icon::new(IconName::CircuitBoard)),
                )
                .title(EmptyTitle::new().child(title))
                .description(EmptyDescription::new().child(text)),
        );
        match more {
            Some(more) => empty.content(EmptyContent::new().child(more)),
            None => empty,
        }
    }
}

/// Reads from the module for as long as its page is on screen.
struct Reading {
    _task: Task<()>,
}

impl Reading {
    fn start(live: Entity<Live>, address: ModuleAddress, cx: &mut Context<Self>) -> Self {
        let _task = cx.spawn(async move |_, cx| {
            loop {
                let task = live.update(cx, |live, cx| {
                    let request = wanted(live.state(), &address)?;
                    let address = address.clone();
                    Some(live.run(Command::Module { address, request }, cx))
                });
                if let Some(task) = task {
                    // What could be read is in the state, and the page says what is wrong.
                    let _ = task.await;
                }
                cx.background_executor().timer(READ_AGAIN).await;
            }
        });
        Self { _task }
    }
}

/// What to read next, if anything can be.
fn wanted(state: &State, address: &ModuleAddress) -> Option<ModuleRequest> {
    let definition = definition(state, address)?;
    let ready = reach(state, address) == Reach::Ready;
    (ready && !definition.readings.is_empty()).then_some(ModuleRequest::ReadReadings)
}

impl Focusable for ModulePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ModulePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.use_keyed_state("reading", cx, |_, cx| {
            Reading::start(self.live.clone(), self.address.clone(), cx)
        });
        let state = self.live.read(cx).state().clone();
        let on_usb = matches!(self.address, ModuleAddress::Usb(_));
        if on_usb {
            let (page, project) = (cx.entity().downgrade(), self.project.clone());
            window.use_keyed_state("looking", cx, |_, cx| Looking::start(page, project, cx));
        }
        let module = state.modules.get(&self.address);
        let definition = definition(&state, &self.address);
        let page = v_flex()
            .id("module")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .size_full();
        // On K-CAN there is nothing to do here for a module that has said nothing.
        if definition.is_none() && !on_usb {
            return page.child(self.render_unknown(cx));
        }
        let main = match definition {
            Some(definition) => self
                .render_settings(definition, window, cx)
                .into_any_element(),
            None => self.render_unknown(cx).h_full().into_any_element(),
        };
        let log = module
            .filter(|_| on_usb)
            .map(|module| self.render_log(module, cx));
        page.children(
            definition
                .map(|it| self.render_notices(it, cx))
                .into_iter()
                .flatten(),
        )
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(
                            div()
                                .id("settings")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(main),
                        )
                        .children(log),
                )
                .child(
                    div()
                        .id("module-detail")
                        .flex_none()
                        .w(look::INSPECTOR)
                        .h_full()
                        .overflow_y_scroll()
                        .border_l_1()
                        .border_color(cx.palette().line)
                        .children(definition.map(|it| self.render_detail(it, cx)))
                        .child(self.render_firmware(cx))
                        .child(self.render_about(definition, cx)),
                ),
        )
    }
}

/// The value as the module would keep it, which is in steps of its own.
fn kept(kind: &Kind, value: &Value) -> Option<Value> {
    kind.decode(&kind.encode(value).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use cancraft_core::module::{Announcement, Version};

    use super::*;

    /// What the engine shows of a module, with its settings read or not.
    fn module(read: bool, unsaved: bool) -> Module {
        let announcement = Announcement {
            module_type: 1,
            version: Version(0, 1, 0),
            access: Access::Modules,
            unsaved,
            revision: 0,
            faults: 0,
            counter: 0,
        };
        Module {
            status: ModuleStatus::Online { announcement },
            settings: read
                .then_some((0x0100, Value::Number(1.)))
                .into_iter()
                .collect(),
            saved: BTreeMap::new(),
            saved_access: None,
            readings: BTreeMap::new(),
            log: VecDeque::new(),
        }
    }

    fn after(seen: &[Option<Module>]) -> Tries {
        let start = Tries::Known { unsaved: false };
        seen.iter()
            .fold(start, |tries, module| tries.next(module.as_ref()))
    }

    #[test]
    fn tries_are_only_gone_when_the_module_comes_back_without_them() {
        let (tried, clean) = (module(true, true), module(true, false));
        let restarted = module(false, false);
        let gone = [Some(tried.clone()), Some(restarted), Some(clean.clone())];
        assert_eq!(after(&gone), Tries::Gone);
        // The cable or the hub was away.
        assert_eq!(
            after(&[Some(tried.clone()), None, Some(clean.clone())]),
            Tries::Gone
        );
        let kept = [Some(tried.clone()), None, Some(tried.clone())];
        assert_eq!(after(&kept), Tries::Known { unsaved: true });
        // Saved or reverted.
        let saved = [Some(tried), Some(clean.clone())];
        assert_eq!(after(&saved), Tries::Known { unsaved: false });
        let never_tried = [Some(clean.clone()), None, Some(clean)];
        assert_eq!(after(&never_tried), Tries::Known { unsaved: false });
    }
}
