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

impl Default for WorkloadSpec {
    fn default() -> Self {
        Self {
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }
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

impl std::fmt::Display for WorkloadState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorkloadState::Pending => write!(f, "pending"),
            WorkloadState::Scheduled => write!(f, "scheduled"),
            WorkloadState::Provisioning => write!(f, "provisioning"),
            WorkloadState::Running => write!(f, "running"),
            WorkloadState::Stopping => write!(f, "stopping"),
            WorkloadState::Stopped => write!(f, "stopped"),
            WorkloadState::Failed => write!(f, "failed"),
        }
    }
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

    /// Move the workload to `to`, enforcing the state machine.
    ///
    /// This is the only sanctioned way to change `state`. It checks the edge,
    /// stamps `updated_at`, and keeps the placement invariants:
    ///
    /// * moving to `Scheduled` clears any prior `last_error` (a reschedule is
    ///   a fresh attempt);
    /// * leaving a placed state for `Pending` drops `assigned_node`.
    ///
    /// It does *not* set `assigned_node` on the way in; use [`Workload::schedule_on`]
    /// for that, so a placed state always has a node.
    pub fn transition_to(
        &mut self,
        to: WorkloadState,
        now: DateTime<Utc>,
    ) -> Result<(), crate::state::TransitionError> {
        self.state.check_transition(to)?;
        self.state = to;
        self.updated_at = now;
        if to == WorkloadState::Scheduled {
            self.last_error = None;
        }
        if to == WorkloadState::Pending {
            self.assigned_node = None;
        }
        Ok(())
    }

    /// Place the workload on `node` and move it to `Scheduled`.
    ///
    /// This is the entry edge into the placed states; binding the node and the
    /// transition together means a `Scheduled` workload always has an
    /// `assigned_node`.
    pub fn schedule_on(
        &mut self,
        node: NodeId,
        now: DateTime<Utc>,
    ) -> Result<(), crate::state::TransitionError> {
        self.transition_to(WorkloadState::Scheduled, now)?;
        self.assigned_node = Some(node);
        Ok(())
    }

    /// Move the workload to `Failed` and record why.
    pub fn fail(
        &mut self,
        reason: impl Into<String>,
        now: DateTime<Utc>,
    ) -> Result<(), crate::state::TransitionError> {
        self.transition_to(WorkloadState::Failed, now)?;
        self.last_error = Some(reason.into());
        Ok(())
    }

    /// Fail the workload because the node it ran on was lost, and unbind it
    /// from that node.
    ///
    /// Clearing `assigned_node` is what tells a node loss apart from an
    /// ordinary process failure: a `Failed` workload with no node is the
    /// reconciler's signal to place it again somewhere healthy, whereas a
    /// process that exited non-zero keeps its node and stays put.
    pub fn fail_node_lost(
        &mut self,
        reason: impl Into<String>,
        now: DateTime<Utc>,
    ) -> Result<(), crate::state::TransitionError> {
        self.fail(reason, now)?;
        self.assigned_node = None;
        Ok(())
    }

    /// Apply an agent's observation, advancing the workload toward `observed`.
    ///
    /// An agent reports the state it sees its local process in; it does not
    /// know, and should not need to know, which intermediate states the
    /// control plane still has the workload in. So a report of `Running` for a
    /// workload the control plane still has `Scheduled` walks the happy path
    /// (`Scheduled -> Provisioning -> Running`) one legal edge at a time.
    ///
    /// A report matching the current state is a no-op. A report of `Failed`
    /// fails the workload with `error`. A report that would move the workload
    /// *backward* along the lifecycle is rejected as a [`TransitionError`]: an
    /// observation never rewinds the desired state.
    pub fn report_observed(
        &mut self,
        observed: WorkloadState,
        error: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<(), crate::state::TransitionError> {
        if observed == self.state {
            return Ok(());
        }
        if observed == WorkloadState::Failed {
            return self.fail(error.unwrap_or_else(|| "workload failed".to_string()), now);
        }
        let position = |s| HAPPY_PATH.iter().position(|p| *p == s);
        match (position(self.state), position(observed)) {
            (Some(from), Some(to)) if to > from => {
                for &next in &HAPPY_PATH[from + 1..=to] {
                    self.transition_to(next, now)?;
                }
                Ok(())
            }
            _ => Err(crate::state::TransitionError {
                from: self.state,
                to: observed,
            }),
        }
    }
}

