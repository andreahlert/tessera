//! Running workloads on a node.
//!
//! The [`Executor`] is the agent's data plane. It comes in two forms behind
//! one enum:
//!
//! * [`ProcessExecutor`] is the real one: it turns a [`WorkloadSpec`] into a
//!   child process, tracks the live processes by [`WorkloadId`], reaps the
//!   ones that exit and kills the ones asked to stop.
//! * [`SimulatedExecutor`] is a fake for demos and tests: a workload it is
//!   asked to start is simply "running" until stopped, with no real process.
//!
//! Either way the executor knows nothing about the control plane or the
//! workload state machine: it starts, stops and reports raw facts. The agent
//! loop maps those facts onto the workload lifecycle.
//!
//! The enum is dispatch by hand rather than a trait object: the surface is
//! four methods, and a flat enum keeps the two implementations side by side
//! and the call sites monomorphic.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Mutex;

use anyhow::{Context, Result};
use tessera_types::{Workload, WorkloadId, WorkloadSpec};
use tokio::process::{Child, Command};

/// One process that has exited, as observed by [`Executor::reap`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitReport {
    /// Which workload exited.
    pub id: WorkloadId,
    /// Whether the process exited successfully (status code 0).
    pub success: bool,
    /// The exit code, if the process returned one (absent if signalled).
    pub code: Option<i32>,
}

impl ExitReport {
    /// A human-readable reason, suitable for a workload's `last_error`.
    pub fn failure_reason(&self) -> String {
        match self.code {
            Some(code) => format!("process exited with status {code}"),
            None => "process terminated by signal".to_string(),
        }
    }
}

/// The agent's executor: either the real process runner or the simulated one.
pub enum Executor {
    /// Runs workloads as real child processes.
    Process(ProcessExecutor),
    /// Pretends to run workloads, for demos and tests.
    Simulated(SimulatedExecutor),
}

impl Executor {
    /// A real executor that spawns child processes.
    pub fn process() -> Self {
        Executor::Process(ProcessExecutor::new())
    }

    /// A simulated executor that runs nothing.
    pub fn simulated() -> Self {
        Executor::Simulated(SimulatedExecutor::new())
    }

    /// Start `workload`. Idempotent: a repeated start does nothing.
    pub fn start(&self, workload: &Workload) -> Result<()> {
        match self {
            Executor::Process(e) => e.start(workload),
            Executor::Simulated(e) => e.start(workload),
        }
    }

    /// Stop the workload for `id`. Idempotent: stopping an unknown one is ok.
    pub fn stop(&self, id: WorkloadId) -> Result<()> {
        match self {
            Executor::Process(e) => e.stop(id),
            Executor::Simulated(e) => e.stop(id),
        }
    }

    /// Whether a workload is currently tracked as running.
    pub fn is_running(&self, id: WorkloadId) -> bool {
        match self {
            Executor::Process(e) => e.is_running(id),
            Executor::Simulated(e) => e.is_running(id),
        }
    }

    /// Collect every workload whose process has exited since the last call.
    pub fn reap(&self) -> Vec<ExitReport> {
        match self {
            Executor::Process(e) => e.reap(),
            Executor::Simulated(e) => e.reap(),
        }
    }
}

/// Tracks the workloads running as child processes on this node.
#[derive(Default)]
pub struct ProcessExecutor {
    running: Mutex<HashMap<WorkloadId, Child>>,
}

impl ProcessExecutor {
    /// An executor with nothing running.
    pub fn new() -> Self {
        Self::default()
    }

    /// Start `workload` as a local process.
    ///
    /// Idempotent: if the workload is already running, this does nothing and
    /// succeeds, so a repeated assignment does not spawn a duplicate process.
    pub fn start(&self, workload: &Workload) -> Result<()> {
        let mut running = self.running.lock().expect("executor mutex poisoned");
        if running.contains_key(&workload.id) {
            tracing::debug!(workload = %workload.id, "workload already running, skipping start");
            return Ok(());
        }
        let child = spawn(&workload.spec).with_context(|| {
            format!(
                "failed to spawn workload {} (command: {})",
                workload.id, workload.spec.command
            )
        })?;
        running.insert(workload.id, child);
        tracing::info!(workload = %workload.id, command = %workload.spec.command, "started workload");
        Ok(())
    }

    /// Kill the process for `id`, if one is running.
    ///
    /// Idempotent: stopping an unknown or already-stopped workload succeeds.
    pub fn stop(&self, id: WorkloadId) -> Result<()> {
        let mut running = self.running.lock().expect("executor mutex poisoned");
        if let Some(mut child) = running.remove(&id) {
            child
                .start_kill()
                .with_context(|| format!("failed to kill workload {id}"))?;
            tracing::info!(workload = %id, "stopped workload");
        }
        Ok(())
    }

    /// Whether a process is currently tracked for `id`.
    pub fn is_running(&self, id: WorkloadId) -> bool {
        self.running
            .lock()
            .expect("executor mutex poisoned")
            .contains_key(&id)
    }

    /// Collect every workload whose process has exited since the last call.
    ///
    /// Exited processes are dropped from the tracking map, so a workload is
    /// reported at most once.
    pub fn reap(&self) -> Vec<ExitReport> {
        let mut running = self.running.lock().expect("executor mutex poisoned");
        let ids: Vec<WorkloadId> = running.keys().copied().collect();
        let mut exited = Vec::new();
        for id in ids {
            let status = running
                .get_mut(&id)
                .expect("id came from this map")
                .try_wait();
            if let Ok(Some(status)) = status {
                running.remove(&id);
                exited.push(ExitReport {
                    id,
                    success: status.success(),
                    code: status.code(),
                });
            }
        }
        exited
    }
}

