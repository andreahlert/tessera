//! The workload state machine.
//!
//! [`WorkloadState`] defines the *states*; this module defines the *edges*.
//! Every state change in Tessera goes through [`WorkloadState::can_transition_to`]
//! so that an illegal transition is a handled error rather than a corrupt
//! record.
//!
//! ## Why a runtime-checked table and not a typestate
//!
//! A true typestate encoding (one Rust type per state, transitions as methods
//! that consume `self`) would make illegal transitions fail to compile. It was
//! rejected here for one concrete reason: workloads cross process boundaries.
//! They are loaded from SQLite and decoded from JSON, where the state is data,
//! not a type. A typestate would force a `match` back into typed values at
//! every boundary, reintroducing exactly the runtime check it was meant to
//! remove. The table below is the single source of truth instead. See
//! `docs/rfd/0002-workload-state-machine.md`.
//!
//! ## The graph
//!
//! ```text
//! Pending ─▶ Scheduled ─▶ Provisioning ─▶ Running
//!                 │            │             │
//!                 ▼            ▼             ▼
//!              Stopping ◀──── Failed ──▶ Scheduled   (reschedule)
//!                 │            ▲
//!                 ▼            │
//!              Stopped      (from Running/Provisioning/Stopping)
//! ```

use serde::{Deserialize, Serialize};

use crate::workload::WorkloadState;

/// An attempted transition that the state machine does not permit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("illegal workload transition: {from:?} -> {to:?}")]
pub struct TransitionError {
    /// State the workload was in.
    pub from: WorkloadState,
    /// State the caller tried to move it to.
    pub to: WorkloadState,
}

impl WorkloadState {
    /// The states reachable in one step from `self`.
    ///
    /// This slice is the authoritative transition table. A self-transition is
    /// never listed: re-applying the current state is handled by the caller as
    /// a no-op, not as an edge.
    pub fn valid_transitions(self) -> &'static [WorkloadState] {
        use WorkloadState::*;
        match self {
            // Accepted, waiting for the reconciler to place it.
            Pending => &[Scheduled],
            // Placed; the agent may pick it up, or the node may die first.
            Scheduled => &[Provisioning, Stopping, Failed],
            // The agent is starting the process.
            Provisioning => &[Running, Stopping, Failed],
            // Live; it may be asked to stop or it may crash.
            Running => &[Stopping, Failed],
            // Terminating; it stops cleanly or fails to.
            Stopping => &[Stopped, Failed],
            // Failed workloads are rescheduled (-> Scheduled) or torn down.
            Failed => &[Scheduled, Stopping, Stopped],
            // Terminal.
            Stopped => &[],
        }
    }

    /// Whether `self -> to` is a legal edge.
    pub fn can_transition_to(self, to: WorkloadState) -> bool {
        self.valid_transitions().contains(&to)
    }

    /// Check a transition, returning a [`TransitionError`] if it is illegal.
    pub fn check_transition(self, to: WorkloadState) -> Result<(), TransitionError> {
        if self.can_transition_to(to) {
            Ok(())
        } else {
            Err(TransitionError { from: self, to })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WorkloadState::*;

    #[test]
    fn the_happy_path_is_legal() {
        for (from, to) in [
            (Pending, Scheduled),
            (Scheduled, Provisioning),
            (Provisioning, Running),
            (Running, Stopping),
            (Stopping, Stopped),
        ] {
            assert!(from.can_transition_to(to), "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn a_failed_workload_can_be_rescheduled() {
        assert!(Failed.can_transition_to(Scheduled));
    }

    #[test]
    fn stopped_is_a_dead_end() {
        assert!(Stopped.valid_transitions().is_empty());
        for to in [Pending, Scheduled, Running, Failed] {
            assert!(!Stopped.can_transition_to(to));
        }
    }

    #[test]
    fn skipping_states_is_illegal() {
        assert!(!Pending.can_transition_to(Running));
        assert!(!Scheduled.can_transition_to(Running));
        assert!(!Pending.can_transition_to(Provisioning));
    }

    #[test]
    fn self_transitions_are_not_edges() {
        for s in [
            Pending,
            Scheduled,
            Provisioning,
            Running,
            Stopping,
            Failed,
            Stopped,
        ] {
            assert!(!s.can_transition_to(s), "{s:?} should not list itself");
        }
    }

    #[test]
    fn check_transition_reports_the_offending_pair() {
        let err = Pending.check_transition(Running).unwrap_err();
        assert_eq!(err.from, Pending);
        assert_eq!(err.to, Running);
    }
}
