//! Workload types.
//!
//! A workload is one unit of work the fleet should run: a command, its
//! arguments and environment. The control plane stores the *desired* set of
//! workloads; the reconciler drives each one toward `Running` on some node.
//!
//! The lifecycle itself ([`WorkloadState`] transitions) lives in
//! [`crate::state`]; this module only defines the data.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{NodeId, WorkloadId};

/// What to run for a workload.
///
/// Deliberately minimal: a command line and an environment. A real system
/// would carry an image reference, resource limits and mounts; keeping the
/// spec small keeps the agent's executor honest and testable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkloadSpec {
    /// Executable to run.
    pub command: String,
    /// Arguments passed to the command.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra environment variables for the process.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl WorkloadSpec {
    /// A spec that runs `command` with no arguments and no extra environment.
    pub fn command(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    /// Builder-style: append an argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }
}

/// Lifecycle state of a workload.
///
/// The legal transitions between these variants are enforced in
/// [`crate::state`]. The variants are ordered roughly by lifecycle progress so
/// derived `Ord` is meaningful for display only, not for transition logic.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadState {
    /// Accepted by the control plane, not yet placed on a node.
    Pending,
    /// Assigned to a node by the reconciler, not yet picked up by its agent.
    Scheduled,
    /// The agent has accepted the assignment and is starting the process.
    Provisioning,
    /// The process is running.
    Running,
    /// A stop was requested; the agent is terminating the process.
    Stopping,
    /// The process has exited cleanly or was stopped. Terminal.
    Stopped,
    /// The workload could not run, or its process exited non-zero.
    Failed,
}

impl WorkloadState {
    /// Whether no further transition is possible from this state.
    pub fn is_terminal(&self) -> bool {
        matches!(self, WorkloadState::Stopped)
    }

    /// Whether the workload is placed on a node (`assigned_node` should be set).
    pub fn is_placed(&self) -> bool {
        matches!(
            self,
            WorkloadState::Scheduled
                | WorkloadState::Provisioning
                | WorkloadState::Running
                | WorkloadState::Stopping
        )
    }
}

/// A workload tracked by the control plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Workload {
    /// Stable identifier, assigned at creation.
    pub id: WorkloadId,
    /// Human-readable name.
    pub name: String,
    /// What to run.
    pub spec: WorkloadSpec,
    /// Current lifecycle state.
    pub state: WorkloadState,
    /// Node the workload is placed on, once scheduled.
    pub assigned_node: Option<NodeId>,
    /// Most recent failure message, cleared when the workload is rescheduled.
    pub last_error: Option<String>,
    /// When the workload was created.
    pub created_at: DateTime<Utc>,
    /// When the workload last changed state.
    pub updated_at: DateTime<Utc>,
}

impl Workload {
    /// Create a workload in `Pending`, unplaced.
    pub fn new(name: impl Into<String>, spec: WorkloadSpec, now: DateTime<Utc>) -> Self {
        Self {
            id: WorkloadId::new(),
            name: name.into(),
            spec,
            state: WorkloadState::Pending,
            assigned_node: None,
            last_error: None,
            created_at: now,
            updated_at: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_workload_is_pending_and_unplaced() {
        let wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        assert_eq!(wl.state, WorkloadState::Pending);
        assert!(wl.assigned_node.is_none());
        assert!(!wl.state.is_placed());
    }

    #[test]
    fn only_stopped_is_terminal() {
        assert!(WorkloadState::Stopped.is_terminal());
        for s in [
            WorkloadState::Pending,
            WorkloadState::Running,
            WorkloadState::Failed,
        ] {
            assert!(!s.is_terminal());
        }
    }

    #[test]
    fn spec_builder_appends_args() {
        let spec = WorkloadSpec::command("echo").arg("hello").arg("world");
        assert_eq!(spec.args, ["hello", "world"]);
    }
}
