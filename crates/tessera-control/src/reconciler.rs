//! The reconciliation loop.
//!
//! This is the core of the control plane. It does not issue imperative
//! commands. It reads the desired state (the workloads an operator declared)
//! and the observed state (the nodes and what they report), computes the gap,
//! and applies the actions that close it.
//!
//! [`reconcile`] is one pass. It is deliberately a plain function over a
//! [`Store`]: no async, no time except what is passed in. That is what makes
//! it testable without a server and safe to run on a timer and on demand.
//!
//! ## Idempotence
//!
//! Running [`reconcile`] twice with no change in between is required to be a
//! no-op on the second run. Every action it takes is conditioned on a gap that
//! the action itself closes, so a second pass finds no gap. The tests assert
//! this directly.
//!
//! A pass reclassifies node health from heartbeat age, schedules `Pending`
//! workloads, and evicts workloads off nodes that have gone offline so the
//! same pass can place them again on a healthy node.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use tessera_types::{HealthPolicy, Node, NodeId, NodeState, WorkloadState};

use crate::store::Store;

/// What one [`reconcile`] pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileOutcome {
    /// Pending workloads that were placed on a node this pass.
    pub scheduled: usize,
    /// Workloads left unplaced because no node could take them. Counts both
    /// never-placed `Pending` workloads and ones evicted with nowhere to go.
    pub unschedulable: usize,
    /// Nodes whose observed health changed this pass.
    pub reclassified: usize,
    /// Workloads failed off a node that went offline this pass.
    pub evicted: usize,
}

impl ReconcileOutcome {
    /// Whether the pass changed anything.
    ///
    /// `unschedulable` is not a change: it counts gaps the pass could not
    /// close, and the store is left exactly as it was found.
    pub fn is_noop(&self) -> bool {
        self.scheduled == 0 && self.reclassified == 0 && self.evicted == 0
    }
}

/// Run one reconciliation pass against `store`.
///
/// `now` is threaded in rather than read from the clock so tests are
/// deterministic and a pass has a single consistent timestamp. `policy` sets
/// the heartbeat-age thresholds used to reclassify node health.
pub fn reconcile(
    store: &dyn Store,
    policy: &HealthPolicy,
    now: DateTime<Utc>,
) -> Result<ReconcileOutcome> {
    let mut outcome = ReconcileOutcome::default();

    // Reclassify node health from heartbeat age first, so a node that has
    // just gone silent is not handed a workload later in the same pass.
    let mut nodes = store.list_nodes()?;
    for node in &mut nodes {
        let observed = node.classify(now, policy);
        if observed != node.state {
            tracing::info!(
                node = %node.id,
                from = ?node.state,
                to = ?observed,
                "node health changed"
            );
            node.state = observed;
            store.upsert_node(node)?;
            outcome.reclassified += 1;
        }
    }
    let schedulable: Vec<&Node> = nodes.iter().filter(|n| n.state.is_schedulable()).collect();
    let offline: HashSet<NodeId> = nodes
        .iter()
        .filter(|n| n.state == NodeState::Offline)
        .map(|n| n.id)
        .collect();

    let mut workloads = store.list_workloads()?;

    // Evict workloads off offline nodes: fail and unbind each one, so the
    // placement loop below treats it as work that needs a fresh home.
    for workload in &mut workloads {
        let on_offline_node = workload.state.is_placed()
            && workload
                .assigned_node
                .is_some_and(|node| offline.contains(&node));
        if on_offline_node {
            let node = workload.assigned_node.expect("placed workload has a node");
            workload.fail_node_lost(format!("node {node} went offline"), now)?;
            store.upsert_workload(workload)?;
            outcome.evicted += 1;
            tracing::warn!(
                workload = %workload.id,
                node = %node,
                "evicted workload from offline node"
            );
        }
    }

    let mut load = current_load(&workloads);

    for workload in &mut workloads {
        // Place never-scheduled workloads and ones evicted off a lost node.
        // A `Failed` workload still bound to its node is an ordinary process
        // failure and stays put; only an unbound one wants a fresh home.
        let needs_placement = workload.state == WorkloadState::Pending
            || (workload.state == WorkloadState::Failed && workload.assigned_node.is_none());
        if !needs_placement {
            continue;
        }
        match least_loaded(&schedulable, &load) {
            Some(node_id) => {
                workload.schedule_on(node_id, now)?;
                store.upsert_workload(workload)?;
                *load.entry(node_id).or_default() += 1;
                outcome.scheduled += 1;
                tracing::info!(
                    workload = %workload.id,
                    node = %node_id,
                    "scheduled workload"
                );
            }
            None => {
                outcome.unschedulable += 1;
                tracing::warn!(workload = %workload.id, "no schedulable node for workload");
            }
        }
    }
    Ok(outcome)
}

