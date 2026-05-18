//! The HTTP API.
//!
//! Every endpoint is a Dropshot handler registered into a single
//! [`ApiDescription`]. Keeping registration in [`api`] means the same set of
//! endpoints feeds both the running server and the generated OpenAPI document,
//! so the two can never drift.

use dropshot::{
    endpoint, ApiDescription, HttpError, HttpResponseCreated, HttpResponseDeleted, HttpResponseOk,
    HttpResponseUpdatedNoContent, Path, RequestContext, TypedBody,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tessera_types::{
    CreateWorkloadRequest, Node, NodeId, NodeState, RegisterNodeRequest, Workload, WorkloadId,
    WorkloadStatusReport,
};

use crate::context::ControlContext;

/// Path parameters for endpoints addressing a single node.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct NodePath {
    /// The node's id.
    node_id: String,
}

/// `GET /nodes` — every node the control plane knows about.
///
/// Returns nodes ordered by registration time, oldest first.
/// The list includes nodes in every state (`Online`, `Unhealthy`, `Offline`).
#[endpoint {
    method = GET,
    path = "/nodes",
    tags = ["nodes"],
}]
async fn list_nodes(
    rqctx: RequestContext<ControlContext>,
) -> Result<HttpResponseOk<Vec<Node>>, HttpError> {
    let nodes = rqctx.context().store.list_nodes().map_err(internal_error)?;
    Ok(HttpResponseOk(nodes))
}

/// `POST /nodes` — register a node.
///
/// Registration is idempotent at the agent's discretion: an agent that already
/// has an id re-registers through heartbeats, not here. This endpoint always
/// mints a fresh node.
#[endpoint {
    method = POST,
    path = "/nodes",
    tags = ["nodes"],
}]
async fn register_node(
    rqctx: RequestContext<ControlContext>,
    body: TypedBody<RegisterNodeRequest>,
) -> Result<HttpResponseCreated<Node>, HttpError> {
    let req = body.into_inner();
    let node = Node::register(req.name, req.address, chrono::Utc::now());
    rqctx
        .context()
        .store
        .upsert_node(&node)
        .map_err(internal_error)?;
    Ok(HttpResponseCreated(node))
}

/// `GET /nodes/{node_id}` — one node by id.
///
/// Returns `404 Not Found` if the node does not exist.
#[endpoint {
    method = GET,
    path = "/nodes/{node_id}",
    tags = ["nodes"],
}]
async fn get_node(
    rqctx: RequestContext<ControlContext>,
    path: Path<NodePath>,
) -> Result<HttpResponseOk<Node>, HttpError> {
    let id = parse_node_id(&path.into_inner().node_id)?;
    let node = rqctx
        .context()
        .store
        .get_node(id)
        .map_err(internal_error)?
        .ok_or_else(|| HttpError::for_not_found(None, format!("no node {id}")))?;
    Ok(HttpResponseOk(node))
}

/// `POST /nodes/{node_id}/heartbeat` — record that a node is alive.
///
/// The agent calls this on its heartbeat interval. The control plane stamps
/// the arrival time and marks the node `Online`; the failure detector later
/// reads that timestamp to decide when a node has gone silent.
#[endpoint {
    method = POST,
    path = "/nodes/{node_id}/heartbeat",
    tags = ["nodes"],
}]
async fn node_heartbeat(
    rqctx: RequestContext<ControlContext>,
    path: Path<NodePath>,
) -> Result<HttpResponseUpdatedNoContent, HttpError> {
    let id = parse_node_id(&path.into_inner().node_id)?;
    let store = &rqctx.context().store;
    let mut node = store
        .get_node(id)
        .map_err(internal_error)?
        .ok_or_else(|| HttpError::for_not_found(None, format!("no node {id}")))?;
    node.last_heartbeat = Some(chrono::Utc::now());
    node.state = NodeState::Online;
    store.upsert_node(&node).map_err(internal_error)?;
    Ok(HttpResponseUpdatedNoContent())
}

