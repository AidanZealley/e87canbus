//! The desktop app. It shows the engine's state and sends it commands; it keeps no copy of either.

mod car;
mod docs;
mod hub_dialog;
mod known;
mod live;
mod preferences;
mod problems;
mod shell;
mod sniffer;
mod startup;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use clap::Parser;
use e87_core::can::Bus;
use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::{
    Action, App, AppContext as _, Hsla, KeyBinding, KeyBindingContextPredicate, TaskExt as _,
    WindowOptions, px, size,
};

use preferences::Preferences;
use startup::Startup;

#[derive(Parser)]
struct Options {
    /// The e87canbus folder. Found from the current folder, or remembered, by default.
    #[arg(long)]
    project: Option<PathBuf>,
    /// Address of the hub to connect to, instead of the one used last.
    #[arg(long)]
    hub: Option<String>,
}

/// Each bus keeps one colour throughout the app.
fn bus_color(bus: Bus, theme: &Theme) -> Hsla {
    match bus {
        Bus::Kcan => theme.blue,
        Bus::Ptcan => theme.magenta,
        Bus::Fcan => theme.cyan,
    }
}

fn init(cx: &mut App) {
    gpui_kit::init(cx);
    shell::bind_keys(cx);
    sniffer::bind_keys(cx);
    docs::bind_keys(cx);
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
