//! Node types.
//!
//! A node is one machine in the fleet that can run workloads. The control
//! plane tracks every node it knows about; the agent on that machine keeps the
//! record alive through heartbeats.

use std::time::Duration;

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

/// Thresholds the control plane uses to classify a node's health from how
/// long it has been since the last heartbeat.
///
/// A node silent longer than `unhealthy_after` is `Unhealthy`; longer than
/// `offline_after` it is `Offline`. The two are kept separate so a brief
/// silence does not cost a node its workloads: `Unhealthy` is a grace window,
/// `Offline` is the verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthPolicy {
    /// Silence past this point downgrades a node to `Unhealthy`.
    pub unhealthy_after: Duration,
    /// Silence past this point downgrades a node to `Offline`.
    pub offline_after: Duration,
}

impl Default for HealthPolicy {
    /// A grace window of 15s before `Unhealthy`, 45s before `Offline`.
    ///
    /// The defaults assume an agent heartbeat interval of a few seconds, so
    /// `Unhealthy` tolerates a handful of missed beats and `Offline` is only
    /// reached after a sustained outage.
    fn default() -> Self {
        Self {
            unhealthy_after: Duration::from_secs(15),
            offline_after: Duration::from_secs(45),
        }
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
    pub fn register(
        name: impl Into<String>,
        address: impl Into<String>,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id: NodeId::new(),
            name: name.into(),
            address: address.into(),
            state: NodeState::Online,
            registered_at: now,
            last_heartbeat: Some(now),
        }
    }

    /// Classify this node's health from how long it has been silent.
    ///
    /// The age is measured from the last heartbeat, falling back to the
    /// registration time for a node that has never beaten. A timestamp in the
    /// future (clock skew between control plane and agent) is read as a node
    /// that has just reported, so skew never costs a node its workloads.
    pub fn classify(&self, now: DateTime<Utc>, policy: &HealthPolicy) -> NodeState {
        let last_seen = self.last_heartbeat.unwrap_or(self.registered_at);
        let age = match now.signed_duration_since(last_seen).to_std() {
            Ok(age) => age,
            Err(_) => return NodeState::Online,
        };
        if age >= policy.offline_after {
            NodeState::Offline
        } else if age >= policy.unhealthy_after {
            NodeState::Unhealthy
        } else {
            NodeState::Online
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

    #[test]
    fn classify_crosses_the_thresholds_as_silence_grows() {
        let policy = HealthPolicy::default();
        let registered = Utc::now();
        let node = Node::register("alpha", "10.0.0.1:9100", registered);

        // Fresh heartbeat: online.
        assert_eq!(node.classify(registered, &policy), NodeState::Online);
        // Within the grace window: still online.
        assert_eq!(
            node.classify(registered + Duration::from_secs(14), &policy),
            NodeState::Online
        );
        // Past `unhealthy_after`: unhealthy.
        assert_eq!(
            node.classify(registered + Duration::from_secs(15), &policy),
            NodeState::Unhealthy
        );
        // Past `offline_after`: offline.
        assert_eq!(
            node.classify(registered + Duration::from_secs(45), &policy),
            NodeState::Offline
        );
    }

    #[test]
    fn classify_measures_from_the_last_heartbeat_not_registration() {
        let policy = HealthPolicy::default();
        let registered = Utc::now();
        let mut node = Node::register("alpha", "10.0.0.1:9100", registered);
        // A node registered long ago but beating recently stays online.
        let now = registered + Duration::from_secs(600);
        node.last_heartbeat = Some(now);
        assert_eq!(node.classify(now, &policy), NodeState::Online);
    }

    #[test]
    fn classify_reads_a_future_timestamp_as_just_seen() {
        let policy = HealthPolicy::default();
        let registered = Utc::now();
        let node = Node::register("alpha", "10.0.0.1:9100", registered);
        // Clock skew: the heartbeat is stamped after `now`. Treated as online.
        let now = registered - Duration::from_secs(30);
        assert_eq!(node.classify(now, &policy), NodeState::Online);
    }
}