/// `GET /nodes/{node_id}/assignments` — workloads placed on this node.
///
/// The agent polls this to learn what it should be running. The control plane
/// returns every workload assigned to the node regardless of state; the agent
/// decides what to do with each (start a `Scheduled` one, tear down a
/// `Stopping` one).
#[endpoint {
    method = GET,
    path = "/nodes/{node_id}/assignments",
    tags = ["nodes"],
}]
async fn node_assignments(
    rqctx: RequestContext<ControlContext>,
    path: Path<NodePath>,
) -> Result<HttpResponseOk<Vec<Workload>>, HttpError> {
    let id = parse_node_id(&path.into_inner().node_id)?;
    let store = &rqctx.context().store;
    if store.get_node(id).map_err(internal_error)?.is_none() {
        return Err(HttpError::for_not_found(None, format!("no node {id}")));
    }
    let assigned = store
        .list_workloads()
        .map_err(internal_error)?
        .into_iter()
        .filter(|w| w.assigned_node == Some(id))
        .collect();
    Ok(HttpResponseOk(assigned))
}

/// Parse a node id from a path segment, accepting the `node-` prefixed form.
fn parse_node_id(raw: &str) -> Result<NodeId, HttpError> {
    raw.parse()
        .map_err(|_| HttpError::for_bad_request(None, format!("malformed node id: {raw}")))
}

/// Path parameters for endpoints addressing a single workload.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct WorkloadPath {
    /// The workload's id.
    workload_id: String,
}

/// Parse a workload id from a path segment, accepting the `wl-` prefixed form.
fn parse_workload_id(raw: &str) -> Result<WorkloadId, HttpError> {
    raw.parse()
        .map_err(|_| HttpError::for_bad_request(None, format!("malformed workload id: {raw}")))
}

/// `GET /workloads` — every workload in the desired state.
///
/// Returns workloads ordered by creation time, oldest first.
/// Use `GET /workloads/{id}` for a single workload.
#[endpoint {
    method = GET,
    path = "/workloads",
    tags = ["workloads"],
}]
async fn list_workloads(
    rqctx: RequestContext<ControlContext>,
) -> Result<HttpResponseOk<Vec<Workload>>, HttpError> {
    let workloads = rqctx
        .context()
        .store
        .list_workloads()
        .map_err(internal_error)?;
    Ok(HttpResponseOk(workloads))
}

/// `POST /workloads` — declare a workload.
///
/// The workload is created `Pending` and unplaced; the reconciler is what
/// drives it onto a node. The API never schedules directly.
#[endpoint {
    method = POST,
    path = "/workloads",
    tags = ["workloads"],
}]
async fn create_workload(
    rqctx: RequestContext<ControlContext>,
    body: TypedBody<CreateWorkloadRequest>,
) -> Result<HttpResponseCreated<Workload>, HttpError> {
    let req = body.into_inner();
    let workload = Workload::new(req.name, req.spec, chrono::Utc::now());
    rqctx
        .context()
        .store
        .upsert_workload(&workload)
        .map_err(internal_error)?;
    Ok(HttpResponseCreated(workload))
}

/// `GET /workloads/{workload_id}` — one workload by id.
///
/// Returns `404 Not Found` if the workload does not exist.
#[endpoint {
    method = GET,
    path = "/workloads/{workload_id}",
    tags = ["workloads"],
}]
async fn get_workload(
    rqctx: RequestContext<ControlContext>,
    path: Path<WorkloadPath>,
) -> Result<HttpResponseOk<Workload>, HttpError> {
    let id = parse_workload_id(&path.into_inner().workload_id)?;
    let workload = rqctx
        .context()
        .store
        .get_workload(id)
        .map_err(internal_error)?
        .ok_or_else(|| HttpError::for_not_found(None, format!("no workload {id}")))?;
    Ok(HttpResponseOk(workload))
}

/// `DELETE /workloads/{workload_id}` — remove a workload from the desired state.
///
/// Removal is from the *desired* state. A workload still running on a node is
/// torn down by the reconciler, which reaps anything an agent reports that the
/// desired state no longer contains.
#[endpoint {
    method = DELETE,
    path = "/workloads/{workload_id}",
    tags = ["workloads"],
}]
async fn delete_workload(
    rqctx: RequestContext<ControlContext>,
    path: Path<WorkloadPath>,
) -> Result<HttpResponseDeleted, HttpError> {
    let id = parse_workload_id(&path.into_inner().workload_id)?;
    let existed = rqctx
        .context()
        .store
        .delete_workload(id)
        .map_err(internal_error)?;
    if existed {
        Ok(HttpResponseDeleted())
    } else {
        Err(HttpError::for_not_found(None, format!("no workload {id}")))
    }
}

