//! `tessera-agent` binary entry point.

use anyhow::Result;
use clap::Parser;
use tessera_agent::client::ControlClient;
use tessera_types::RegisterNodeRequest;

/// Command-line arguments for the agent.
#[derive(Debug, Parser)]
#[command(name = "tessera-agent", about = "Tessera data-plane agent")]
struct Args {
    /// Base URL of the control plane.
    #[arg(long, env = "TESSERA_CONTROL_URL", default_value = "http://127.0.0.1:7000")]
    control_url: String,

    /// Name to register this node under.
    #[arg(long, env = "TESSERA_NODE_NAME", default_value = "tessera-node")]
    name: String,

    /// Address the control plane can associate with this node.
    #[arg(long, env = "TESSERA_NODE_ADDRESS", default_value = "127.0.0.1:0")]
    address: String,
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

    Ok(())
}
