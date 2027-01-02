use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

use anyhow::Context;
use cancraft_core::hub::{DEFAULT_PORT, HubRole};
use cancraft_hub::buses::{Buses, Received};
use cancraft_hub::config;
use cancraft_hub::server::{Identity, serve};
use cancraft_hub::simulated::Simulated;
use clap::Parser;
use tokio::net::TcpListener;

/// Shares the car's CAN buses with a connected laptop.
#[derive(Parser)]
struct Options {
    /// Invent traffic instead of using CAN hardware.
    #[arg(long, conflicts_with = "config")]
    simulate: bool,
    /// Simulate a bench hub, with our modules and no car, for pretending to be the car.
    #[arg(long, requires = "simulate")]
    bench: bool,
    /// The file that gives this hub its name and role.
    #[arg(long, default_value = "/etc/cancraft-hub.toml")]
    config: PathBuf,
    /// Address to listen on. Simulated hubs are for this computer only unless told otherwise.
    #[arg(long)]
    listen: Option<SocketAddr>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    if options.simulate {
        let (name, role) = match options.bench {
            true => ("Simulated bench", HubRole::Bench),
            false => ("Simulated hub", HubRole::Simulated),
        };
        let name = name.into();
        let identity = Identity { name, role };
        let listen = options.listen;
        let listen = listen.unwrap_or((Ipv4Addr::LOCALHOST, DEFAULT_PORT).into());
        let (buses, received) = match options.bench {
            true => Simulated::bench(),
            false => Simulated::start(),
        };
        return run(listen, identity, buses, received).await;
    }
    let identity = config::read(&options.config)?;
    let listen = options.listen;
    let listen = listen.unwrap_or((Ipv6Addr::UNSPECIFIED, DEFAULT_PORT).into());
    real(listen, identity).await
}

#[cfg(target_os = "linux")]
async fn real(listen: SocketAddr, identity: Identity) -> anyhow::Result<()> {
    let (buses, received) = cancraft_hub::socketcan::SocketCan::start();
    run(listen, identity, buses, received).await
}

#[cfg(not(target_os = "linux"))]
async fn real(_: SocketAddr, _: Identity) -> anyhow::Result<()> {
    anyhow::bail!("only Linux has CAN hardware support. Use --simulate here")
}

async fn run(
    listen: SocketAddr,
    identity: Identity,
    buses: impl Buses,
    received: Received,
) -> anyhow::Result<()> {
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("could not listen on {listen}"))?;
    println!("{} on {}", identity.name, listener.local_addr()?);
    // Returning, rather than being killed, is what takes the links down.
    tokio::select! {
        served = serve(listener, identity, buses, received) => Ok(served?),
        stopped = told_to_stop() => Ok(stopped?),
    }
}

/// Ctrl-C, or systemd stopping the service.
async fn told_to_stop() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = terminate.recv() => Ok(()),
            stopped = tokio::signal::ctrl_c() => stopped,
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