/// `POST /workloads/{workload_id}/status` — an agent reports observed state.
///
/// The agent calls this as it watches its local process: the workload came
/// up, exited cleanly, or failed. The control plane advances the workload
/// toward the reported state along legal edges; a report that would rewind
/// the lifecycle is refused.
#[endpoint {
    method = POST,
    path = "/workloads/{workload_id}/status",
    tags = ["workloads"],
}]
async fn report_workload_status(
    rqctx: RequestContext<ControlContext>,
    path: Path<WorkloadPath>,
    body: TypedBody<WorkloadStatusReport>,
) -> Result<HttpResponseOk<Workload>, HttpError> {
    let id = parse_workload_id(&path.into_inner().workload_id)?;
    let report = body.into_inner();
    let store = &rqctx.context().store;
    let mut workload = store
        .get_workload(id)
        .map_err(internal_error)?
        .ok_or_else(|| HttpError::for_not_found(None, format!("no workload {id}")))?;
    workload
        .report_observed(report.state, report.error, chrono::Utc::now())
        .map_err(|e| HttpError::for_bad_request(None, e.to_string()))?;
    store.upsert_workload(&workload).map_err(internal_error)?;
    Ok(HttpResponseOk(workload))
}

/// `GET /health` — liveness probe for load balancers and orchestrators.
///
/// Returns `200 OK` with a minimal JSON body when the control plane is
/// responsive. The store is not queried: a node that is alive but has lost
/// its database should still respond here so an operator can investigate.
#[endpoint {
    method = GET,
    path = "/health",
    tags = ["health"],
}]
async fn health_check(
    _rqctx: RequestContext<ControlContext>,
) -> Result<HttpResponseOk<HealthResponse>, HttpError> {
    Ok(HttpResponseOk(HealthResponse {
        status: "ok".into(),
    }))
}

/// Body returned by `GET /health`.
#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
struct HealthResponse {
    status: String,
}

/// Map any store/internal failure to a 500.
fn internal_error(e: anyhow::Error) -> HttpError {
    HttpError::for_internal_error(e.to_string())
}

/// Build the full API description.
///
/// This is the single registration point. Both `main` and the OpenAPI
/// generator call it, so an endpoint that is served is always an endpoint that
/// is documented.
pub fn api() -> ApiDescription<ControlContext> {
    let mut api = ApiDescription::new();
    api.register(list_nodes).expect("list_nodes registration");
    api.register(register_node)
        .expect("register_node registration");
    api.register(get_node).expect("get_node registration");
    api.register(node_heartbeat)
        .expect("node_heartbeat registration");
    api.register(node_assignments)
        .expect("node_assignments registration");
    api.register(list_workloads)
        .expect("list_workloads registration");
    api.register(create_workload)
        .expect("create_workload registration");
    api.register(get_workload)
        .expect("get_workload registration");
    api.register(delete_workload)
        .expect("delete_workload registration");
    api.register(report_workload_status)
        .expect("report_workload_status registration");
    api.register(health_check)
        .expect("health_check registration");
    api
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_description_builds() {
        // Registration panics on a duplicate path or a malformed endpoint, so
        // simply building the description is a real check.
        let _ = api();
    }

    #[test]
    fn parse_node_id_accepts_prefixed_and_bare() {
        let id = NodeId::new();
        assert_eq!(parse_node_id(&id.to_string()).unwrap(), id);
        assert_eq!(parse_node_id(&id.as_uuid().to_string()).unwrap(), id);
        assert!(parse_node_id("not-a-uuid").is_err());
    }

    #[test]
    fn parse_workload_id_accepts_prefixed_and_bare() {
        let id = WorkloadId::new();
        assert_eq!(parse_workload_id(&id.to_string()).unwrap(), id);
        assert_eq!(parse_workload_id(&id.as_uuid().to_string()).unwrap(), id);
        assert!(parse_workload_id("nope").is_err());
    }
}
