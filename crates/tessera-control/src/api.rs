//! The HTTP API.
//!
//! Every endpoint is a Dropshot handler registered into a single
//! [`ApiDescription`]. Keeping registration in [`api`] means the same set of
//! endpoints feeds both the running server and the generated OpenAPI document,
//! so the two can never drift.

use dropshot::{
    endpoint, ApiDescription, HttpError, HttpResponseCreated, HttpResponseOk, Path,
    RequestContext, TypedBody,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tessera_types::{Node, NodeId};

use crate::context::ControlContext;

/// Body of `POST /nodes`: what an agent supplies to register itself.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RegisterNodeRequest {
    /// Human-readable name, usually the hostname.
    pub name: String,
    /// Address the control plane can reach the agent on, `host:port`.
    pub address: String,
}

/// Path parameters for endpoints addressing a single node.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct NodePath {
    /// The node's id.
    node_id: String,
}

/// `GET /nodes` — every node the control plane knows about.
#[endpoint {
    method = GET,
    path = "/nodes",
    tags = ["nodes"],
}]
async fn list_nodes(
    rqctx: RequestContext<ControlContext>,
) -> Result<HttpResponseOk<Vec<Node>>, HttpError> {
    let nodes = rqctx
        .context()
        .store
        .list_nodes()
        .map_err(internal_error)?;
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

/// Parse a node id from a path segment, accepting the `node-` prefixed form.
fn parse_node_id(raw: &str) -> Result<NodeId, HttpError> {
    raw.parse()
        .map_err(|_| HttpError::for_bad_request(None, format!("malformed node id: {raw}")))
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
    api.register(register_node).expect("register_node registration");
    api.register(get_node).expect("get_node registration");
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
}
