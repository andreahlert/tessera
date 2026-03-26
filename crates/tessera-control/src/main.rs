//! `tessera-control` binary entry point.
//!
//! Wires the library pieces together: a store, the API description and a
//! Dropshot server. The interesting logic lives in the library; this file is
//! deliberately thin.

use std::net::SocketAddr;
use std::sync::Arc;

use dropshot::{ConfigDropshot, ConfigLogging, ConfigLoggingLevel, ServerBuilder};
use tessera_control::api::api;
use tessera_control::context::ControlContext;
use tessera_control::store::SqliteStore;

/// Default listen address; override with `TESSERA_BIND`.
const DEFAULT_BIND: &str = "127.0.0.1:7000";
/// Default SQLite database path; override with `TESSERA_DB`.
const DEFAULT_DB: &str = "tessera.db";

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
    let store = SqliteStore::open(&db).map_err(|e| format!("failed to open store {db}: {e}"))?;
    let context = ControlContext::new(Arc::new(store));

    let server = ServerBuilder::new(api(), context, log)
        .config(config)
        .start()
        .map_err(|e| format!("failed to start control plane: {e}"))?;

    server.await
}
