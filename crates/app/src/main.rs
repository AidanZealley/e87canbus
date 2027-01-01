//! The desktop app. It shows the engine's state and sends it commands; it keeps no copy of either.

mod shell;

use std::env::current_dir;
use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser;
use e87_core::hub::DEFAULT_PORT;
use e87_engine::{Command, Engine, Project};
use gpui_kit::{App, AppContext as _, TaskExt as _, WindowOptions};

#[derive(Parser)]
struct Options {
    /// The e87canbus folder. Found from the current folder by default.
    #[arg(long)]
    project: Option<PathBuf>,
    /// Address of the hub to connect to.
    #[arg(long, default_value_t = format!("127.0.0.1:{DEFAULT_PORT}"))]
    hub: String,
}

fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    let root = match options.project {
        Some(root) => root,
        None => Project::find(&current_dir()?).context("run this inside the e87canbus folder")?,
    };
    let project = Project::open(root)?;

    // The engine runs on Tokio's threads and the interface on the main thread. They share only
    // the engine handle.
    let runtime = tokio::runtime::Runtime::new()?;
    let engine = {
        let _inside = runtime.enter();
        Engine::start(project)
    };
    let address = options.hub;
    runtime.block_on(engine.run(Command::Connect { address }))?;

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| shell::Shell::new(engine, cx))
            })
            .detach_and_log_err(cx);
        });
    Ok(())
}
