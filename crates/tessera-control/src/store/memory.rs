//! In-memory [`Store`] implementation.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Result;
use tessera_types::{Node, NodeId};

use super::Store;

/// An in-memory [`Store`]. State lives only as long as the process.
///
/// Useful for tests and for running the control plane without a database.
#[derive(Default)]
pub struct MemoryStore {
    nodes: Mutex<HashMap<NodeId, Node>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for MemoryStore {
    fn list_nodes(&self) -> Result<Vec<Node>> {
        let nodes = self.nodes.lock().expect("nodes mutex poisoned");
        let mut out: Vec<Node> = nodes.values().cloned().collect();
        out.sort_by_key(|n| n.registered_at);
        Ok(out)
    }

    fn get_node(&self, id: NodeId) -> Result<Option<Node>> {
        let nodes = self.nodes.lock().expect("nodes mutex poisoned");
        Ok(nodes.get(&id).cloned())
    }

    fn upsert_node(&self, node: &Node) -> Result<()> {
        let mut nodes = self.nodes.lock().expect("nodes mutex poisoned");
        nodes.insert(node.id, node.clone());
        Ok(())
    }
}
