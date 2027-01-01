use std::net::SocketAddr;

use anyhow::{Context, bail};
use clap::Parser;
use e87_core::hub::{DEFAULT_PORT, HubRole};
use e87_hub::server::{Identity, serve};
use e87_hub::simulated::Simulated;
use tokio::net::TcpListener;

/// Shares the car's CAN buses with a connected laptop.
#[derive(Parser)]
struct Options {
    /// Invent traffic instead of using CAN hardware.
    #[arg(long)]
    simulate: bool,
    /// Address to listen on.
    #[arg(long, default_value_t = SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)))]
    listen: SocketAddr,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    if !options.simulate {
        bail!("only --simulate is available so far");
    }
    let listener = TcpListener::bind(options.listen)
        .await
        .with_context(|| format!("could not listen on {}", options.listen))?;
    println!("simulated hub on {}", listener.local_addr()?);
    let (buses, received) = Simulated::start();
    let identity = Identity {
        name: "Simulated hub".into(),
        role: HubRole::Simulated,
    };
    tokio::select! {
        served = serve(listener, identity, buses, received) => served?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}