/// The workload lifecycle in order, the spine [`Workload::report_observed`]
/// walks. `Failed` is deliberately absent: it is reached by an edge from any
/// live state, not by walking the spine.
const HAPPY_PATH: [WorkloadState; 6] = [
    WorkloadState::Pending,
    WorkloadState::Scheduled,
    WorkloadState::Provisioning,
    WorkloadState::Running,
    WorkloadState::Stopping,
    WorkloadState::Stopped,
];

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
    fn display_formats_states_in_snake_case() {
        assert_eq!(WorkloadState::Pending.to_string(), "pending");
        assert_eq!(WorkloadState::Scheduled.to_string(), "scheduled");
        assert_eq!(WorkloadState::Provisioning.to_string(), "provisioning");
        assert_eq!(WorkloadState::Running.to_string(), "running");
        assert_eq!(WorkloadState::Stopping.to_string(), "stopping");
        assert_eq!(WorkloadState::Stopped.to_string(), "stopped");
        assert_eq!(WorkloadState::Failed.to_string(), "failed");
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
    fn default_spec_has_empty_command() {
        let spec = WorkloadSpec::default();
        assert!(spec.command.is_empty());
        assert!(spec.args.is_empty());
        assert!(spec.env.is_empty());
    }

    #[test]
    fn spec_builder_appends_args() {
        let spec = WorkloadSpec::command("echo").arg("hello").arg("world");
        assert_eq!(spec.args, ["hello", "world"]);
    }

    #[test]
    fn transition_to_enforces_the_state_machine() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        assert!(wl
            .transition_to(WorkloadState::Running, Utc::now())
            .is_err());
        assert_eq!(
            wl.state,
            WorkloadState::Pending,
            "rejected move leaves state intact"
        );
    }

    #[test]
    fn schedule_on_places_the_workload() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        let node = NodeId::new();
        wl.schedule_on(node, Utc::now()).unwrap();
        assert_eq!(wl.state, WorkloadState::Scheduled);
        assert_eq!(wl.assigned_node, Some(node));
    }

    #[test]
    fn fail_records_the_reason() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        wl.transition_to(WorkloadState::Provisioning, Utc::now())
            .unwrap();
        wl.fail("exec format error", Utc::now()).unwrap();
        assert_eq!(wl.state, WorkloadState::Failed);
        assert_eq!(wl.last_error.as_deref(), Some("exec format error"));
    }

    #[test]
    fn fail_node_lost_unbinds_the_node() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        wl.fail_node_lost("node offline", Utc::now()).unwrap();
        assert_eq!(wl.state, WorkloadState::Failed);
        assert!(wl.assigned_node.is_none(), "a lost node is unbound");
        assert_eq!(wl.last_error.as_deref(), Some("node offline"));
    }

    #[test]
    fn rescheduling_clears_the_prior_error() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        wl.transition_to(WorkloadState::Provisioning, Utc::now())
            .unwrap();
        wl.fail("node lost", Utc::now()).unwrap();
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        assert!(wl.last_error.is_none());
    }

    #[test]
    fn report_observed_walks_the_happy_path() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        // The agent sees a live process; the control plane still has Scheduled.
        wl.report_observed(WorkloadState::Running, None, Utc::now())
            .unwrap();
        assert_eq!(wl.state, WorkloadState::Running);
    }

    #[test]
    fn report_observed_matching_state_is_a_noop() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        wl.report_observed(WorkloadState::Scheduled, None, Utc::now())
            .unwrap();
        assert_eq!(wl.state, WorkloadState::Scheduled);
    }

    #[test]
    fn report_observed_failed_records_the_error() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        wl.transition_to(WorkloadState::Provisioning, Utc::now())
            .unwrap();
        wl.report_observed(WorkloadState::Failed, Some("exit 1".into()), Utc::now())
            .unwrap();
        assert_eq!(wl.state, WorkloadState::Failed);
        assert_eq!(wl.last_error.as_deref(), Some("exit 1"));
    }

    #[test]
    fn report_observed_never_rewinds() {
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
        wl.schedule_on(NodeId::new(), Utc::now()).unwrap();
        wl.transition_to(WorkloadState::Provisioning, Utc::now())
            .unwrap();
        wl.transition_to(WorkloadState::Running, Utc::now())
            .unwrap();
        assert!(wl
            .report_observed(WorkloadState::Scheduled, None, Utc::now())
            .is_err());
        assert_eq!(wl.state, WorkloadState::Running);
    }

    #[test]
    fn updated_at_advances_on_a_transition() {
        let t0 = Utc::now();
        let mut wl = Workload::new("web", WorkloadSpec::command("/bin/web"), t0);
        let t1 = t0 + chrono::Duration::seconds(5);
        wl.schedule_on(NodeId::new(), t1).unwrap();
        assert_eq!(wl.updated_at, t1);
        assert_eq!(wl.created_at, t0);
    }
}
