//! In-memory [`Store`] implementation.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Result;
use tessera_types::{Node, NodeId, Workload, WorkloadId};

use super::Store;

/// An in-memory [`Store`]. State lives only as long as the process.
///
/// Useful for tests and for running the control plane without a database.
#[derive(Default)]
pub struct MemoryStore {
    nodes: Mutex<HashMap<NodeId, Node>>,
    workloads: Mutex<HashMap<WorkloadId, Workload>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for MemoryStore {
    #[tracing::instrument(level = "debug", skip(self))]
    fn list_nodes(&self) -> Result<Vec<Node>> {
        let nodes = self.nodes.lock().expect("nodes mutex poisoned");
        let mut out: Vec<Node> = nodes.values().cloned().collect();
        out.sort_by_key(|n| n.registered_at);
        Ok(out)
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn get_node(&self, id: NodeId) -> Result<Option<Node>> {
        let nodes = self.nodes.lock().expect("nodes mutex poisoned");
        Ok(nodes.get(&id).cloned())
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn upsert_node(&self, node: &Node) -> Result<()> {
        let mut nodes = self.nodes.lock().expect("nodes mutex poisoned");
        nodes.insert(node.id, node.clone());
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn list_workloads(&self) -> Result<Vec<Workload>> {
        let workloads = self.workloads.lock().expect("workloads mutex poisoned");
        let mut out: Vec<Workload> = workloads.values().cloned().collect();
        out.sort_by_key(|w| w.created_at);
        Ok(out)
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn get_workload(&self, id: WorkloadId) -> Result<Option<Workload>> {
        let workloads = self.workloads.lock().expect("workloads mutex poisoned");
        Ok(workloads.get(&id).cloned())
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn upsert_workload(&self, workload: &Workload) -> Result<()> {
        let mut workloads = self.workloads.lock().expect("workloads mutex poisoned");
        workloads.insert(workload.id, workload.clone());
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn delete_workload(&self, id: WorkloadId) -> Result<bool> {
        let mut workloads = self.workloads.lock().expect("workloads mutex poisoned");
        Ok(workloads.remove(&id).is_some())
    }
}
