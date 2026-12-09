#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::sync::Arc;

use rcash_chain::node::transport::HttpRequest;
use rshare_sdk::SdkError;
use serde_json::{json, Value};

use support::*;

fn path(request: &HttpRequest) -> String {
    request
        .url
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/').map(|(_, path)| format!("/{path}")))
        .unwrap_or_else(|| request.url.clone())
}

fn chain(overrides: Value) -> Value {
    let mut pin = json!({
        "network_id": "net",
        "shard_id": "/root",
        "genesis_block_hash": GENESIS,
        "node_version": "rholo node test",
    });
    for (key, value) in overrides.as_object().expect("object") {
        pin[key] = value.clone();
    }
    pin
}

fn fake(
    shards: Option<Value>,
    blocks: Value,
    network: &'static str,
    version: &'static str,
) -> Arc<Fake> {
    Fake::new(move |request| match path(request).as_str() {
        "/api/v1/status" => {
            let mut body = status_body("/root", network, 10, 1);
            body["version"]["node"] = json!(version);
            json_response(body)
        }
        "/api/v1/shards" => match &shards {
            Some(body) => json_response(body.clone()),
            None => response(404, "not found"),
        },
        "/api/blocks/0/0" => json_response(blocks.clone()),
        "/api/v1/deploy" => response(200, "\"Success\""),
        _ => response(404, "not found"),
    })
}

fn shards(primary: &str) -> Value {
    json!({
        "primaryShard": primary,
        "shardCount": 1,
        "shards": [{ "shardId": primary, "primary": true }],
    })
}

#[tokio::test(flavor = "current_thread")]
async fn no_pin_skips_identity_requests() {
    let fake = fake(
        Some(shards("/root")),
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "net",
        "rholo node test",
    );
    let client = reader_client(fake.clone(), None);
    assert_eq!(client.verify_chain(NODE).await.expect("chain"), None);
    assert!(fake.requests.lock().expect("requests").is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_matching_pin_records_the_genesis() {
    let fake = fake(
        Some(shards("/root")),
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "net",
        "rholo node test",
    );
    let client = signing_client(fake.clone(), Some(chain(json!({}))));
    let write = client.begin_write("Nil").await.expect("begin");
    assert_eq!(write.genesis.as_deref(), Some(GENESIS));
    assert_eq!(fake.posts(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_genesis_mismatch_stops_before_signing_or_posting() {
    let fake = fake(
        Some(shards("/root")),
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "net",
        "rholo node test",
    );
    let client = signing_client(
        fake.clone(),
        Some(chain(json!({ "genesis_block_hash": "44".repeat(32) }))),
    );
    let error = client.begin_write("Nil").await.unwrap_err();
    match error {
        SdkError::ChainIdentity { field, .. } => assert_eq!(field, "genesis"),
        other => panic!("expected chain identity error, got {other:?}"),
    }
    assert_eq!(fake.posts(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_network_mismatch_stops_before_posting() {
    let fake = fake(
        Some(shards("/root")),
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "other",
        "rholo node test",
    );
    let client = signing_client(fake.clone(), Some(chain(json!({}))));
    let error = client.begin_write("Nil").await.unwrap_err();
    match error {
        SdkError::ChainIdentity { field, .. } => assert_eq!(field, "networkId"),
        other => panic!("expected chain identity error, got {other:?}"),
    }
    assert_eq!(fake.posts(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_non_primary_shard_is_refused() {
    let fake = fake(
        Some(shards("/other")),
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "net",
        "rholo node test",
    );
    let client = reader_client(fake, Some(chain(json!({}))));
    let error = client.verify_chain(NODE).await.unwrap_err();
    match error {
        SdkError::ChainIdentity { field, .. } => assert_eq!(field, "shardId"),
        other => panic!("expected chain identity error, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_missing_height_zero_block_is_refused() {
    let fake = fake(
        Some(shards("/root")),
        json!([{ "blockNumber": 1, "blockHash": GENESIS }]),
        "net",
        "rholo node test",
    );
    let client = reader_client(fake, Some(chain(json!({}))));
    let error = client.verify_chain(NODE).await.unwrap_err();
    match error {
        SdkError::ChainIdentity { field, .. } => assert_eq!(field, "genesis"),
        other => panic!("expected chain identity error, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_missing_shards_route_falls_back_to_block_zero() {
    let fake = fake(
        None,
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "net",
        "rholo node test",
    );
    let client = reader_client(fake, Some(chain(json!({}))));
    assert_eq!(
        client.verify_chain(NODE).await.expect("chain").as_deref(),
        Some(GENESIS)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_node_version_mismatch_is_refused() {
    let fake = fake(
        Some(shards("/root")),
        json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
        "net",
        "rholo node other",
    );
    let client = reader_client(fake, Some(chain(json!({}))));
    let error = client.verify_chain(NODE).await.unwrap_err();
    match error {
        SdkError::ChainIdentity { field, .. } => assert_eq!(field, "nodeVersion"),
        other => panic!("expected chain identity error, got {other:?}"),
    }
}
