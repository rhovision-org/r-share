#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rcash_chain::node::transport::{HttpRequest, HttpResponse, Transport};
use rcash_chain::ChainError;
use serde_json::{json, Value};

use rshare_core::Manifest;
use rshare_sdk::Client;

pub const NODE: &str = "http://node.test";
pub const GENESIS: &str = "1111111111111111111111111111111111111111111111111111111111111111";
pub const BLOCK: &str = "2222222222222222222222222222222222222222222222222222222222222222";

pub fn response(status: u16, body: impl Into<String>) -> HttpResponse {
    HttpResponse {
        status,
        body: body.into(),
        retry_after: None,
    }
}

pub fn json_response(value: Value) -> HttpResponse {
    response(200, value.to_string())
}

/// A transport that records every request and answers from a closure.
pub struct Fake {
    pub requests: Mutex<Vec<HttpRequest>>,
    handler: Box<dyn Fn(&HttpRequest) -> HttpResponse + Send + Sync>,
}

impl Fake {
    pub fn new(
        handler: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    ) -> Arc<Fake> {
        Arc::new(Fake {
            requests: Mutex::new(Vec::new()),
            handler: Box::new(handler),
        })
    }

    pub fn paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("requests")
            .iter()
            .map(|request| {
                request
                    .url
                    .split_once("://")
                    .and_then(|(_, rest)| rest.split_once('/').map(|(_, path)| format!("/{path}")))
                    .unwrap_or_else(|| request.url.clone())
            })
            .collect()
    }

    pub fn count(&self, path: &str) -> usize {
        self.paths()
            .iter()
            .filter(|request| *request == path)
            .count()
    }

    pub fn posts(&self) -> usize {
        self.requests
            .lock()
            .expect("requests")
            .iter()
            .filter(|request| request.url.ends_with("/api/v1/deploy"))
            .count()
    }
}

#[async_trait(?Send)]
impl Transport for Fake {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ChainError> {
        let reply = (self.handler)(&request);
        self.requests.lock().expect("requests").push(request);
        Ok(reply)
    }
}

pub fn status_body(shard: &str, network: &str, height: i64, min_phlo: i64) -> Value {
    json!({
        "address": "node",
        "networkId": network,
        "shardId": shard,
        "minPhloPrice": min_phlo,
        "latestBlockNumber": height,
        "proposer": true,
        "acceptsDeploys": true,
        "version": { "node": "rholo node test" },
    })
}

pub fn manifest(chain: Option<Value>) -> Manifest {
    match chain {
        Some(chain) => {
            Manifest::from_json(&json!({"root_uri": "rho:id:root", "chain": chain}).to_string())
                .expect("manifest")
        }
        None => Manifest::from_json(r#"{"root_uri":"rho:id:root"}"#).expect("manifest"),
    }
}

pub fn key() -> rcash_chain::KeyPair {
    rcash_chain::KeyPair::from_secret_hex(&format!("{}1", "0".repeat(63))).expect("key")
}

pub fn signing_client(fake: Arc<Fake>, chain: Option<Value>) -> Client {
    let transport: Arc<dyn Transport> = fake;
    let node =
        rcash_chain::node::NodeClient::with_transport(NODE, transport.clone()).expect("node");
    Client::with_node_and_probe(
        node,
        manifest(chain),
        Some(key()),
        "/root",
        4_000_000,
        1,
        transport,
    )
    .expect("client")
}

pub fn reader_client(fake: Arc<Fake>, chain: Option<Value>) -> Client {
    let transport: Arc<dyn Transport> = fake;
    let node =
        rcash_chain::node::NodeClient::with_transport(NODE, transport.clone()).expect("node");
    Client::with_node_and_probe(
        node,
        manifest(chain),
        None,
        "/root",
        4_000_000,
        1,
        transport,
    )
    .expect("client")
}

pub fn deploy_status_success(block_hash: &str, block_number: i64, reply: i64) -> Value {
    json!({
        "ProcessedWithSuccess": {
            "deployResult": [{ "ExprInt": { "data": reply } }],
            "block": { "blockHash": block_hash, "blockNumber": block_number, "shardId": "/root" }
        }
    })
}

pub fn deploy_status_error(block_hash: &str, block_number: i64, error: &str) -> Value {
    json!({
        "ProcessedWithError": {
            "deployError": error,
            "block": { "blockHash": block_hash, "blockNumber": block_number, "shardId": "/root" }
        }
    })
}

pub fn block_body(block_hash: &str, block_number: i64, deploy_id: &str, cost: i64) -> Value {
    json!({
        "blockInfo": {
            "blockHash": block_hash,
            "blockNumber": block_number,
            "shardId": "/root"
        },
        "deploys": [{
            "sig": deploy_id,
            "cost": cost,
            "errored": false
        }]
    })
}
