//! What a board runs, and putting something else on it.
//!
//! The engine does the installing and says how far it has got. This page knows what the person
//! chose, which files have been built, and how the last attempt ended.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use e87_core::module::Definition;
use e87_core::module::uds::ModuleAddress;
use e87_engine::{Module, ModuleRequest, ModuleStatus, State};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Task, WeakEntity, Window, div,
};

use super::ModulePage;
use crate::inspector::{fact, mono, section};
use crate::look::{Look as _, button};

/// How installing went, on this page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// Confirmed, and not finished. The module's status says how far it is.
    Asked,
    Done {
        name: String,
    },
    Failed {
        name: String,
        why: String,
    },
}

/// When the firmware for each definition was built, for those that have been.
pub type Builds = BTreeMap<String, SystemTime>;

/// Where PlatformIO puts what it builds, and what the engine needs from there to install it.
const BUILDS: &str = "firmware/.pio/build";
const PARTS: [&str; 3] = ["bootloader.bin", "partitions.bin", "firmware.bin"];

/// Someone may be building it in a terminal while this is on screen.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

fn built(project: &Path, module: &str) -> Option<SystemTime> {
    let times = PARTS.map(|part| {
        let file = project.join(BUILDS).join(module).join(part);
        fs::metadata(file).and_then(|it| it.modified()).ok()
    });
    let [_, _, firmware] = times
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    Some(firmware)
}

fn build_command(module: &str) -> String {
    format!("pio run -d firmware -e {module}")
}

/// Looks for built firmware for as long as the page of a USB board is on screen.
pub struct Looking {
    _task: Task<()>,
}

impl Looking {
    pub fn start(page: WeakEntity<ModulePage>, project: PathBuf, cx: &mut Context<Self>) -> Self {
        let _task = cx.spawn(async move |_, cx| {
            loop {
                let Ok(keys) = page.read_with(cx, |page, cx| {
                    let definitions = page.live.read(cx).state().definitions.iter();
                    definitions.map(|it| it.key.clone()).collect::<Vec<_>>()
                }) else {
                    return;
                };
                let project = project.clone();
                let found = cx.background_spawn(async move {
                    let found = keys.into_iter();
                    found
                        .filter_map(|key| Some((key.clone(), built(&project, &key)?)))
                        .collect::<Builds>()
                });
                let found = found.await;
                let _ = page.update(cx, |page, cx| {
                    if page.builds != found {
                        page.builds = found;
                        cx.notify();
                    }
                });
                cx.background_executor().timer(LOOK_AGAIN).await;
            }
        });
        Self { _task }
    }
}