/// Run [`reconcile`] forever on a timer.
///
/// The loop owns its own `Arc` to the store, the same store the API handlers
/// write to, so an operator's `POST /workloads` is picked up on the next tick.
/// A failed pass is logged and the loop continues: one bad pass must not stop
/// the control plane from converging later.
pub async fn run_loop(store: Arc<dyn Store>, policy: HealthPolicy, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        ticker.tick().await;
        match reconcile(store.as_ref(), &policy, Utc::now()) {
            Ok(outcome) if outcome.is_noop() => {
                tracing::debug!("reconcile pass: converged")
            }
            Ok(outcome) => tracing::info!(
                scheduled = outcome.scheduled,
                unschedulable = outcome.unschedulable,
                reclassified = outcome.reclassified,
                evicted = outcome.evicted,
                "reconcile pass"
            ),
            Err(error) => tracing::error!(error = %error, "reconcile pass failed"),
        }
    }
}

/// Count, per node, the workloads currently placed on it.
fn current_load(workloads: &[tessera_types::Workload]) -> HashMap<NodeId, usize> {
    let mut load = HashMap::new();
    for workload in workloads {
        if let Some(node) = workload.assigned_node {
            if workload.state.is_placed() {
                *load.entry(node).or_default() += 1;
            }
        }
    }
    load
}

