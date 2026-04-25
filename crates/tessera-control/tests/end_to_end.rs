//! End-to-end test of the control plane over real HTTP.
//!
//! The unit tests cover each piece in isolation: the store, the state machine,
//! one reconcile pass. This test wires the whole control plane together the
//! way `main` does, a Dropshot server plus the reconciliation loop sharing one
//! store, and drives it over the network.
//!
//! It plays both halves of the protocol against that server: the operator
//! (declare a workload, delete it) and the agent (register a node, read
//! assignments, report observed state). What it asserts is the property the
//! whole system exists for: a workload declared over HTTP converges to
//! `Running` on a node without anything imperative being told to run it.

use std::sync::Arc;
use std::time::Duration;

use dropshot::{ConfigDropshot, ConfigLogging, ConfigLoggingLevel, ServerBuilder};
use serde_json::{json, Value};
use tessera_control::api::api;
use tessera_control::context::ControlContext;
use tessera_control::reconciler;
use tessera_control::store::{MemoryStore, Store};
use tessera_types::HealthPolicy;

/// Poll an HTTP-returning closure until `predicate` holds, or fail.
async fn poll_until(
    label: &str,
    mut fetch: impl FnMut() -> reqwest::RequestBuilder,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    for _ in 0..100 {
        let resp = fetch().send().await.expect("request failed");
        if resp.status().is_success() {
            let body: Value = resp.json().await.expect("decoding body");
            if predicate(&body) {
                return body;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for: {label}");
}

#[tokio::test]
async fn a_declared_workload_converges_to_running_on_a_node() {
    // Start the control plane the way `main` does: one store shared by the
    // API server and the reconciler.
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());

    let log = ConfigLogging::StderrTerminal {
        level: ConfigLoggingLevel::Error,
    }
    .to_logger("end-to-end-test")
    .expect("logger");

    // Bind port 0: the OS picks a free port, which we read back so the test
    // never collides with another process or another test.
    let config = ConfigDropshot {
        bind_address: "127.0.0.1:0".parse().unwrap(),
        ..Default::default()
    };
    let server = ServerBuilder::new(api(), ControlContext::new(Arc::clone(&store)), log)
        .config(config)
        .start()
        .expect("control plane started");
    let base = format!("http://{}", server.local_addr());
    tokio::spawn(server);

    // A brisk reconcile interval keeps the test quick.
    tokio::spawn(reconciler::run_loop(
        Arc::clone(&store),
        HealthPolicy::default(),
        Duration::from_millis(100),
    ));

    let http = reqwest::Client::new();

    // Operator: register a node.
    let node: Value = http
        .post(format!("{base}/nodes"))
        .json(&json!({ "name": "node-a", "address": "127.0.0.1:9100" }))
        .send()
        .await
        .expect("register node")
        .json()
        .await
        .expect("decode node");
    let node_id = node["id"].as_str().expect("node id").to_string();

    // Operator: declare a workload. It is born Pending and unplaced.
    let workload: Value = http
        .post(format!("{base}/workloads"))
        .json(&json!({
            "name": "web",
            "spec": { "command": "/bin/sleep", "args": ["3600"] },
        }))
        .send()
        .await
        .expect("create workload")
        .json()
        .await
        .expect("decode workload");
    let workload_id = workload["id"].as_str().expect("workload id").to_string();
    assert_eq!(workload["state"], "pending");

    // The reconciler should place it on the only node, with no prompting.
    let scheduled = poll_until(
        "workload scheduled onto the node",
        || http.get(format!("{base}/workloads/{workload_id}")),
        |w| w["state"] == "scheduled",
    )
    .await;
    assert_eq!(
        scheduled["assigned_node"].as_str(),
        Some(node_id.as_str()),
        "the workload should be placed on the registered node"
    );

    // Agent: the node polls its assignments and finds the workload.
    let assignments: Value = http
        .get(format!("{base}/nodes/{node_id}/assignments"))
        .send()
        .await
        .expect("get assignments")
        .json()
        .await
        .expect("decode assignments");
    assert_eq!(assignments.as_array().map(|a| a.len()), Some(1));
    assert_eq!(assignments[0]["id"].as_str(), Some(workload_id.as_str()));

    // Agent: report the workload running, the way the agent loop does once
    // its executor has the process up.
    http.post(format!("{base}/workloads/{workload_id}/status"))
        .json(&json!({ "state": "running" }))
        .send()
        .await
        .expect("report status")
        .error_for_status()
        .expect("status report accepted");

    let running = poll_until(
        "workload reported running",
        || http.get(format!("{base}/workloads/{workload_id}")),
        |w| w["state"] == "running",
    )
    .await;
    assert_eq!(running["assigned_node"].as_str(), Some(node_id.as_str()));

    // Operator: delete the workload. It leaves the desired state.
    http.delete(format!("{base}/workloads/{workload_id}"))
        .send()
        .await
        .expect("delete workload")
        .error_for_status()
        .expect("delete accepted");

    let gone = http
        .get(format!("{base}/workloads/{workload_id}"))
        .send()
        .await
        .expect("get deleted workload");
    assert_eq!(gone.status().as_u16(), 404);
}
