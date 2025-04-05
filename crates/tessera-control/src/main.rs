//! `tessera-control` binary entry point.
//!
//! Wires the library pieces together: a store, the reconciliation loop and a
//! Dropshot server. The interesting logic lives in the library; this file is
//! deliberately thin.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use dropshot::{ConfigDropshot, ConfigLogging, ConfigLoggingLevel, ServerBuilder};
use tessera_control::api::api;
use tessera_control::context::ControlContext;
use tessera_control::reconciler;
use tessera_control::store::{SqliteStore, Store};
use tessera_types::HealthPolicy;

/// Default listen address; override with `TESSERA_BIND`.
const DEFAULT_BIND: &str = "127.0.0.1:7000";
/// Default SQLite database path; override with `TESSERA_DB`.
const DEFAULT_DB: &str = "tessera.db";
/// How often the reconciler runs a pass.
const RECONCILE_INTERVAL: Duration = Duration::from_secs(2);

/// Build the node-health policy, letting the environment override the
/// heartbeat-age thresholds (`TESSERA_UNHEALTHY_SECS`, `TESSERA_OFFLINE_SECS`).
///
/// `offline` must exceed `unhealthy`: `Unhealthy` is the grace window before
/// `Offline`, so a policy where they cross would never reach `Unhealthy`.
fn health_policy() -> Result<HealthPolicy, String> {
    let default = HealthPolicy::default();
    let unhealthy_after = env_secs("TESSERA_UNHEALTHY_SECS", default.unhealthy_after)?;
    let offline_after = env_secs("TESSERA_OFFLINE_SECS", default.offline_after)?;
    if offline_after <= unhealthy_after {
        return Err(format!(
            "TESSERA_OFFLINE_SECS ({}s) must exceed TESSERA_UNHEALTHY_SECS ({}s)",
            offline_after.as_secs(),
            unhealthy_after.as_secs()
        ));
    }
    Ok(HealthPolicy {
        unhealthy_after,
        offline_after,
    })
}

/// Read a whole-second duration from `key`, falling back to `default`.
fn env_secs(key: &str, default: Duration) -> Result<Duration, String> {
    match std::env::var(key) {
        Ok(raw) => raw
            .parse()
            .map(Duration::from_secs)
            .map_err(|e| format!("invalid {key}={raw:?}: {e}")),
        Err(_) => Ok(default),
    }
}

#[tokio::main]
async fn main() -> Result<(), String> {
    let log = ConfigLogging::StderrTerminal {
        level: ConfigLoggingLevel::Info,
    }
    .to_logger("tessera-control")
    .map_err(|e| format!("failed to create logger: {e}"))?;

    let bind = std::env::var("TESSERA_BIND").unwrap_or_else(|_| DEFAULT_BIND.to_string());
    let bind_address: SocketAddr = bind
        .parse()
        .map_err(|e| format!("invalid bind address {bind}: {e}"))?;
    let config = ConfigDropshot {
        bind_address,
        ..Default::default()
    };

    let db = std::env::var("TESSERA_DB").unwrap_or_else(|_| DEFAULT_DB.to_string());
    let store: Arc<dyn Store> =
        Arc::new(SqliteStore::open(&db).map_err(|e| format!("failed to open store {db}: {e}"))?);

    let policy = health_policy()?;

    // The reconciler shares the store with the API handlers, so a workload
    // created over HTTP is converged on the next pass.
    tokio::spawn(reconciler::run_loop(
        Arc::clone(&store),
        policy,
        RECONCILE_INTERVAL,
    ));

    let context = ControlContext::new(store);
    let server = ServerBuilder::new(api(), context, log)
        .config(config)
        .start()
        .map_err(|e| format!("failed to start control plane: {e}"))?;

    server.await
}
