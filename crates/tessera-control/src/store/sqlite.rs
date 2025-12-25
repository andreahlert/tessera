//! SQLite-backed [`Store`] implementation.
//!
//! This is what the control-plane binary uses. State survives restarts, which
//! is what lets the control plane rebuild itself from disk after a crash
//! instead of losing the fleet.
//!
//! `rusqlite::Connection` is `Send` but not `Sync`, so it is held behind a
//! `Mutex`. Store operations are short, so a single connection under a lock is
//! enough; a connection pool would be the next step under real load.

use std::path::Path;
use std::str::FromStr;
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use tessera_types::{Node, NodeId, NodeState, Workload, WorkloadId, WorkloadSpec, WorkloadState};

use super::Store;

/// The schema. Applied on open; `IF NOT EXISTS` makes it idempotent.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS nodes (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    address        TEXT NOT NULL,
    state          TEXT NOT NULL,
    registered_at  TEXT NOT NULL,
    last_heartbeat TEXT
);

CREATE TABLE IF NOT EXISTS workloads (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    spec          TEXT NOT NULL,
    state         TEXT NOT NULL,
    assigned_node TEXT,
    last_error    TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
";

/// A [`Store`] backed by a SQLite database.
pub struct SqliteStore {
    conn: Mutex<Connection>,
}

impl SqliteStore {
    /// Open (creating if absent) a database at `path` and apply the schema.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path).context("opening SQLite database")?;
        Self::from_connection(conn)
    }

    /// An ephemeral in-memory database. Used by tests.
    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("opening in-memory SQLite database")?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).context("applying schema")?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Acquire the SQLite connection, recovering from a poisoned mutex.
    ///
    /// A poisoned mutex means a thread panicked while holding the lock.
    /// Rather than propagate the panic, we log the incident and recover
    /// the underlying connection so the control plane can keep running.
    fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|poisoned| {
            tracing::warn!("sqlite mutex was poisoned; recovering connection");
            poisoned.into_inner()
        })
    }
}

/// Columns of one `nodes` row, still as stored strings.
type NodeRow = (String, String, String, String, String, Option<String>);

impl Store for SqliteStore {
    #[tracing::instrument(level = "debug", skip(self))]
    fn list_nodes(&self) -> Result<Vec<Node>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, address, state, registered_at, last_heartbeat \
             FROM nodes ORDER BY registered_at",
        )?;
        let rows = stmt.query_map([], read_node_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(node_from_row(row?)?);
        }
        Ok(out)
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn get_node(&self, id: NodeId) -> Result<Option<Node>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, address, state, registered_at, last_heartbeat \
             FROM nodes WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map([id.as_uuid().to_string()], read_node_row)?;
        match rows.next() {
            Some(row) => Ok(Some(node_from_row(row?)?)),
            None => {
                tracing::debug!(node_id = %id, "node not found in store");
                Ok(None)
            }
        }
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn upsert_node(&self, node: &Node) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO nodes (id, name, address, state, registered_at, last_heartbeat) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               address = excluded.address, \
               state = excluded.state, \
               registered_at = excluded.registered_at, \
               last_heartbeat = excluded.last_heartbeat",
            params![
                node.id.as_uuid().to_string(),
                node.name,
                node.address,
                node_state_to_db(node.state),
                node.registered_at.to_rfc3339(),
                node.last_heartbeat.map(|t| t.to_rfc3339()),
            ],
        )?;
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn list_workloads(&self) -> Result<Vec<Workload>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, spec, state, assigned_node, last_error, created_at, updated_at \
             FROM workloads ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], read_workload_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(workload_from_row(row?)?);
        }
        Ok(out)
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn get_workload(&self, id: WorkloadId) -> Result<Option<Workload>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, spec, state, assigned_node, last_error, created_at, updated_at \
             FROM workloads WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map([id.as_uuid().to_string()], read_workload_row)?;
        match rows.next() {
            Some(row) => Ok(Some(workload_from_row(row?)?)),
            None => {
                tracing::debug!(workload_id = %id, "workload not found in store");
                Ok(None)
            }
        }
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn upsert_workload(&self, workload: &Workload) -> Result<()> {
        let conn = self.lock_conn();
        let spec = serde_json::to_string(&workload.spec).context("serializing workload spec")?;
        conn.execute(
            "INSERT INTO workloads \
               (id, name, spec, state, assigned_node, last_error, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               spec = excluded.spec, \
               state = excluded.state, \
               assigned_node = excluded.assigned_node, \
               last_error = excluded.last_error, \
               created_at = excluded.created_at, \
               updated_at = excluded.updated_at",
            params![
                workload.id.as_uuid().to_string(),
                workload.name,
                spec,
                workload_state_to_db(workload.state),
                workload.assigned_node.map(|n| n.as_uuid().to_string()),
                workload.last_error,
                workload.created_at.to_rfc3339(),
                workload.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip(self))]
    fn delete_workload(&self, id: WorkloadId) -> Result<bool> {
        let conn = self.lock_conn();
        let affected = conn.execute(
            "DELETE FROM workloads WHERE id = ?1",
            [id.as_uuid().to_string()],
        )?;
        Ok(affected > 0)
    }
}

