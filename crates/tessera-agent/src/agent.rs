//! The agent's background loops.
//!
//! Once registered, the agent runs until killed. Its first job is to keep a
//! heartbeat going: a missed heartbeat is how the control plane learns a node
//! has died, so this loop is what keeps a healthy node from being mistaken for
//! a dead one.

use std::time::Duration;

use tessera_types::NodeId;

use crate::client::ControlClient;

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
