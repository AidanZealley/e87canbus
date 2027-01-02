//! The desktop app. It shows the engine's state and sends it commands; it keeps no copy of either.

mod bench;
mod car;
mod docs;
mod hub_dialog;
mod inspector;
mod investigations;
mod known;
mod live;
mod look;
mod marking;
mod module;
mod practice;
mod preferences;
mod problems;
mod search;
mod shell;
mod startup;
#[cfg(test)]
mod tests;
mod traffic;

use std::path::PathBuf;

use clap::Parser;
use gpui_kit::component::TitleBar;
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{
    Action, App, AppContext as _, KeyBinding, KeyBindingContextPredicate, Menu, MenuItem, OsAction,
    TaskExt as _, TitlebarOptions, WindowOptions, actions, point, px, size,
};

use preferences::Preferences;
use startup::Startup;

#[derive(Parser)]
struct Options {
    /// The project folder. By default, the one this runs in or was built in, or the last one
    /// chosen in the app.
    #[arg(long)]
    project: Option<PathBuf>,
    /// Address of the hub to connect to, instead of the one used last.
    #[arg(long)]
    hub: Option<String>,
}

actions!(app, [Quit]);

fn init(cx: &mut App) {
    gpui_kit::init(cx);
    look::init(cx);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([shortcut("secondary-q", Quit, None, cx)]);
    shell::bind_keys(cx);
    traffic::bind_keys(cx);
    search::bind_keys(cx);
    module::bind_keys(cx);
    // Last, because menus show the shortcuts that exist when they are made.
    cx.set_menus([
        Menu::new("CANcraft").items([MenuItem::action("Quit CANcraft", Quit)]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select all", SelectAll, OsAction::SelectAll),
        ]),
    ]);
}

/// A keyboard shortcut. `secondary-` means Command on a Mac and Control elsewhere.
fn shortcut(keys: &str, action: impl Action, context: Option<&str>, cx: &App) -> KeyBinding {
    let context = context.map(|it| KeyBindingContextPredicate::parse(it).unwrap().into());
    KeyBinding::load(keys, Box::new(action), context, false, None, cx)
        .expect("shortcuts are written correctly")
}

fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    let preferences = Preferences::load();
    // The engine runs on Tokio's threads and the interface on the main thread. They share only
    // the engine handle.
    let runtime = tokio::runtime::Runtime::new()?;
    let handle = runtime.handle().clone();

    gpui_kit::application()
        // The full set, because the app uses icons the components themselves do not.
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let window = WindowOptions {
                window_min_size: Some(size(px(960.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    // In the middle of the title bar, in line with the sidebar.
                    traffic_light_position: Some(point(px(16.), px(16.))),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(window, cx, |window, cx| {
                let Options { project, hub } = options;
                cx.new(|cx| Startup::new(handle, project, hub, preferences, window, cx))
            })
            .detach_and_log_err(cx);
        });
    Ok(())
}
