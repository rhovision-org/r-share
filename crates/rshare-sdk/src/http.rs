//! Raw JSON GETs over the same transport the node client uses.
//!
//! `rcash_chain::NodeClient` exposes typed status, block, deploy-status and finality
//! reads, but not `/api/v1/shards` or `/api/v1/block/{hash}`. Those are needed for chain
//! identity pinning and for reading the fee at a deploy's inclusion block. Rather than add
//! a second HTTP stack, this module speaks rcash's public `Transport` abstraction.

use std::sync::Arc;

use rcash_chain::node::transport::{HttpRequest, Method, Transport};
use rcash_chain::ChainError;
use serde_json::Value;

use crate::error::{Result, SdkError};

pub(crate) struct RawHttp {
    transport: Arc<dyn Transport>,
}

impl RawHttp {
    pub(crate) fn new(transport: Arc<dyn Transport>) -> Self {
        Self { transport }
    }

    /// GET `{base}{path}` and parse the body as JSON.
    pub(crate) async fn get_json(&self, base: &str, path: &str) -> Result<Value> {
        let url = format!("{}{}", base.trim_end_matches('/'), path);
        let response = self
            .transport
            .send(HttpRequest {
                method: Method::Get,
                url,
                body: None,
                timeout: None,
            })
            .await?;
        match response.status {
            200..=299 => serde_json::from_str(&response.body)
                .map_err(ChainError::from)
                .map_err(Into::into),
            429 => Err(SdkError::Chain(ChainError::RateLimited {
                retry_after: response.retry_after,
                body: response.body,
            })),
            503 => Err(SdkError::Chain(ChainError::Unavailable {
                retry_after: response.retry_after,
                body: response.body,
            })),
            status => Err(SdkError::Chain(ChainError::Http {
                status,
                body: response.body,
            })),
        }
    }
}
