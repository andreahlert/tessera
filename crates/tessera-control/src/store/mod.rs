//! The control plane's state store.
//!
//! The store holds both the desired state (workloads an operator asked for)
//! and the observed state (nodes and what they report). It is reached through
//! the [`Store`] trait so the rest of the control plane does not care whether
//! that is an in-memory map or a SQLite database.
//!
//! Two implementations live here:
//!
//! * [`MemoryStore`] — process-lifetime only, used by tests and for running
//!   without a database;
//! * [`SqliteStore`] — file-backed, what the binary uses in practice.
//!
//! Both pass the same behavioural test suite (see `shared_tests`).

mod memory;
mod sqlite;

#[cfg(test)]
mod shared_tests;

pub use memory::MemoryStore;
pub use sqlite::SqliteStore;

use anyhow::Result;
use tessera_types::{Node, NodeId, Workload, WorkloadId};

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

    /// Every workload, oldest creation first.
    fn list_workloads(&self) -> Result<Vec<Workload>>;

    /// One workload by id, or `None` if it does not exist.
    fn get_workload(&self, id: WorkloadId) -> Result<Option<Workload>>;

    /// Insert a workload, or replace it if its id already exists.
    fn upsert_workload(&self, workload: &Workload) -> Result<()>;

    /// Remove a workload. Returns whether a row was actually deleted.
    fn delete_workload(&self, id: WorkloadId) -> Result<bool>;
}
