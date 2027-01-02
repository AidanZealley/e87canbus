//! What putting a profile on a pad would change, and putting it there.
//!
//! Nothing remembers which profile a pad has. It has one when nothing would change, which is worked
//! out again from what the pad itself says.

use std::collections::BTreeMap;
use std::time::Duration;

use cancraft_core::can::Access;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Setting, Value};
use cancraft_core::profile::Profile;
use cancraft_engine::{Command, Module, ModuleRequest, State};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Disableable as _, WindowExt as _, h_flex};
use gpui_kit::{
    Anchor, App, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Task, Window, div,
};

use super::ProfilesPage;
use crate::functions::{does, find, is_held_back};
use crate::live::sentence;
use crate::look::{Look as _, button};
use crate::module::{ChooseAccess, Reach, definition, reach};
use crate::pad;

/// Asks for a module's own page.
pub struct OpenModule(pub ModuleAddress);

impl EventEmitter<OpenModule> for ProfilesPage {}
impl EventEmitter<ChooseAccess> for ProfilesPage {}

const READ_AGAIN: Duration = Duration::from_secs(1);

/// How the profile on screen compares with a pad.
pub(super) enum Side {
    /// It cannot be asked now.
    Away(Reach),
    Reading,
    /// Putting a profile on would save these too.
    Unsaved,
    Here(Fitting),
}

/// What a pad would have to change.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Fitting {
    /// By number, for the buttons that are not the same.
    pub changes: BTreeMap<u16, Change>,
    /// Buttons whose function is not known here, so nobody can say what they would send.
    pub missing: Vec<u16>,
    /// Buttons that would do nothing, as the pad itself may not send that.
    pub held_back: Vec<u16>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Change {
    id: u16,
    /// What the pad has, in words.
    pub now: String,
    value: Value,
}

impl Fitting {
    fn work_out(
        state: &State,
        profile: &Profile,
        setting: &Setting,
        on_pad: &BTreeMap<u16, Value>,
        access: Access,
    ) -> Self {
        let mut fitting = Self::default();
        for (number, id) in (1..).zip(setting.ids()) {
            let placed = profile.button(number);
            let action = placed.and_then(|it| find(state, &it.action));
            if placed.is_some() && action.is_none() {
                fitting.missing.push(number);
                continue;
            }
            let wanted = placed.zip(action).map(|(it, action)| it.with(&action));
            if (wanted.as_ref()).is_some_and(|it| is_held_back(&it.sequence, access)) {
                fitting.held_back.push(number);
            }
            let now = match on_pad.get(&id) {
                Some(Value::Button(now)) if *now == wanted => continue,
                Some(Value::Button(Some(now))) => match &wanted {
                    Some(wanted) if wanted.sequence == now.sequence => "lit another way".into(),
                    _ => does(state, now),
                },
                Some(_) => "nothing".into(),
                None => "could not be read".into(),
            };
            let value = Value::Button(wanted);
            fitting.changes.insert(number, Change { id, now, value });
        }
        fitting
    }
}

/// Every pad there is, or was until it went quiet.
fn pads(state: &State) -> impl Iterator<Item = &ModuleAddress> {
    let pads = state.modules.keys();
    pads.filter(|it| definition(state, it).is_some_and(|it| pad::buttons(it).is_some()))
}

fn on(address: &ModuleAddress) -> &'static str {
    match address {
        ModuleAddress::Can(_) => "K-CAN pad",
        ModuleAddress::Usb(_) => "USB pad",
    }
}

impl ProfilesPage {
    /// The pad to compare with: the one chosen, or else the first that can be asked.
    fn pad_beside(&self, state: &State) -> Option<ModuleAddress> {
        let chosen = pads(state).find(|it| self.beside.as_ref() == Some(it));
        let ready = || pads(state).find(|it| reach(state, it) == Reach::Ready);
        chosen.or_else(ready).or(pads(state).next()).cloned()
    }

