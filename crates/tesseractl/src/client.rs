//! HTTP client for the control-plane API.
//!
//! `tesseractl` is an operator's view of the same API the agent speaks. This
//! client wraps the handful of endpoints the CLI needs; like the agent's
//! client, keeping the calls in one place gives error handling a single home.

use anyhow::{Context, Result};
use tessera_types::{CreateWorkloadRequest, Node, NodeId, Workload, WorkloadId};

/// A client for one control plane.
pub struct ControlClient {
    base_url: String,
    http: reqwest::Client,
}

impl ControlClient {
    /// Build a client targeting the control plane at `base_url`.
    ///
    /// A trailing slash on `base_url` is tolerated and stripped.
    pub fn new(base_url: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Self {
            base_url,
            http: reqwest::Client::new(),
        }
    }

    /// `GET /nodes` — every node the control plane knows about.
    pub async fn list_nodes(&self) -> Result<Vec<Node>> {
        let url = format!("{}/nodes", self.base_url);
        self.http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .context("control plane rejected node listing")?
            .json::<Vec<Node>>()
            .await
            .context("decoding nodes")
    }

    /// `GET /nodes/{id}` — one node by id.
    pub async fn get_node(&self, id: NodeId) -> Result<Node> {
        let url = format!("{}/nodes/{}", self.base_url, id.as_uuid());
        self.http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .with_context(|| format!("no node {id}"))?
            .json::<Node>()
            .await
            .context("decoding node")
    }

    /// `GET /workloads` — every workload in the desired state.
    pub async fn list_workloads(&self) -> Result<Vec<Workload>> {
        let url = format!("{}/workloads", self.base_url);
        self.http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .context("control plane rejected workload listing")?
            .json::<Vec<Workload>>()
            .await
            .context("decoding workloads")
    }

    /// `GET /workloads/{id}` — one workload by id.
    pub async fn get_workload(&self, id: WorkloadId) -> Result<Workload> {
        let url = format!("{}/workloads/{}", self.base_url, id.as_uuid());
        self.http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .with_context(|| format!("no workload {id}"))?
            .json::<Workload>()
            .await
            .context("decoding workload")
    }

    /// `POST /workloads` — declare a workload.
    pub async fn create_workload(&self, req: &CreateWorkloadRequest) -> Result<Workload> {
        let url = format!("{}/workloads", self.base_url);
        self.http
            .post(&url)
            .json(req)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?
            .error_for_status()
            .context("control plane rejected the workload")?
            .json::<Workload>()
            .await
            .context("decoding the created workload")
    }

    /// `DELETE /workloads/{id}` — remove a workload from the desired state.
    pub async fn delete_workload(&self, id: WorkloadId) -> Result<()> {
        let url = format!("{}/workloads/{}", self.base_url, id.as_uuid());
        self.http
            .delete(&url)
            .send()
            .await
            .with_context(|| format!("DELETE {url}"))?
            .error_for_status()
            .with_context(|| format!("no workload {id}"))?;
        Ok(())
    }
}