/// Pick the schedulable node carrying the fewest workloads.
///
/// `nodes` arrives ordered by registration, so ties resolve to the
/// longest-registered node and the choice is deterministic.
fn least_loaded(nodes: &[&Node], load: &HashMap<NodeId, usize>) -> Option<NodeId> {
    nodes
        .iter()
        .min_by_key(|node| load.get(&node.id).copied().unwrap_or(0))
        .map(|node| node.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemoryStore;
    use tessera_types::{Node, NodeState, Workload, WorkloadSpec};

    fn pending(name: &str) -> Workload {
        Workload::new(name, WorkloadSpec::command("/bin/true"), Utc::now())
    }

    #[test]
    fn an_empty_store_reconciles_to_nothing() {
        let store = MemoryStore::new();
        assert!(reconcile(&store, &HealthPolicy::default(), Utc::now())
            .unwrap()
            .is_noop());
    }

    #[test]
    fn a_pending_workload_is_scheduled_onto_an_online_node() {
        let store = MemoryStore::new();
        let node = Node::register("alpha", "1", Utc::now());
        store.upsert_node(&node).unwrap();
        let wl = pending("web");
        store.upsert_workload(&wl).unwrap();

        let outcome = reconcile(&store, &HealthPolicy::default(), Utc::now()).unwrap();
        assert_eq!(outcome.scheduled, 1);

        let placed = store.get_workload(wl.id).unwrap().unwrap();
        assert_eq!(placed.state, WorkloadState::Scheduled);
        assert_eq!(placed.assigned_node, Some(node.id));
    }

    #[test]
    fn a_pending_workload_with_no_node_is_unschedulable() {
        let store = MemoryStore::new();
        store.upsert_workload(&pending("web")).unwrap();
        let outcome = reconcile(&store, &HealthPolicy::default(), Utc::now()).unwrap();
        assert_eq!(outcome.scheduled, 0);
        assert_eq!(outcome.unschedulable, 1);
    }

    #[test]
    fn reconcile_is_idempotent() {
        let store = MemoryStore::new();
        store
            .upsert_node(&Node::register("alpha", "1", Utc::now()))
            .unwrap();
        store.upsert_workload(&pending("web")).unwrap();

        assert_eq!(
            reconcile(&store, &HealthPolicy::default(), Utc::now())
                .unwrap()
                .scheduled,
            1
        );
        // Second pass: the gap is gone, so nothing happens.
        assert!(reconcile(&store, &HealthPolicy::default(), Utc::now())
            .unwrap()
            .is_noop());
    }

    #[test]
    fn load_is_spread_across_nodes() {
        let store = MemoryStore::new();
        let a = Node::register("a", "1", Utc::now());
        let b = Node::register("b", "2", Utc::now() + chrono::Duration::seconds(1));
        store.upsert_node(&a).unwrap();
        store.upsert_node(&b).unwrap();
        store.upsert_workload(&pending("w1")).unwrap();
        store.upsert_workload(&pending("w2")).unwrap();

        reconcile(&store, &HealthPolicy::default(), Utc::now()).unwrap();

        let placed: Vec<_> = store.list_workloads().unwrap();
        let nodes: Vec<NodeId> = placed.iter().filter_map(|w| w.assigned_node).collect();
        assert_eq!(nodes.len(), 2);
        assert_ne!(nodes[0], nodes[1], "two workloads should land on two nodes");
    }

    #[test]
    fn a_silent_node_is_reclassified_offline() {
        let store = MemoryStore::new();
        let registered = Utc::now();
        let node = Node::register("alpha", "1", registered);
        store.upsert_node(&node).unwrap();

        // A pass run long after the last heartbeat sees the node as offline.
        let now = registered + Duration::from_secs(120);
        let outcome = reconcile(&store, &HealthPolicy::default(), now).unwrap();
        assert_eq!(outcome.reclassified, 1);
        assert!(!outcome.is_noop());

        let stored = store.get_node(node.id).unwrap().unwrap();
        assert_eq!(stored.state, NodeState::Offline);
    }

    /// A workload running on `node`, used to set up rescheduling tests.
    fn running_on(node: NodeId, t0: DateTime<Utc>) -> Workload {
        let mut wl = pending("web");
        wl.schedule_on(node, t0).unwrap();
        wl.transition_to(WorkloadState::Provisioning, t0).unwrap();
        wl.transition_to(WorkloadState::Running, t0).unwrap();
        wl
    }

    #[test]
    fn a_workload_is_rescheduled_off_an_offline_node() {
        let store = MemoryStore::new();
        let t0 = Utc::now();
        let now = t0 + Duration::from_secs(120);

        let dead = Node::register("dead", "1", t0);
        let mut healthy = Node::register("healthy", "2", t0);
        healthy.last_heartbeat = Some(now); // still beating, stays online
        store.upsert_node(&dead).unwrap();
        store.upsert_node(&healthy).unwrap();

        let wl = running_on(dead.id, t0);
        store.upsert_workload(&wl).unwrap();

        let outcome = reconcile(&store, &HealthPolicy::default(), now).unwrap();
        assert_eq!(outcome.evicted, 1);
        assert_eq!(outcome.scheduled, 1);

        let placed = store.get_workload(wl.id).unwrap().unwrap();
        assert_eq!(placed.state, WorkloadState::Scheduled);
        assert_eq!(placed.assigned_node, Some(healthy.id));

        // Second pass: the workload is settled on the healthy node.
        assert!(reconcile(&store, &HealthPolicy::default(), now)
            .unwrap()
            .is_noop());
    }

    #[test]
    fn a_process_failure_keeps_its_node_and_is_not_rescheduled() {
        let store = MemoryStore::new();
        let t0 = Utc::now();
        let node = Node::register("alpha", "1", t0);
        store.upsert_node(&node).unwrap();

        let mut wl = running_on(node.id, t0);
        wl.fail("exit 1", t0).unwrap(); // ordinary process failure
        store.upsert_workload(&wl).unwrap();

        let outcome = reconcile(&store, &HealthPolicy::default(), t0).unwrap();
        assert_eq!(outcome.evicted, 0);
        assert_eq!(outcome.scheduled, 0);

        let after = store.get_workload(wl.id).unwrap().unwrap();
        assert_eq!(after.state, WorkloadState::Failed);
        assert_eq!(
            after.assigned_node,
            Some(node.id),
            "process failure stays put"
        );
    }

    #[test]
    fn an_evicted_workload_with_no_healthy_node_is_unschedulable() {
        let store = MemoryStore::new();
        let t0 = Utc::now();
        let only = Node::register("only", "1", t0);
        store.upsert_node(&only).unwrap();
        store.upsert_workload(&running_on(only.id, t0)).unwrap();

        // The only node goes offline; the evicted workload has nowhere to go.
        let now = t0 + Duration::from_secs(120);
        let outcome = reconcile(&store, &HealthPolicy::default(), now).unwrap();
        assert_eq!(outcome.evicted, 1);
        assert_eq!(outcome.unschedulable, 1);
        assert_eq!(outcome.scheduled, 0);
    }

    #[test]
    fn a_pending_workload_is_not_placed_on_a_silent_node() {
        let store = MemoryStore::new();
        let registered = Utc::now();
        store
            .upsert_node(&Node::register("alpha", "1", registered))
            .unwrap();
        store.upsert_workload(&pending("web")).unwrap();

        // The node has gone offline; the workload has nowhere to go.
        let now = registered + Duration::from_secs(120);
        let outcome = reconcile(&store, &HealthPolicy::default(), now).unwrap();
        assert_eq!(outcome.scheduled, 0);
        assert_eq!(outcome.unschedulable, 1);
    }
}
