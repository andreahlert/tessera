//! Drift test for the committed OpenAPI document.
//!
//! `openapi/tessera.json` is committed so the API surface shows up in code
//! review. That is only worth anything if the file is kept in sync with the
//! code. This test fails the build when it is not, which turns "someone
//! changed the API and forgot to regenerate the spec" into a red CI run
//! instead of a silent divergence.

use std::path::PathBuf;

/// Absolute path to the committed spec, resolved from this crate's manifest.
fn committed_spec_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../openapi/tessera.json")
}

#[test]
fn committed_openapi_matches_generated() {
    let path = committed_spec_path();
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let generated = tessera_control::openapi::document_string();

    if committed != generated {
        panic!(
            "openapi/tessera.json is out of date with the API code.\n\
             Regenerate it with:\n\
             \n    cargo run --bin tessera-openapi > openapi/tessera.json\n"
        );
    }
}
