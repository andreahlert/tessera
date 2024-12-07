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
//! This pass schedules `Pending` workloads. Detecting dead nodes and
//! rescheduling their workloads is layered on later, in the same style.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use tessera_types::{Node, NodeId, WorkloadState};

use crate::store::Store;

/// What one [`reconcile`] pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileOutcome {
    /// Pending workloads that were placed on a node this pass.
    pub scheduled: usize,
    /// Pending workloads left unplaced because no node could take them.
    pub unschedulable: usize,
}

impl ReconcileOutcome {
    /// Whether the pass changed anything.
    pub fn is_noop(&self) -> bool {
        self.scheduled == 0
    }
}

/// Run one reconciliation pass against `store`.
///
/// `now` is threaded in rather than read from the clock so tests are
/// deterministic and a pass has a single consistent timestamp.
pub fn reconcile(store: &dyn Store, now: DateTime<Utc>) -> Result<ReconcileOutcome> {
    let nodes = store.list_nodes()?;
    let schedulable: Vec<&Node> = nodes.iter().filter(|n| n.state.is_schedulable()).collect();

    let mut workloads = store.list_workloads()?;
    let mut load = current_load(&workloads);

    let mut outcome = ReconcileOutcome::default();
    for workload in &mut workloads {
        if workload.state != WorkloadState::Pending {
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
pub async fn run_loop(store: Arc<dyn Store>, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        ticker.tick().await;
        match reconcile(store.as_ref(), Utc::now()) {
            Ok(outcome) if outcome.is_noop() => {
                tracing::debug!("reconcile pass: converged")
            }
            Ok(outcome) => tracing::info!(
                scheduled = outcome.scheduled,
                unschedulable = outcome.unschedulable,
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
    use tessera_types::{Node, Workload, WorkloadSpec};

    fn pending(name: &str) -> Workload {
        Workload::new(name, WorkloadSpec::command("/bin/true"), Utc::now())
    }

    #[test]
    fn an_empty_store_reconciles_to_nothing() {
        let store = MemoryStore::new();
        assert!(reconcile(&store, Utc::now()).unwrap().is_noop());
    }

    #[test]
    fn a_pending_workload_is_scheduled_onto_an_online_node() {
        let store = MemoryStore::new();
        let node = Node::register("alpha", "1", Utc::now());
        store.upsert_node(&node).unwrap();
        let wl = pending("web");
        store.upsert_workload(&wl).unwrap();

        let outcome = reconcile(&store, Utc::now()).unwrap();
        assert_eq!(outcome.scheduled, 1);

        let placed = store.get_workload(wl.id).unwrap().unwrap();
        assert_eq!(placed.state, WorkloadState::Scheduled);
        assert_eq!(placed.assigned_node, Some(node.id));
    }

    #[test]
    fn a_pending_workload_with_no_node_is_unschedulable() {
        let store = MemoryStore::new();
        store.upsert_workload(&pending("web")).unwrap();
        let outcome = reconcile(&store, Utc::now()).unwrap();
        assert_eq!(outcome.scheduled, 0);
        assert_eq!(outcome.unschedulable, 1);
    }

    #[test]
    fn reconcile_is_idempotent() {
        let store = MemoryStore::new();
        store.upsert_node(&Node::register("alpha", "1", Utc::now())).unwrap();
        store.upsert_workload(&pending("web")).unwrap();

        assert_eq!(reconcile(&store, Utc::now()).unwrap().scheduled, 1);
        // Second pass: the gap is gone, so nothing happens.
        assert!(reconcile(&store, Utc::now()).unwrap().is_noop());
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

        reconcile(&store, Utc::now()).unwrap();

        let placed: Vec<_> = store.list_workloads().unwrap();
        let nodes: Vec<NodeId> = placed.iter().filter_map(|w| w.assigned_node).collect();
        assert_eq!(nodes.len(), 2);
        assert_ne!(nodes[0], nodes[1], "two workloads should land on two nodes");
    }
}
