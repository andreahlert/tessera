//! Shared types for Tessera.
//!
//! This crate is the vocabulary the control plane, the agent and the CLI all
//! speak. It deliberately holds no I/O and no async: it is the place where the
//! domain model lives and where the workload state machine is enforced.

pub mod ids;
pub mod node;
pub mod state;
pub mod wire;
pub mod workload;

pub use ids::{NodeId, WorkloadId};
pub use node::{HealthPolicy, Node, NodeState};
pub use state::TransitionError;
pub use wire::{CreateWorkloadRequest, RegisterNodeRequest, WorkloadStatusReport};
pub use workload::{Workload, WorkloadSpec, WorkloadState};
