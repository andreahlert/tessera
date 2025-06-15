//! `tesseractl` — the operator's command-line client for Tessera.
//!
//! Where the agent is the control plane's data-plane peer, `tesseractl` is its
//! human peer: it declares workloads, lists what the fleet is doing and tears
//! workloads down. Every subcommand is one HTTP call against the same API the
//! agent speaks; the CLI holds no state of its own.

mod client;

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use tessera_types::{CreateWorkloadRequest, NodeId, Workload, WorkloadId};

use crate::client::ControlClient;

/// Command-line arguments.
#[derive(Debug, Parser)]
#[command(name = "tesseractl", about = "Operate a Tessera control plane")]
struct Cli {
    /// Base URL of the control plane.
    #[arg(
        long,
        env = "TESSERA_CONTROL_URL",
        default_value = "http://127.0.0.1:7000"
    )]
    control_url: String,

    #[command(subcommand)]
    command: Command,
}

/// The subcommands `tesseractl` exposes.
#[derive(Debug, Subcommand)]
enum Command {
    /// Declare a workload from a JSON spec file.
    ///
    /// The file is a `CreateWorkloadRequest`: a `name` and a `spec`. The
    /// workload is created `Pending`; the reconciler is what places it.
    Apply {
        /// Path to the JSON workload definition.
        #[arg(long, short)]
        file: PathBuf,
    },
    /// List nodes or workloads.
    Get {
        /// What to list.
        kind: GetKind,
    },
    /// Show one node or workload in full, as JSON.
    Describe {
        /// Whether `id` names a node or a workload.
        kind: ItemKind,
        /// The id, in either the prefixed (`wl-…`) or bare-UUID form.
        id: String,
    },
    /// Remove a workload from the desired state.
    Delete {
        /// The workload id to delete.
        id: String,
    },
}

/// The resource kinds `get` can list.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum GetKind {
    Nodes,
    Workloads,
}

/// The resource kinds `describe` can address.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum ItemKind {
    Node,
    Workload,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let client = ControlClient::new(&cli.control_url);

    match cli.command {
        Command::Apply { file } => apply(&client, &file).await,
        Command::Get { kind } => get(&client, kind).await,
        Command::Describe { kind, id } => describe(&client, kind, &id).await,
        Command::Delete { id } => delete(&client, &id).await,
    }
}

/// Read a workload definition from `file` and create it.
async fn apply(client: &ControlClient, file: &PathBuf) -> Result<()> {
    let raw =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let req: CreateWorkloadRequest = serde_json::from_str(&raw)
        .with_context(|| format!("parsing {} as a workload definition", file.display()))?;
    let workload = client.create_workload(&req).await?;
    println!("created {} ({})", workload.id, workload.name);
    Ok(())
}

/// List nodes or workloads, one per line.
async fn get(client: &ControlClient, kind: GetKind) -> Result<()> {
    match kind {
        GetKind::Nodes => {
            let nodes = client.list_nodes().await?;
            if nodes.is_empty() {
                println!("no nodes registered");
            }
            for node in nodes {
                println!(
                    "{}  {:<10}  {:<9?}  {}",
                    node.id, node.name, node.state, node.address
                );
            }
        }
        GetKind::Workloads => {
            let workloads = client.list_workloads().await?;
            if workloads.is_empty() {
                println!("no workloads declared");
            }
            for wl in workloads {
                println!(
                    "{}  {:<12}  {:<12?}  {}",
                    wl.id,
                    wl.name,
                    wl.state,
                    placement(&wl)
                );
            }
        }
    }
    Ok(())
}

/// A short, human-readable placement note for a workload listing.
fn placement(wl: &Workload) -> String {
    match wl.assigned_node {
        Some(node) => node.to_string(),
        None => "<unplaced>".to_string(),
    }
}

/// Print one node or workload as pretty JSON.
async fn describe(client: &ControlClient, kind: ItemKind, id: &str) -> Result<()> {
    let json = match kind {
        ItemKind::Node => {
            let id: NodeId = id
                .parse()
                .map_err(|_| anyhow::anyhow!("malformed node id: {id}"))?;
            serde_json::to_string_pretty(&client.get_node(id).await?)?
        }
        ItemKind::Workload => {
            let id: WorkloadId = id
                .parse()
                .map_err(|_| anyhow::anyhow!("malformed workload id: {id}"))?;
            serde_json::to_string_pretty(&client.get_workload(id).await?)?
        }
    };
    println!("{json}");
    Ok(())
}

/// Delete a workload by id.
async fn delete(client: &ControlClient, id: &str) -> Result<()> {
    let id: WorkloadId = id
        .parse()
        .map_err(|_| anyhow::anyhow!("malformed workload id: {id}"))?;
    client.delete_workload(id).await?;
    println!("deleted {id}");
    Ok(())
}