/// A fake executor that runs no processes.
///
/// A workload it is asked to start is "running" from that moment until it is
/// stopped: there is no process, so it never exits on its own and [`reap`]
/// always comes back empty. That is enough to drive a workload all the way to
/// `Running` and, on a stop, to `Stopped`, which is what a demo or an
/// integration test wants without depending on real binaries on the host.
///
/// [`reap`]: SimulatedExecutor::reap
#[derive(Default)]
pub struct SimulatedExecutor {
    running: Mutex<HashSet<WorkloadId>>,
}

impl SimulatedExecutor {
    /// An executor with nothing running.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark `workload` as running. Idempotent.
    pub fn start(&self, workload: &Workload) -> Result<()> {
        self.running
            .lock()
            .expect("executor mutex poisoned")
            .insert(workload.id);
        Ok(())
    }

    /// Mark the workload for `id` as no longer running. Idempotent.
    pub fn stop(&self, id: WorkloadId) -> Result<()> {
        self.running
            .lock()
            .expect("executor mutex poisoned")
            .remove(&id);
        Ok(())
    }

    /// Whether `id` is currently marked running.
    pub fn is_running(&self, id: WorkloadId) -> bool {
        self.running
            .lock()
            .expect("executor mutex poisoned")
            .contains(&id)
    }

    /// Always empty: a simulated workload never exits on its own.
    pub fn reap(&self) -> Vec<ExitReport> {
        Vec::new()
    }
}

/// Spawn a child process for `spec`.
fn spawn(spec: &WorkloadSpec) -> Result<Child> {
    let mut command = Command::new(&spec.command);
    command
        .args(&spec.args)
        .stdin(Stdio::null())
        // If the agent dies, its workloads should not outlive it as orphans.
        .kill_on_drop(true);
    for (key, value) in &spec.env {
        command.env(key, value);
    }
    command
        .spawn()
        .with_context(|| format!("spawning {:?}", spec.command))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn workload(spec: WorkloadSpec) -> Workload {
        Workload::new("t", spec, Utc::now())
    }

    #[tokio::test]
    async fn a_successful_process_is_reaped_as_success() {
        let exec = ProcessExecutor::new();
        let wl = workload(WorkloadSpec::command("/bin/true"));
        exec.start(&wl).unwrap();
        let report = wait_for_exit(&exec).await;
        assert_eq!(report.id, wl.id);
        assert!(report.success);
    }

    #[tokio::test]
    async fn a_failing_process_is_reaped_as_failure() {
        let exec = ProcessExecutor::new();
        let wl = workload(WorkloadSpec::command("/bin/sh").arg("-c").arg("exit 3"));
        exec.start(&wl).unwrap();
        let report = wait_for_exit(&exec).await;
        assert!(!report.success);
        assert_eq!(report.code, Some(3));
    }

    #[tokio::test]
    async fn start_is_idempotent() {
        let exec = ProcessExecutor::new();
        let wl = workload(WorkloadSpec::command("/bin/sleep").arg("30"));
        exec.start(&wl).unwrap();
        exec.start(&wl).unwrap();
        assert!(exec.is_running(wl.id));
        exec.stop(wl.id).unwrap();
    }

    #[tokio::test]
    async fn stop_kills_a_long_running_process() {
        let exec = ProcessExecutor::new();
        let wl = workload(WorkloadSpec::command("/bin/sleep").arg("60"));
        exec.start(&wl).unwrap();
        assert!(exec.is_running(wl.id));
        exec.stop(wl.id).unwrap();
        assert!(!exec.is_running(wl.id));
    }

    #[tokio::test]
    async fn stopping_an_unknown_workload_is_ok() {
        let exec = ProcessExecutor::new();
        exec.stop(WorkloadId::new()).unwrap();
    }

    #[test]
    fn a_simulated_workload_runs_until_stopped() {
        // The simulated executor is what drives a workload Scheduled -> Running
        // (start makes it `is_running`, which the agent loop reports forward)
        // and Stopping -> Stopped (stop clears it), with no real process.
        let exec = Executor::simulated();
        let wl = workload(WorkloadSpec::command("does-not-exist"));

        assert!(!exec.is_running(wl.id));
        exec.start(&wl).unwrap();
        assert!(exec.is_running(wl.id));
        // No process means nothing ever exits on its own.
        assert!(exec.reap().is_empty());
        assert!(exec.is_running(wl.id));

        exec.stop(wl.id).unwrap();
        assert!(!exec.is_running(wl.id));
    }

    #[test]
    fn a_simulated_executor_start_and_stop_are_idempotent() {
        let exec = Executor::simulated();
        let wl = workload(WorkloadSpec::command("noop"));
        exec.start(&wl).unwrap();
        exec.start(&wl).unwrap();
        assert!(exec.is_running(wl.id));
        exec.stop(wl.id).unwrap();
        exec.stop(wl.id).unwrap();
        assert!(!exec.is_running(wl.id));
    }

    /// Poll `reap` until exactly one process has exited.
    async fn wait_for_exit(exec: &ProcessExecutor) -> ExitReport {
        for _ in 0..100 {
            if let Some(report) = exec.reap().into_iter().next() {
                return report;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("process did not exit in time");
    }
}
