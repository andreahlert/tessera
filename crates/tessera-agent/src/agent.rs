//! The agent's background loops.
//!
//! Once registered, the agent runs until killed. Its first job is to keep a
//! heartbeat going: a missed heartbeat is how the control plane learns a node
//! has died, so this loop is what keeps a healthy node from being mistaken for
//! a dead one.

use std::collections::HashSet;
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
///
/// After a failed heartbeat the next tick is delayed by an extra backoff
/// so the agent does not hammer an unreachable control plane.
pub async fn run_heartbeat(client: ControlClient, node_id: NodeId, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    let mut failures = 0u32;
    loop {
        ticker.tick().await;
        match client.heartbeat(node_id).await {
            Ok(()) => {
                failures = 0;
                tracing::debug!(node_id = %node_id, "heartbeat sent");
            }
            Err(error) => {
                failures += 1;
                let backoff = Duration::from_secs(2_u64.pow(failures.min(5)));
                tracing::warn!(
                    node_id = %node_id,
                    error = %error,
                    ?backoff,
                    "heartbeat failed, backing off"
                );
                tokio::time::sleep(backoff).await;
            }
        }
    }
}

/// Poll for assignments on `interval` and keep local processes in step.
///
/// Each pass fetches what the control plane has placed on this node, brings
/// the local executor in line (a placed workload that is not running gets
/// started, a `Stopping` one gets killed) and reports back what it observes.
/// A failed pass is logged and the loop continues.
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
///
/// The pass reaps exited processes first, so a workload whose process is gone
/// is reported and is not mistaken for one that still needs starting on the
/// same pass. It then walks the assignments, starting, stopping and reporting
/// as the placed state requires.
async fn sync_workloads(
    client: &ControlClient,
    executor: &Executor,
    node_id: NodeId,
) -> Result<()> {
    // Reap first: an exited process must not be seen as "running, restart it"
    // by the assignment loop below.
    let mut just_exited = HashSet::new();
    for exit in executor.reap() {
        just_exited.insert(exit.id);
        let (state, error) = if exit.success {
            (WorkloadState::Stopped, None)
        } else {
            (WorkloadState::Failed, Some(exit.failure_reason()))
        };
        report(client, exit.id, state, error).await;
    }

    let assignments = client.assignments(node_id).await?;
    for workload in &assignments {
        match workload.state {
            // Placed and meant to run: ensure a process exists, then report.
            WorkloadState::Scheduled | WorkloadState::Provisioning | WorkloadState::Running => {
                // A workload reaped this pass has just been reported terminal;
                // do not restart it from a now-stale assignment.
                if just_exited.contains(&workload.id) {
                    continue;
                }
                if executor.is_running(workload.id) {
                    // Process is up; pull the control plane forward to Running.
                    if workload.state != WorkloadState::Running {
                        report(client, workload.id, WorkloadState::Running, None).await;
                    }
                } else if let Err(error) = executor.start(workload) {
                    tracing::error!(
                        workload = %workload.id,
                        error = %error,
                        "failed to start workload"
                    );
                    report(
                        client,
                        workload.id,
                        WorkloadState::Failed,
                        Some(error.to_string()),
                    )
                    .await;
                }
            }
            // Meant to stop: kill the process and report it stopped. The kill
            // removes the child from the executor, so `reap` will not see it;
            // this report is the only signal the control plane gets.
            WorkloadState::Stopping => {
                executor.stop(workload.id)?;
                report(client, workload.id, WorkloadState::Stopped, None).await;
            }
            // Terminal or not yet placed here: nothing for the executor to do.
            WorkloadState::Pending | WorkloadState::Stopped | WorkloadState::Failed => {}
        }
    }
    Ok(())
}

/// Report an observed state, logging rather than failing the pass on error.
///
/// A status report is best-effort: if it does not land, the next pass
/// observes the same fact and reports it again, so a dropped report is
/// self-healing and must not take the sync loop down.
async fn report(
    client: &ControlClient,
    workload_id: tessera_types::WorkloadId,
    state: WorkloadState,
    error: Option<String>,
) {
    if let Err(error) = client.report_status(workload_id, state, error).await {
        tracing::warn!(
            workload = %workload_id,
            error = %error,
            "failed to report workload status"
        );
    }
}
