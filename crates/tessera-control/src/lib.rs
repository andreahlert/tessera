//! Tessera control plane.
//!
//! The control plane owns the desired state of the fleet, persists it, serves
//! the HTTP API and runs the reconciliation loop. This crate is split into a
//! library (the pieces, individually testable) and a thin `main` binary that
//! wires them together.

pub mod api;
pub mod context;
pub mod openapi;
pub mod reconciler;
pub mod store;

pub use context::ControlContext;
