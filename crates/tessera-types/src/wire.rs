//! Wire DTOs: request bodies shared across the API boundary.
//!
//! The control plane defines these as its HTTP request bodies; the agent and
//! the CLI send them. Keeping them in `tessera-types` means there is one
//! definition of each request, so a field added on the server is a field the
//! client crate sees too, instead of two structs that quietly drift apart.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::workload::WorkloadSpec;

/// Body of `POST /nodes`: what an agent supplies to register itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RegisterNodeRequest {
    /// Human-readable name, usually the hostname.
    pub name: String,
    /// Address the control plane can reach the agent on, `host:port`.
    pub address: String,
}

/// Body of `POST /workloads`: the desired workload an operator declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CreateWorkloadRequest {
    /// Human-readable name.
    pub name: String,
    /// What to run.
    pub spec: WorkloadSpec,
}
