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
use tessera_types::{Node, NodeId, NodeState};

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
}

/// Columns of one `nodes` row, still as stored strings.
type NodeRow = (String, String, String, String, String, Option<String>);

impl Store for SqliteStore {
    fn list_nodes(&self) -> Result<Vec<Node>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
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

    fn get_node(&self, id: NodeId) -> Result<Option<Node>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, address, state, registered_at, last_heartbeat \
             FROM nodes WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map([id.as_uuid().to_string()], read_node_row)?;
        match rows.next() {
            Some(row) => Ok(Some(node_from_row(row?)?)),
            None => Ok(None),
        }
    }

    fn upsert_node(&self, node: &Node) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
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
