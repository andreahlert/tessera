//! Tessera data-plane agent.
//!
//! One agent runs on each node. It registers with the control plane, keeps a
//! heartbeat going so the control plane knows the node is alive, takes the
//! workload assignments handed to it, runs them as local processes and reports
//! back what it observes.
//!
//! The crate is a library plus a thin `main`, so the client and the agent loop
//! can be tested without spawning a process.

pub mod agent;
pub mod client;
pub mod executor;
