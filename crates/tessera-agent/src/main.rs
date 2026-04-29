//! `tessera-agent` binary entry point.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use tessera_agent::agent::{run_heartbeat, run_workload_loop};
use tessera_agent::client::ControlClient;
use tessera_agent::executor::Executor;
use tessera_types::RegisterNodeRequest;

/// Command-line arguments for the agent.
#[derive(Debug, Parser)]
#[command(name = "tessera-agent", about = "Tessera data-plane agent")]
struct Args {
    /// Base URL of the control plane.
    #[arg(
        long,
        env = "TESSERA_CONTROL_URL",
        default_value = "http://127.0.0.1:7000"
    )]
    control_url: String,

    /// Name to register this node under.
    #[arg(long, env = "TESSERA_NODE_NAME", default_value = "tessera-node")]
    name: String,

    /// Address the control plane can associate with this node.
    #[arg(long, env = "TESSERA_NODE_ADDRESS", default_value = "127.0.0.1:0")]
    address: String,

    /// Seconds between heartbeats.
    #[arg(long, env = "TESSERA_HEARTBEAT_SECS", default_value_t = 5)]
    heartbeat_secs: u64,

    /// Seconds between assignment polls.
    #[arg(long, env = "TESSERA_POLL_SECS", default_value_t = 2)]
    poll_secs: u64,

    /// Run workloads in a simulated executor instead of spawning real
    /// processes. Useful for demos and for nodes with no binaries to run.
    #[arg(long, env = "TESSERA_SIMULATED")]
    simulated: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let client = ControlClient::new(&args.control_url);

    let node = client
        .register(&RegisterNodeRequest {
            name: args.name.clone(),
            address: args.address.clone(),
        })
        .await?;
    tracing::info!(node_id = %node.id, name = %node.name, "registered with control plane");

    let executor = Arc::new(if args.simulated {
        tracing::info!("running with the simulated executor; no processes will be spawned");
        Executor::simulated()
    } else {
        Executor::process()
    });
    let heartbeat = tokio::spawn(run_heartbeat(
        client.clone(),
        node.id,
        Duration::from_secs(args.heartbeat_secs),
    ));
    let workloads = tokio::spawn(run_workload_loop(
        client,
        executor,
        node.id,
        Duration::from_secs(args.poll_secs),
    ));

    // Neither loop returns on its own; this awaits until one task panics.
    tokio::try_join!(heartbeat, workloads)?;
    Ok(())
}
