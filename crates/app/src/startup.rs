//! Opens the project folder, and says what to do when it cannot be opened.

use std::env::{current_dir, current_exe};
use std::path::{Path, PathBuf};

use cancraft_engine::{Command, Engine, Project};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::{ActiveTheme as _, Icon, TitleBar, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, Styled as _, Window,
};
use tokio::runtime::Handle;

use crate::live::{Live, sentence};
use crate::preferences::Preferences;
use crate::shell::{Place, Shared, Shell};

/// Everything in the window.
pub struct Startup {
    /// The engine's tasks run here, on their own threads.
    runtime: Handle,
    /// Used instead of the remembered address, and not remembered.
    hub: Option<String>,
    stage: Stage,
}

enum Stage {
    /// There is nothing to show without the folder, so this offers ways to open it.
    Stuck {
        folder: Option<PathBuf>,
        problem: String,
        preferences: Preferences,
    },
    Running(Entity<Shell>),
}

impl Startup {
    pub fn new(
        runtime: Handle,
        folder: Option<PathBuf>,
        hub: Option<String>,
        preferences: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        preferences.appearance.apply(window, cx);
        let folder = folder
            .or_else(|| Project::find(&current_dir().ok()?))
            // A Mac app starts in no particular folder, but is usually built inside this one.
            .or_else(|| Project::find(&current_exe().ok()?))
            .or_else(|| preferences.folder.clone());
        let mut this = Self {
            runtime,
            hub,
            stage: Stage::Stuck {
                folder,
                problem: "Choose the folder that holds car/ and modules/.".into(),
                preferences,
            },
        };
        this.open(window, cx);
        this
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Stuck {
            folder: Some(folder),
            problem,
            preferences,
        } = &mut self.stage
        else {
            return;
        };
        match Project::open(folder.clone()) {
            Err(error) => *problem = sentence(&error),
            Ok(project) => {
                let engine = {
                    let _inside = self.runtime.enter();
                    Engine::start(project)
                };
                let live = Live::start(engine, cx);
                let preferences = preferences.clone();
                let folder = folder.clone();
                let address = self.hub.clone().unwrap_or_else(|| preferences.hub.clone());
                live.update(cx, |live, cx| {
                    live.attempt(Command::Connect { address }, window, cx);
                });
                let runtime = self.runtime.clone();
                let shared = Shared::start(live, runtime, folder, preferences, cx);
                let shell = cx.new(|cx| Shell::new(shared, Place::Car, window, cx));
                self.stage = Stage::Running(shell);
            }
        }
        cx.notify();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(chosen) = chosen.await else { return };
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(paths) => {
                    if let Some(path) = paths.and_then(|paths| paths.into_iter().next()) {
                        this.use_folder(&path, window, cx);
                    }
                }
                Err(error) => {
                    if let Stage::Stuck { problem, .. } = &mut this.stage {
                        *problem = sentence(&error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn use_folder(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Stage::Stuck {
            folder,
            preferences,
            ..
        } = &mut self.stage
        {
            // Someone may choose a folder inside it, such as `car`.
            let root = Project::find(path).unwrap_or_else(|| path.into());
            preferences.folder = Some(root.clone());
            *folder = Some(root);
            // Failing to remember it only means being asked again next time.
            let _ = preferences.save();
        }
        self.open(window, cx);
    }
}

impl Render for Startup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (folder, problem) = match &self.stage {
            Stage::Running(shell) => return shell.clone().into_any_element(),
            Stage::Stuck {
                folder, problem, ..
            } => (folder, problem.clone()),
        };
        let again = folder.is_some().then(|| {
            Button::new("open-again")
                .primary()
                .label("Try again")
                .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)))
        });
        let message = Empty::new()
            .header(
                EmptyHeader::new()
                    .media(
                        EmptyMedia::new()
                            .with_variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::FolderOpen)),
                    )
                    .title(EmptyTitle::new().child("Cannot open the project folder"))
                    .description(EmptyDescription::new().child(problem)),
            )
            .content(
                EmptyContent::new()
                    .flex_row()
                    .justify_center()
                    .gap_2()
                    .children(again)
                    .child(
                        Button::new("choose-folder")
                            .label("Choose folder…")
                            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx))),
                    ),
            );
        v_flex()
            .id("cannot-open")
            .test_support()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new())
            .child(message)
            .into_any_element()
    }
}
