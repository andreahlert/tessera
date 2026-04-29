//! Behavioural tests every [`Store`] implementation must pass.
//!
//! The store has two implementations; a bug that lives in only one of them is
//! a bug the other's tests will not catch. Each behaviour is written once as a
//! generic function and run against both.

use chrono::Utc;
use tessera_types::{Node, NodeId, Workload, WorkloadId, WorkloadSpec};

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
    assert_eq!(
        store.get_node(node.id).unwrap().unwrap().address,
        "10.0.0.2:9100"
    );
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

fn workload_upsert_then_get<S: Store>(store: S) {
    let wl = Workload::new(
        "web",
        WorkloadSpec::command("/bin/web").arg("--port=8080"),
        Utc::now(),
    );
    store.upsert_workload(&wl).unwrap();
    assert_eq!(store.get_workload(wl.id).unwrap().as_ref(), Some(&wl));
}

fn workload_delete_reports_existence<S: Store>(store: S) {
    let wl = Workload::new("web", WorkloadSpec::command("/bin/web"), Utc::now());
    store.upsert_workload(&wl).unwrap();
    assert!(
        store.delete_workload(wl.id).unwrap(),
        "first delete hits a row"
    );
    assert!(
        !store.delete_workload(wl.id).unwrap(),
        "second delete finds nothing"
    );
    assert!(store.get_workload(wl.id).unwrap().is_none());
}

fn workload_get_unknown_is_none<S: Store>(store: S) {
    assert!(store.get_workload(WorkloadId::new()).unwrap().is_none());
}

fn workload_list_ordered_by_creation<S: Store>(store: S) {
    let t0 = Utc::now();
    let older = Workload::new("a", WorkloadSpec::command("/a"), t0);
    let newer = Workload::new(
        "b",
        WorkloadSpec::command("/b"),
        t0 + chrono::Duration::seconds(10),
    );
    store.upsert_workload(&newer).unwrap();
    store.upsert_workload(&older).unwrap();
    let listed = store.list_workloads().unwrap();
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
for_both_stores!(workload_upsert_then_get_t, workload_upsert_then_get);
for_both_stores!(workload_delete_t, workload_delete_reports_existence);
for_both_stores!(workload_get_unknown_t, workload_get_unknown_is_none);
for_both_stores!(workload_list_ordered_t, workload_list_ordered_by_creation);