/// Columns of one `workloads` row, still as stored strings.
type WorkloadRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
);

/// Pull the eight raw columns out of a workload row.
fn read_workload_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkloadRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

/// Convert a raw workload row into a typed [`Workload`].
fn workload_from_row(row: WorkloadRow) -> Result<Workload> {
    let (id, name, spec, state, assigned_node, last_error, created_at, updated_at) = row;
    let spec: WorkloadSpec =
        serde_json::from_str(&spec).with_context(|| format!("bad workload spec for {id:?}"))?;
    let assigned_node = assigned_node
        .map(|n| NodeId::from_str(&n).map_err(|e| anyhow!("bad assigned node {n:?}: {e}")))
        .transpose()?;
    Ok(Workload {
        id: WorkloadId::from_str(&id).map_err(|e| anyhow!("bad workload id {id:?}: {e}"))?,
        name,
        spec,
        state: workload_state_from_db(&state)?,
        assigned_node,
        last_error,
        created_at: parse_ts(&created_at)?,
        updated_at: parse_ts(&updated_at)?,
    })
}

fn workload_state_to_db(state: WorkloadState) -> &'static str {
    match state {
        WorkloadState::Pending => "pending",
        WorkloadState::Scheduled => "scheduled",
        WorkloadState::Provisioning => "provisioning",
        WorkloadState::Running => "running",
        WorkloadState::Stopping => "stopping",
        WorkloadState::Stopped => "stopped",
        WorkloadState::Failed => "failed",
    }
}

fn workload_state_from_db(s: &str) -> Result<WorkloadState> {
    match s {
        "pending" => Ok(WorkloadState::Pending),
        "scheduled" => Ok(WorkloadState::Scheduled),
        "provisioning" => Ok(WorkloadState::Provisioning),
        "running" => Ok(WorkloadState::Running),
        "stopping" => Ok(WorkloadState::Stopping),
        "stopped" => Ok(WorkloadState::Stopped),
        "failed" => Ok(WorkloadState::Failed),
        other => Err(anyhow!("unknown workload state {other:?}")),
    }
}

/// Pull the six raw columns out of a row.
fn read_node_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<NodeRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

/// Convert a raw row into a typed [`Node`], failing loudly on bad data.
fn node_from_row(row: NodeRow) -> Result<Node> {
    let (id, name, address, state, registered_at, last_heartbeat) = row;
    Ok(Node {
        id: NodeId::from_str(&id).map_err(|e| anyhow!("bad node id {id:?}: {e}"))?,
        name,
        address,
        state: node_state_from_db(&state)?,
        registered_at: parse_ts(&registered_at)?,
        last_heartbeat: last_heartbeat.as_deref().map(parse_ts).transpose()?,
    })
}

/// Parse a stored RFC 3339 timestamp.
fn parse_ts(s: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(s)
        .with_context(|| format!("bad timestamp {s:?}"))?
        .with_timezone(&Utc))
}

fn node_state_to_db(state: NodeState) -> &'static str {
    match state {
        NodeState::Online => "online",
        NodeState::Unhealthy => "unhealthy",
        NodeState::Offline => "offline",
    }
}

fn node_state_from_db(s: &str) -> Result<NodeState> {
    match s {
        "online" => Ok(NodeState::Online),
        "unhealthy" => Ok(NodeState::Unhealthy),
        "offline" => Ok(NodeState::Offline),
        other => Err(anyhow!("unknown node state {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_is_applied_on_open() {
        // If the schema did not apply, the first query would error.
        let store = SqliteStore::in_memory().unwrap();
        assert!(store.list_nodes().unwrap().is_empty());
    }

    #[test]
    fn a_node_round_trips_through_sqlite() {
        let store = SqliteStore::in_memory().unwrap();
        let node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
        store.upsert_node(&node).unwrap();
        let loaded = store.get_node(node.id).unwrap().unwrap();
        assert_eq!(loaded, node);
    }

    #[test]
    fn data_survives_a_reopen() {
        let dir = std::env::temp_dir().join(format!("tessera-test-{}", uuid::Uuid::new_v4()));
        let node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
        {
            let store = SqliteStore::open(&dir).unwrap();
            store.upsert_node(&node).unwrap();
        }
        let reopened = SqliteStore::open(&dir).unwrap();
        assert_eq!(reopened.get_node(node.id).unwrap().unwrap(), node);
        std::fs::remove_file(&dir).ok();
    }
}
