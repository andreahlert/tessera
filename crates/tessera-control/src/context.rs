//! Shared request context.
//!
//! Dropshot hands every endpoint handler a reference to one context value.
//! [`ControlContext`] is that value: it carries the [`Store`] so handlers, and
//! later the reconciler, all read and write the same state.

use std::sync::Arc;

use crate::store::Store;

/// State shared by every API handler.
#[derive(Clone)]
pub struct ControlContext {
    /// The control plane's persistence. `Arc` so the reconciler task can hold
    /// its own handle to the same store.
    pub store: Arc<dyn Store>,
}

impl ControlContext {
    /// Build a context over `store`.
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self { store }
    }
}
