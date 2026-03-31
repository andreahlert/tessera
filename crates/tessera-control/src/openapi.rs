//! OpenAPI document generation.
//!
//! The document is derived from the same [`api`](crate::api::api) builder the
//! server runs, so it cannot describe an endpoint the server does not serve.
//! It is generated into `openapi/tessera.json` and committed; a test
//! (`tests/openapi.rs`) fails if the committed file drifts from what the code
//! would generate now. That makes an unreviewed API change a failed build.

use semver::Version;

use crate::api::api;

/// Title embedded in the generated document.
pub const TITLE: &str = "Tessera control plane";

/// Version embedded in the generated document.
pub const VERSION: Version = Version::new(0, 1, 0);

/// Build the OpenAPI document for the control-plane API.
pub fn document() -> serde_json::Value {
    api()
        .openapi(TITLE, VERSION)
        .json()
        .expect("the API description always yields a valid OpenAPI document")
}

/// The document serialized as pretty JSON, newline-terminated.
///
/// This exact byte string is what lands in `openapi/tessera.json`, so the
/// generator and the drift test agree on formatting.
pub fn document_string() -> String {
    let mut s = serde_json::to_string_pretty(&document())
        .expect("an OpenAPI document is always serializable");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_lists_the_workload_endpoints() {
        let doc = document();
        let paths = doc.get("paths").and_then(|p| p.as_object()).unwrap();
        assert!(paths.contains_key("/workloads"));
        assert!(paths.contains_key("/nodes"));
    }
}
