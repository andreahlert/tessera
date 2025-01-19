//! The agent's background loops.
//!
//! Once registered, the agent runs until killed. Its first job is to keep a
//! heartbeat going: a missed heartbeat is how the control plane learns a node
//! has died, so this loop is what keeps a healthy node from being mistaken for
//! a dead one.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tessera_types::{NodeId, WorkloadState};

use crate::client::ControlClient;
use crate::executor::Executor;

/// Heartbeat forever on `interval`.
///
/// A failed heartbeat is logged and the loop continues: a transient network
/// blip should not take the agent down. If the control plane stays
/// unreachable, it will mark the node offline on its own; the agent's job is
/// only to keep trying.
pub async fn run_heartbeat(client: ControlClient, node_id: NodeId, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        ticker.tick().await;
        match client.heartbeat(node_id).await {
            Ok(()) => tracing::debug!(node_id = %node_id, "heartbeat sent"),
            Err(error) => {
                tracing::warn!(node_id = %node_id, error = %error, "heartbeat failed")
            }
        }
    }
}

/// Poll for assignments on `interval` and keep local processes in step.
///
/// Each pass fetches what the control plane has placed on this node and brings
/// the local executor in line: a placed workload that is not running gets
/// started, a `Stopping` one gets killed. A failed pass is logged and the loop
/// continues.
pub async fn run_workload_loop(
    client: ControlClient,
    executor: Arc<Executor>,
    node_id: NodeId,
    interval: Duration,
) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        ticker.tick().await;
        if let Err(error) = sync_workloads(&client, &executor, node_id).await {
            tracing::warn!(node_id = %node_id, error = %error, "workload sync failed");
        }
    }
}

/// One assignment-sync pass.
async fn sync_workloads(
    client: &ControlClient,
    executor: &Executor,
    node_id: NodeId,
) -> Result<()> {
    let assignments = client.assignments(node_id).await?;
    for workload in &assignments {
        match workload.state {
            // Placed and meant to run: ensure a process exists.
            WorkloadState::Scheduled
            | WorkloadState::Provisioning
            | WorkloadState::Running => {
                if !executor.is_running(workload.id) {
                    if let Err(error) = executor.start(workload) {
                        tracing::error!(
                            workload = %workload.id,
                            error = %error,
                            "failed to start workload"
                        );
                    }
                }
            }
            // Meant to stop: kill the process.
            WorkloadState::Stopping => {
                executor.stop(workload.id)?;
            }
            // Terminal or not yet placed here: nothing for the executor to do.
            WorkloadState::Pending | WorkloadState::Stopped | WorkloadState::Failed => {}
        }
    }
    Ok(())
}
