//! Behavioural tests every [`Store`] implementation must pass.
//!
//! The store has two implementations; a bug that lives in only one of them is
//! a bug the other's tests will not catch. Each behaviour is written once as a
//! generic function and run against both.

use chrono::Utc;
use tessera_types::{Node, NodeId};

use super::{MemoryStore, SqliteStore, Store};

fn upsert_then_get<S: Store>(store: S) {
    let node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
    store.upsert_node(&node).unwrap();
    assert_eq!(store.get_node(node.id).unwrap().as_ref(), Some(&node));
}

fn upsert_replaces<S: Store>(store: S) {
    let mut node = Node::register("alpha", "10.0.0.1:9100", Utc::now());
    store.upsert_node(&node).unwrap();
    node.address = "10.0.0.2:9100".into();
    store.upsert_node(&node).unwrap();
    assert_eq!(store.list_nodes().unwrap().len(), 1);
    assert_eq!(store.get_node(node.id).unwrap().unwrap().address, "10.0.0.2:9100");
}

fn get_unknown_is_none<S: Store>(store: S) {
    assert!(store.get_node(NodeId::new()).unwrap().is_none());
}

fn list_is_ordered_by_registration<S: Store>(store: S) {
    let t0 = Utc::now();
    let older = Node::register("a", "1", t0);
    let newer = Node::register("b", "2", t0 + chrono::Duration::seconds(10));
    store.upsert_node(&newer).unwrap();
    store.upsert_node(&older).unwrap();
    let listed = store.list_nodes().unwrap();
    assert_eq!(listed[0].id, older.id);
    assert_eq!(listed[1].id, newer.id);
}

/// Run one behaviour against both store implementations.
macro_rules! for_both_stores {
    ($name:ident, $behaviour:ident) => {
        mod $name {
            use super::*;

            #[test]
            fn memory() {
                $behaviour(MemoryStore::new());
            }

            #[test]
            fn sqlite() {
                $behaviour(SqliteStore::in_memory().unwrap());
            }
        }
    };
}

for_both_stores!(upsert_then_get_t, upsert_then_get);
for_both_stores!(upsert_replaces_t, upsert_replaces);
for_both_stores!(get_unknown_is_none_t, get_unknown_is_none);
for_both_stores!(list_ordered_t, list_is_ordered_by_registration);
