//! `tessera-openapi`: print the OpenAPI document to stdout.
//!
//! Regenerate the committed spec with:
//!
//! ```sh
//! cargo run --bin tessera-openapi > openapi/tessera.json
//! ```

fn main() {
    print!("{}", tessera_control::openapi::document_string());
}