impl ModulePage {
    /// What to put on the board. What it runs already, until something else is chosen, and nothing
    /// when that is not known.
    fn firmware<'a>(&self, state: &'a State) -> Option<&'a Definition> {
        let on_board = super::definition(state, &self.address);
        let mut definitions = state.definitions.iter();
        match &self.firmware {
            Some(key) => definitions.find(|it| it.key == *key),
            None => on_board,
        }
    }

    pub(super) fn render_firmware(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let state = self.live.read(cx).state().clone();
        let module = state.modules.get(&self.address);
        let panel = section("Firmware", palette).id("firmware").test_support();
        let ModuleAddress::Usb(_) = &self.address else {
            let text = "Firmware can only be installed over a USB cable, from this computer \
                        straight to the module.";
            return panel
                .child(div().text_color(palette.text).child(text))
                .into_any_element();
        };
        let outcome = self.install.as_ref().and_then(|it| it.said());
        let outcome = outcome.map(|(id, text, good)| {
            let colour = if good { palette.good } else { palette.warning };
            div().id(id).test_support().text_color(colour).child(text)
        });
        let Some(module) = module else {
            return panel
                .children(outcome)
                .child(
                    div()
                        .text_color(palette.quiet)
                        .child("Plug the board in to install firmware on it."),
                )
                .into_any_element();
        };
        let chosen = self.firmware(&state);
        let page = cx.entity().downgrade();
        let definitions = state.definitions.clone();
        let (key, busy) = (chosen.map(|it| it.key.clone()), self.is_installing(module));
        let choose = button("choose-firmware")
            .label(chosen.map_or_else(|| "Choose firmware".into(), |it| it.name.clone()))
            .dropdown_caret(true)
            .disabled(busy)
            .dropdown_menu(move |menu, _, _| {
                definitions.iter().fold(menu, |menu, it| {
                    let (page, name) = (page.clone(), it.key.clone());
                    menu.item(
                        PopupMenuItem::new(it.name.clone())
                            .checked(key.as_ref() == Some(&it.key))
                            .on_click(move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.firmware = Some(name.clone());
                                    cx.notify();
                                });
                            }),
                    )
                })
            });
        let on_board = on_board(&state, module);
        let next =
            chosen.map(|it| match self.builds.get(&it.key) {
                Some(built) => {
                    let (page, key) = (cx.entity().downgrade(), it.key.clone());
                    v_flex()
                    .gap_2()
                    .child(
                        fact("To install", palette)
                            .child(div().min_w_0().child(format!("Built {}", age(*built)))),
                    )
                    .child(div().text_color(palette.quiet).child(
                        "The built file does not say its version. The board will, once it runs it.",
                    ))
                    .child(
                        h_flex().child(
                            button("install")
                                .label("Install…")
                                // What is on the board belongs in the question.
                                .disabled(busy || !can_install(module))
                                .on_click(move |_, window, cx| {
                                    confirm(page.clone(), key.clone(), window, cx);
                                }),
                        ),
                    )
                    .into_any_element()
                }
                None => {
                    let command = build_command(&it.key);
                    let copied = command.clone();
                    v_flex()
                        .id("not-built")
                        .test_support()
                        .gap_2()
                        .child(div().child(
                            "This has not been built yet. Run this in the e87canbus folder:",
                        ))
                        .child(
                            mono(cx)
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .bg(palette.selected)
                                .child(command),
                        )
                        .child(
                            h_flex().child(button("copy-build").label("Copy command").on_click(
                                move |_, window, cx| {
                                    let text = copied.clone();
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    window.push_notification("Copied", cx);
                                },
                            )),
                        )
                        .into_any_element()
                }
            });
        panel
            .children(outcome)
            .child(fact("On board", palette).child(div().min_w_0().child(on_board)))
            .child(h_flex().child(choose))
            .children(next)
            .into_any_element()
    }

    pub(super) fn is_installing(&self, module: &Module) -> bool {
        self.install == Some(Install::Asked)
            || matches!(module.status, ModuleStatus::Installing { .. })
    }

    /// What has to be agreed to. None when nothing can be installed now.
    fn question(&self, key: &str, cx: &App) -> Option<Question> {
        let ModuleAddress::Usb(port) = &self.address else {
            return None;
        };
        let state = self.live.read(cx).state();
        let module = state.modules.get(&self.address)?;
        if self.is_installing(module) || !can_install(module) {
            return None;
        }
        let next = state.definitions.iter().find(|it| it.key == key)?;
        let built = age(*self.builds.get(key)?);
        Some(Question {
            name: next.name.clone(),
            facts: [
                ("Port", port.clone()),
                ("On board", on_board(state, module)),
                ("To install", format!("{}, built {built}", next.name)),
            ],
            warnings: warnings(state, module, next),
        })
    }

    fn start_install(&mut self, key: &str, cx: &mut Context<Self>) {
        // Gone since it was asked.
        if self.question(key, cx).is_none() {
            return;
        }
        self.install = Some(Install::Asked);
        self.edits.clear();
        self.ask(ModuleRequest::Install { module: key.into() });
        cx.notify();
    }

    pub(super) fn install_finished(
        &mut self,
        key: &str,
        problem: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let state = self.live.read(cx).state();
        let mut definitions = state.definitions.iter();
        let name = definitions.find(|it| it.key == key);
        let name = name.map_or_else(|| key.to_owned(), |it| it.name.clone());
        self.install = Some(match problem {
            None => Install::Done { name },
            Some(why) => Install::Failed { name, why },
        });
        cx.notify();
    }
}

impl Install {
    /// What to say about it, and whether it went well.
    fn said(&self) -> Option<(&'static str, String, bool)> {
        match self {
            Self::Asked => None,
            Self::Done { name } => Some((
                "installed",
                format!("{name} is installed and running."),
                true,
            )),
            Self::Failed { name, why } => Some((
                "install-failed",
                format!(
                    "Installing {name} went wrong. {why} The board may not start until it is \
                     installed again, which is safe to do."
                ),
                false,
            )),
        }
    }
}

