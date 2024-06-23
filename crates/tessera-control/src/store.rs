//! The control plane's state store.
//!
//! The store holds both the desired state (workloads an operator asked for)
//! and the observed state (nodes and what they report). It is reached through
//! the [`Store`] trait so the rest of the control plane does not care whether
//! that is an in-memory map or a SQLite database.
//!
//! This module starts with an in-memory implementation. A persistent SQLite
//! implementation arrives later behind the same trait.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Result;
use tessera_types::{Node, NodeId};

/// Persistence for the control plane.
///
/// Methods are synchronous: store operations are short and, for the SQLite
/// implementation, inherently blocking. Callers must not hold a returned value
/// across an `.await` in a way that pins a lock.
pub trait Store: Send + Sync + 'static {
    /// Every node the control plane knows about, oldest registration first.
    fn list_nodes(&self) -> Result<Vec<Node>>;

    /// One node by id, or `None` if it was never registered.
    fn get_node(&self, id: NodeId) -> Result<Option<Node>>;

    /// Insert a node, or replace it if its id already exists.
    fn upsert_node(&self, node: &Node) -> Result<()>;
}

/// An in-memory [`Store`]. State lives only as long as the process.
///
/// Useful for tests and for running the control plane without a database. It
/// is replaced by a SQLite-backed store for real use.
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn upsert_then_get_returns_the_node() {
        let store = MemoryStore::new();
        let node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
        store.upsert_node(&node).unwrap();
        assert_eq!(store.get_node(node.id).unwrap().as_ref(), Some(&node));
    }

    #[test]
    fn upsert_replaces_an_existing_node() {
        let store = MemoryStore::new();
        let mut node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
        store.upsert_node(&node).unwrap();
        node.address = "10.0.0.2:9100".into();
        store.upsert_node(&node).unwrap();
        assert_eq!(store.list_nodes().unwrap().len(), 1);
        assert_eq!(store.get_node(node.id).unwrap().unwrap().address, "10.0.0.2:9100");
    }

    #[test]
    fn get_node_is_none_for_an_unknown_id() {
        let store = MemoryStore::new();
        assert!(store.get_node(NodeId::new()).unwrap().is_none());
    }

    #[test]
    fn list_nodes_is_ordered_by_registration() {
        let store = MemoryStore::new();
        let t0 = Utc::now();
        let older = Node::register("a", "1", t0);
        let newer = Node::register("b", "2", t0 + chrono::Duration::seconds(10));
        store.upsert_node(&newer).unwrap();
        store.upsert_node(&older).unwrap();
        let listed = store.list_nodes().unwrap();
        assert_eq!(listed[0].id, older.id);
        assert_eq!(listed[1].id, newer.id);
    }
}
