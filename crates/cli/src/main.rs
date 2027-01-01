use std::env::current_dir;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use e87_core::can::Bus;
use e87_core::hub::DEFAULT_PORT;
use e87_engine::{Command, Connection, Engine, Project, Trace};

/// Work with the car from a terminal.
#[derive(Parser)]
#[command(name = "e87")]
struct Options {
    /// The hub's address.
    #[arg(long, global = true, default_value_t = format!("127.0.0.1:{DEFAULT_PORT}"))]
    hub: String,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// List every id on the buses, with its latest data and meaning.
    Trace {
        /// Only this bus: kcan, ptcan or fcan.
        #[arg(long)]
        bus: Option<Bus>,
        /// How long to listen first.
        #[arg(long, default_value_t = 2)]
        seconds: u64,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    let root = Project::find(&current_dir()?).context("run this inside the e87canbus folder")?;
    let engine = Engine::start(Project::open(root)?);
    let address = options.hub;
    engine.run(Command::Connect { address }).await?;
    connected(&engine).await?;
    match options.action {
        Action::Trace { bus, seconds } => {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            print_trace(&engine.trace().borrow(), &engine, bus);
        }
    }
    Ok(())
}

/// Fails on the first problem instead of retrying, since someone is waiting at a terminal.
async fn connected(engine: &Engine) -> anyhow::Result<()> {
    let mut state = engine.state();
    let state = state
        .wait_for(|state| {
            !matches!(
                state.connection,
                Connection::Connecting { problem: None, .. }
            )
        })
        .await?;
    match &state.connection {
        Connection::Connecting {
            address,
            problem: Some(problem),
        } => anyhow::bail!("could not reach the hub at {address}: {problem}"),
        _ => Ok(()),
    }
}

fn print_trace(trace: &Trace, engine: &Engine, only: Option<Bus>) {
    let state = engine.state().borrow().clone();
    for ((bus, id), row) in &trace.rows {
        if only.is_some_and(|only| only != *bus) {
            continue;
        }
        let every = row
            .every_ms
            .map_or(String::new(), |every| format!("{every:.0} ms"));
        let known = state.messages.get(*bus, *id);
        let name = known.map_or("", |message| &message.name);
        let values: String = known
            .iter()
            .flat_map(|message| &message.signals)
            .filter_map(|signal| {
                let decoded = signal.decode(&row.latest.frame.data)?;
                let value = decoded
                    .name
                    .unwrap_or_else(|| format!("{:.1} {}", decoded.value, signal.unit));
                Some(format!("  {}: {}", signal.name, value.trim_end()))
            })
            .collect();
        println!(
            "{:<6} {id}  {:<16}  {every:>7}  {name}{values}",
            bus.label(),
            row.latest.frame.data.to_string()
        );
    }
}
