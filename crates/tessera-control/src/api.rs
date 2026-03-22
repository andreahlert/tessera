//! The HTTP API.
//!
//! Every endpoint is a Dropshot handler registered into a single
//! [`ApiDescription`]. Keeping registration in [`api`] means the same set of
//! endpoints feeds both the running server and the generated OpenAPI document,
//! so the two can never drift.

use dropshot::{
    endpoint, ApiDescription, HttpError, HttpResponseOk, RequestContext,
};
use tessera_types::Node;

use crate::context::ControlContext;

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
        .map_err(|e| HttpError::for_internal_error(e.to_string()))?;
    Ok(HttpResponseOk(nodes))
}

/// Build the full API description.
///
/// This is the single registration point. Both `main` and the OpenAPI
/// generator call it, so an endpoint that is served is always an endpoint that
/// is documented.
pub fn api() -> ApiDescription<ControlContext> {
    let mut api = ApiDescription::new();
    api.register(list_nodes).expect("list_nodes registration");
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
}
