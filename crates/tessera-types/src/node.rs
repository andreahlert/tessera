//! Node types.
//!
//! A node is one machine in the fleet that can run workloads. The control
//! plane tracks every node it knows about; the agent on that machine keeps the
//! record alive through heartbeats.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::NodeId;

/// Health of a node as seen by the control plane.
///
/// This is an *observed* value: it is derived from how recently the agent last
/// reported in, never set directly by an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    /// Heartbeats are arriving on time. The node can take workloads.
    Online,
    /// A heartbeat has been missed but the node is not yet written off.
    /// Workloads stay assigned; the reconciler waits before acting.
    Unhealthy,
    /// The node has been silent past the offline threshold. The reconciler
    /// treats its workloads as lost and reschedules them elsewhere.
    Offline,
}

impl NodeState {
    /// Whether a node in this state is eligible to receive new workloads.
    pub fn is_schedulable(&self) -> bool {
        matches!(self, NodeState::Online)
    }
}

/// A node registered with the control plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    /// Stable identifier, assigned by the control plane at registration.
    pub id: NodeId,
    /// Human-readable name, supplied by the agent (often the hostname).
    pub name: String,
    /// Address the control plane can reach the agent on, `host:port`.
    pub address: String,
    /// Current observed health.
    pub state: NodeState,
    /// When the control plane first registered this node.
    pub registered_at: DateTime<Utc>,
    /// When the most recent heartbeat arrived, if any.
    pub last_heartbeat: Option<DateTime<Utc>>,
}

impl Node {
    /// Create a freshly registered node. It starts `Online` with the
    /// registration counting as its first heartbeat.
    pub fn register(name: impl Into<String>, address: impl Into<String>, now: DateTime<Utc>) -> Self {
        Self {
            id: NodeId::new(),
            name: name.into(),
            address: address.into(),
            state: NodeState::Online,
            registered_at: now,
            last_heartbeat: Some(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registered_node_is_online_and_schedulable() {
        let node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
        assert_eq!(node.state, NodeState::Online);
        assert!(node.state.is_schedulable());
        assert_eq!(node.last_heartbeat, Some(node.registered_at));
    }

    #[test]
    fn only_online_nodes_are_schedulable() {
        assert!(NodeState::Online.is_schedulable());
        assert!(!NodeState::Unhealthy.is_schedulable());
        assert!(!NodeState::Offline.is_schedulable());
    }
}