/// Once it is known what is on it, or that nothing answers.
fn can_install(module: &Module) -> bool {
    matches!(
        module.status,
        ModuleStatus::Online { .. } | ModuleStatus::Offline { .. } | ModuleStatus::Silent
    )
}

/// What the board says it runs, such as `Steering 0.1.0`.
fn on_board(state: &State, module: &Module) -> String {
    match (&module.status, module.announcement()) {
        (_, Some(it)) => match state.definition(it) {
            Some(definition) => format!("{} {}", definition.name, it.version),
            None => format!("Unknown, type {}, {}", it.module_type, it.version),
        },
        (ModuleStatus::Silent, _) => "Nothing that answers".into(),
        _ => "Not known yet".into(),
    }
}

/// What someone should think twice about.
fn warnings(state: &State, module: &Module, next: &Definition) -> Vec<String> {
    let mut found = Vec::new();
    match module.announcement() {
        Some(it) if it.module_type != next.module_type => {
            let now = state.definition(it);
            let now = now.map_or("another kind of module", |it| &it.name);
            found.push(format!(
                "This board says it is {now}. It will become {} instead.",
                next.name
            ));
        }
        Some(_) => {}
        None => found.push(
            "This board has not said what it is. It may be blank, or something else entirely. \
             Whatever is on it will be replaced."
                .into(),
        ),
    }
    if module.announcement().is_some_and(|it| it.unsaved) {
        found.push("Changes that are not saved in the module will be lost.".into());
    }
    found
}

/// Asks before anything is replaced. The question is read from the page each time it is drawn, so
/// it names the board that is there now, even if someone swaps it meanwhile.
fn confirm(page: WeakEntity<ModulePage>, key: String, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let palette = cx.palette();
        let question = page.read_with(cx, |page, cx| page.question(&key, cx));
        let Ok(Some(Question {
            name,
            facts,
            warnings,
        })) = question
        else {
            return dialog
                .title("The board cannot be installed on now")
                .description("It was unplugged, or is still starting.");
        };
        let facts = facts.map(|(name, value)| {
            fact(name, palette).child(div().min_w_0().text_color(palette.ink).child(value))
        });
        let warnings = warnings.into_iter().enumerate().map(|(index, text)| {
            let line = div().id(("install-warning", index)).test_support();
            line.text_color(palette.warning).child(text)
        });
        let text = "Saved settings are kept, and each kind of module has its own. Leave the cable \
                    in. If it comes out part way, plug it back in and install again.";
        let (page, key) = (page.clone(), key.clone());
        dialog
            .title(format!("Install {name} on this board?"))
            .description(
                v_flex()
                    .id("install-question")
                    .test_support()
                    .pt_2()
                    .gap_3()
                    .child(v_flex().gap_1p5().children(facts))
                    .children(warnings)
                    .child(text),
            )
            .confirm()
            .ok_text("Install")
            // Enter on its own does not agree to this.
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                let _ = page.update(cx, |this, cx| this.start_install(&key, cx));
                true
            })
    });
}

#[derive(Debug, PartialEq)]
struct Question {
    name: String,
    facts: [(&'static str, String); 3],
    warnings: Vec<String>,
}

/// `5 min ago`.
fn age(at: SystemTime) -> String {
    // A clock that was put back since makes it look as if it has yet to happen.
    let minutes = at.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "1 day ago".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn firmware_is_built_once_every_part_of_it_is_there() {
        let project = TempDir::new().unwrap();
        let folder = project.path().join(BUILDS).join("steering");
        fs::create_dir_all(&folder).unwrap();
        for part in PARTS {
            assert_eq!(built(project.path(), "steering"), None);
            fs::write(folder.join(part), "").unwrap();
        }
        assert!(built(project.path(), "steering").is_some());
        assert_eq!(built(project.path(), "button-pad"), None);
    }

    #[test]
    fn ages_are_rough() {
        let ago = |minutes: u64| age(SystemTime::now() - Duration::from_secs(minutes * 60));
        assert_eq!(ago(0), "just now");
        assert_eq!(ago(59), "59 min ago");
        assert_eq!(ago(150), "2 h ago");
        assert_eq!(ago(60 * 24 * 3), "3 days ago");
    }
}
