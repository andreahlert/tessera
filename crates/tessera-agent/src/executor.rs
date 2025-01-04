//! Running workloads as local processes.
//!
//! The [`Executor`] is the agent's data plane. It turns a [`WorkloadSpec`]
//! into a child process, tracks the live processes by [`WorkloadId`], reaps
//! the ones that exit and kills the ones that are asked to stop.
//!
//! It deliberately knows nothing about the control plane or workload state: it
//! starts, stops and reports raw process facts. The agent loop is what maps
//! those facts onto the workload state machine.

use std::collections::HashMap;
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

/// Tracks the workloads running as child processes on this node.
#[derive(Default)]
pub struct Executor {
    running: Mutex<HashMap<WorkloadId, Child>>,
}

impl Executor {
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
            return Ok(());
        }
        let child = spawn(&workload.spec)
            .with_context(|| format!("starting workload {}", workload.id))?;
        running.insert(workload.id, child);
        Ok(())
    }

    /// Kill the process for `id`, if one is running.
    ///
    /// Idempotent: stopping an unknown or already-stopped workload succeeds.
    pub fn stop(&self, id: WorkloadId) -> Result<()> {
        let mut running = self.running.lock().expect("executor mutex poisoned");
        if let Some(mut child) = running.remove(&id) {
            child.start_kill().context("killing workload process")?;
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
        let exec = Executor::new();
        let wl = workload(WorkloadSpec::command("/bin/true"));
        exec.start(&wl).unwrap();
        let report = wait_for_exit(&exec).await;
        assert_eq!(report.id, wl.id);
        assert!(report.success);
    }

    #[tokio::test]
    async fn a_failing_process_is_reaped_as_failure() {
        let exec = Executor::new();
        let wl = workload(WorkloadSpec::command("/bin/sh").arg("-c").arg("exit 3"));
        exec.start(&wl).unwrap();
        let report = wait_for_exit(&exec).await;
        assert!(!report.success);
        assert_eq!(report.code, Some(3));
    }

    #[tokio::test]
    async fn start_is_idempotent() {
        let exec = Executor::new();
        let wl = workload(WorkloadSpec::command("/bin/sleep").arg("30"));
        exec.start(&wl).unwrap();
        exec.start(&wl).unwrap();
        assert!(exec.is_running(wl.id));
        exec.stop(wl.id).unwrap();
    }

    #[tokio::test]
    async fn stop_kills_a_long_running_process() {
        let exec = Executor::new();
        let wl = workload(WorkloadSpec::command("/bin/sleep").arg("60"));
        exec.start(&wl).unwrap();
        assert!(exec.is_running(wl.id));
        exec.stop(wl.id).unwrap();
        assert!(!exec.is_running(wl.id));
    }

    #[tokio::test]
    async fn stopping_an_unknown_workload_is_ok() {
        let exec = Executor::new();
        exec.stop(WorkloadId::new()).unwrap();
    }

    /// Poll `reap` until exactly one process has exited.
    async fn wait_for_exit(exec: &Executor) -> ExitReport {
        for _ in 0..100 {
            if let Some(report) = exec.reap().into_iter().next() {
                return report;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("process did not exit in time");
    }
}