    /// Nothing when there is no pad.
    pub(super) fn side(&self, state: &State, profile: &Profile) -> Option<(ModuleAddress, Side)> {
        let address = self.pad_beside(state)?;
        let module = state.modules.get(&address)?;
        let setting = pad::buttons(definition(state, &address)?)?;
        let announcement = module.announcement()?;
        let side = match reach(state, &address) {
            Reach::Ready if module.settings.is_empty() => Side::Reading,
            Reach::Ready if announcement.unsaved && !self.putting => Side::Unsaved,
            Reach::Ready => {
                let (settings, access) = (&module.settings, announcement.access);
                Side::Here(Fitting::work_out(state, profile, setting, settings, access))
            }
            away => Side::Away(away),
        };
        Some((address, side))
    }

    fn put_on(
        &mut self,
        address: ModuleAddress,
        values: Vec<(u16, Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = ModuleRequest::SaveTogether { values };
        let command = Command::Module { address, request };
        let task = self.live.read(cx).run(command, cx);
        self.putting = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.putting = false;
                // When it worked, the page shows that the pad has it.
                if let Err(error) = result {
                    let text = format!("The pad was not changed. {}", sentence(&error));
                    window.push_notification(Notification::error(text), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Between the profile and the pad that is plugged in.
    pub(super) fn render_side(
        &self,
        state: &State,
        side: Option<&(ModuleAddress, Side)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let row = h_flex()
            .id("beside-pad")
            .test_support()
            .flex_none()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(palette.line);
        let Some((address, side)) = side else {
            let text = "Connect a button pad to put this on it.";
            return row.child(div().text_color(palette.quiet).child(text));
        };
        let pad = on(address);
        let access = || {
            button("choose-access")
                .label("Choose what may be sent")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ChooseAccess)))
        };
        let open = || {
            let address = address.clone();
            button("open-pad")
                .label("Open its page")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenModule(address.clone()))))
        };
        let (text, action) = match side {
            Side::Away(Reach::HubOnlyListens) => (
                "Allow sending to our modules on K-CAN to compare this with the pad.".into(),
                Some(access()),
            ),
            Side::Away(Reach::HeldByAnother) => (
                "Another computer on this hub is using K-CAN, so the pad cannot be read from here."
                    .into(),
                None,
            ),
            Side::Away(_) => (format!("The {pad} has gone quiet."), None),
            Side::Reading => (format!("The {pad} is being read…"), None),
            Side::Unsaved => (
                format!("The {pad} has changes that are not saved. Save or revert those first."),
                Some(open()),
            ),
            Side::Here(fitting) => match (fitting.missing.first(), fitting.changes.len()) {
                (Some(number), _) => (
                    format!("Button {number} has a missing function, so this cannot go on a pad."),
                    None,
                ),
                (None, 0) => match fitting.held_back.len() {
                    0 => (format!("The {pad} has this profile."), None),
                    some => (
                        format!("The {pad} has this profile. {}", held_back(some)),
                        Some(open()),
                    ),
                },
                (None, count) => {
                    let changes = fitting.changes.values();
                    let values: Vec<_> = changes.map(|it| (it.id, it.value.clone())).collect();
                    let address = address.clone();
                    let put = button("put-on-pad")
                        .primary()
                        .label("Put on pad")
                        .disabled(self.putting)
                        .tooltip("Changes these buttons and saves them in the pad")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.put_on(address.clone(), values.clone(), window, cx);
                        }));
                    let text = match count {
                        1 => format!("1 button on the {pad} would change."),
                        _ => format!("{count} buttons on the {pad} would change."),
                    };
                    let text = match fitting.held_back.len() {
                        0 => text,
                        some => format!("{text} {}", held_back(some)),
                    };
                    (text, Some(put))
                }
            },
        };
        let several = pads(state).count() > 1;
        let choose = several.then(|| {
            let (page, now) = (cx.entity().downgrade(), address.clone());
            let pads: Vec<_> = pads(state).cloned().collect();
            button("which-pad")
                .label(on(address))
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    pads.iter().fold(menu, |menu, pad| {
                        let (page, pad) = (page.clone(), pad.clone());
                        menu.item(PopupMenuItem::new(on(&pad)).checked(pad == now).on_click(
                            move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.beside = Some(pad.clone());
                                    cx.notify();
                                });
                            },
                        ))
                    })
                })
        });
        row.children(choose)
            .child(div().flex_1().min_w_0().child(text))
            .children(action)
    }

    /// What to read next, if anything can be.
    fn wanted(&self, cx: &App) -> Option<Command> {
        let state = self.live.read(cx).state();
        let address = self.pad_beside(state)?;
        let unread =
            (state.modules.get(&address)).is_some_and(|it: &Module| it.settings.is_empty());
        let request = ModuleRequest::ReadSettings;
        (unread && reach(state, &address) == Reach::Ready)
            .then_some(Command::Module { address, request })
    }
}

