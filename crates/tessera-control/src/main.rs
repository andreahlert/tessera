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
use tessera_control::store::MemoryStore;

/// Address the control plane listens on.
const BIND_ADDRESS: &str = "127.0.0.1:7000";

#[tokio::main]
async fn main() -> Result<(), String> {
    let log = ConfigLogging::StderrTerminal {
        level: ConfigLoggingLevel::Info,
    }
    .to_logger("tessera-control")
    .map_err(|e| format!("failed to create logger: {e}"))?;

    let bind_address: SocketAddr = BIND_ADDRESS
        .parse()
        .map_err(|e| format!("invalid bind address {BIND_ADDRESS}: {e}"))?;
    let config = ConfigDropshot {
        bind_address,
        ..Default::default()
    };

    let context = ControlContext::new(Arc::new(MemoryStore::new()));

    let server = ServerBuilder::new(api(), context, log)
        .config(config)
        .start()
        .map_err(|e| format!("failed to start control plane: {e}"))?;

    server.await
}
