//! HTTP client for the control-plane API.
//!
//! Every call the agent makes to the control plane goes through
//! [`ControlClient`]. Keeping it in one place means retry and error handling
//! have a single home.

use anyhow::{Context, Result};
use tessera_types::{
    Node, NodeId, RegisterNodeRequest, Workload, WorkloadId, WorkloadState,
    WorkloadStatusReport,
};

/// A client for one control plane.
#[derive(Clone)]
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

    /// Register this node with the control plane and return the node record,
    /// including the id the control plane assigned.
    pub async fn register(&self, req: &RegisterNodeRequest) -> Result<Node> {
        let url = format!("{}/nodes", self.base_url);
        let response = self
            .http
            .post(&url)
            .json(req)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?
            .error_for_status()
            .context("control plane rejected registration")?;
        response
            .json::<Node>()
            .await
            .context("decoding the registered node")
    }

    /// Fetch the workloads the control plane has placed on `node_id`.
    pub async fn assignments(&self, node_id: NodeId) -> Result<Vec<Workload>> {
        let url = format!("{}/nodes/{}/assignments", self.base_url, node_id.as_uuid());
        let response = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .context("control plane rejected assignments query")?;
        response
            .json::<Vec<Workload>>()
            .await
            .context("decoding assignments")
    }

    /// Report the observed state of `workload_id` to the control plane.
    ///
    /// `error` carries the failure reason when `state` is `Failed`; the
    /// control plane advances the workload toward `state` along legal edges.
    pub async fn report_status(
        &self,
        workload_id: WorkloadId,
        state: WorkloadState,
        error: Option<String>,
    ) -> Result<()> {
        let url = format!(
            "{}/workloads/{}/status",
            self.base_url,
            workload_id.as_uuid()
        );
        self.http
            .post(&url)
            .json(&WorkloadStatusReport { state, error })
            .send()
            .await
            .with_context(|| format!("POST {url}"))?
            .error_for_status()
            .context("control plane rejected status report")?;
        Ok(())
    }

    /// Send a heartbeat for `node_id`, telling the control plane the node is
    /// still alive.
    pub async fn heartbeat(&self, node_id: NodeId) -> Result<()> {
        let url = format!("{}/nodes/{}/heartbeat", self.base_url, node_id.as_uuid());
        self.http
            .post(&url)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?
            .error_for_status()
            .context("control plane rejected heartbeat")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_strips_a_trailing_slash() {
        let client = ControlClient::new("http://127.0.0.1:7000/");
        assert_eq!(client.base_url, "http://127.0.0.1:7000");
    }
}