fn held_back(count: usize) -> String {
    match count {
        1 => "1 button does nothing until the pad may command the car.".into(),
        _ => format!("{count} buttons do nothing until the pad may command the car."),
    }
}

/// Reads the pad's buttons while a profile is on screen. The engine keeps them right from then on.
pub(super) struct Comparing {
    _task: Task<()>,
}

impl Comparing {
    pub(super) fn start(page: gpui_kit::WeakEntity<ProfilesPage>, cx: &mut Context<Self>) -> Self {
        let _task = cx.spawn(async move |_, cx| {
            loop {
                let asked = page.update(cx, |this, cx| {
                    let command = this.wanted(cx)?;
                    Some(this.live.read(cx).run(command, cx))
                });
                match asked {
                    // A pad that will not answer is asked again, and the page says it is being read.
                    Ok(Some(task)) => drop(task.await),
                    Ok(None) => {}
                    Err(_) => return,
                }
                cx.background_executor().timer(READ_AGAIN).await;
            }
        });
        Self { _task }
    }
}

#[cfg(test)]
mod tests {
    use cancraft_core::action::{Button, Style};
    use cancraft_core::catalogue::Actions;
    use cancraft_core::module::Definition;
    use cancraft_core::profile::Placed;

    use super::*;

    fn state() -> State {
        let file = include_str!("../../../../car/actions.toml");
        let modules = [
            include_str!("../../../../modules/button-pad.toml"),
            include_str!("../../../../modules/steering.toml"),
        ];
        State {
            actions: Actions::parse(file).unwrap(),
            definitions: modules.map(|it| Definition::parse(it).unwrap()).into(),
            ..State::default()
        }
    }

    fn placed(number: u16, action: &str) -> Placed {
        Placed {
            number,
            action: action.into(),
            colour: [255, 0, 0],
            style: Style::Solid,
        }
    }

    #[test]
    fn only_what_differs_would_change() {
        let state = state();
        let setting = pad::buttons(&state.definitions[0]).unwrap();
        let has = |placed: &Placed| {
            let action = find(&state, &placed.action).unwrap();
            placed.with(&action)
        };
        let (off, on) = (placed(1, "dsc-off"), placed(2, "dsc-on"));
        let curve = placed(4, "steering.curve-1");
        let blue = Button {
            colour: [0, 0, 255],
            ..has(&curve)
        };
        let mut on_pad: BTreeMap<u16, Value> =
            setting.ids().map(|id| (id, Value::Button(None))).collect();
        let mut set = |number: u16, button| {
            on_pad.insert(setting.id + number - 1, Value::Button(Some(button)));
        };
        set(1, has(&off));
        set(3, has(&on));
        set(4, blue);
        let profile = Profile {
            name: "Daily".into(),
            buttons: vec![off, on, curve, placed(5, "ejector-seat")],
        };
        let fitting = Fitting::work_out(&state, &profile, setting, &on_pad, Access::Modules);
        let now = fitting
            .changes
            .iter()
            .map(|(number, it)| (*number, it.now.as_str()));
        let expected = [(2, "nothing"), (3, "DSC on"), (4, "lit another way")];
        assert!(now.eq(expected), "{:?}", fitting.changes);
        assert_eq!(fitting.missing, [5]);
        // The steering module's own commands are allowed, and the car's are not.
        assert_eq!(fitting.held_back, [1, 2]);

        let values = fitting.changes.values().map(|it| (it.id, it.value.clone()));
        on_pad.extend(values);
        let fitting = Fitting::work_out(&state, &profile, setting, &on_pad, Access::Car);
        assert_eq!((fitting.changes.len(), fitting.held_back.len()), (0, 0));
    }
}
