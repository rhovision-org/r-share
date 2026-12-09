#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rcash_chain::node::transport::{HttpRequest, HttpResponse};
use rshare_sdk::{ReceiptStage, SdkError, SignedWrite, SubmitOutcome, WriteSink};

use support::*;

#[derive(Clone)]
struct Script {
    deploy_status: HttpResponse,
    finalized: bool,
    block: Option<serde_json::Value>,
    blocks_zero: serde_json::Value,
    min_phlo: i64,
    deploy_reply: HttpResponse,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            deploy_status: response(200, "{}"),
            finalized: true,
            block: None,
            blocks_zero: serde_json::json!([{ "blockNumber": 0, "blockHash": GENESIS }]),
            min_phlo: 1,
            deploy_reply: response(200, "\"Success\""),
        }
    }
}

fn path(request: &HttpRequest) -> String {
    request
        .url
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/').map(|(_, path)| format!("/{path}")))
        .unwrap_or_else(|| request.url.clone())
}

fn scripted(script: Arc<Mutex<Script>>) -> Arc<Fake> {
    Fake::new(move |request| {
        let script = script.lock().expect("script").clone();
        match path(request).as_str() {
            "/api/v1/status" => json_response(status_body("/root", "net", 10, script.min_phlo)),
            "/api/v1/deploy" => script.deploy_reply.clone(),
            "/api/blocks/0/0" => json_response(script.blocks_zero.clone()),
            other if other.starts_with("/api/v1/deploy-status/") => script.deploy_status.clone(),
            other if other.starts_with("/api/is-finalized/") => {
                json_response(serde_json::json!(script.finalized))
            }
            other if other.starts_with("/api/v1/block/") => {
                json_response(script.block.clone().expect("scripted block"))
            }
            _ => response(404, "not found"),
        }
    })
}

struct HoldingSink {
    events: Arc<Mutex<Vec<String>>>,
    fail: bool,
}

#[async_trait(?Send)]
impl WriteSink for HoldingSink {
    async fn persist(&self, write: &SignedWrite) -> Result<(), String> {
        if self.fail {
            return Err("storage refused".into());
        }
        self.events
            .lock()
            .expect("events")
            .push(write.deploy_id.clone());
        Ok(())
    }

    async fn settled(&self, deploy_id: &str, _state: &rshare_sdk::ReceiptState) {
        self.events
            .lock()
            .expect("events")
            .push(format!("settled:{deploy_id}"));
    }
}

fn with_sink(
    fake: Arc<Fake>,
    chain: Option<serde_json::Value>,
    fail: bool,
) -> (rshare_sdk::Client, Arc<Mutex<Vec<String>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut client = signing_client(fake, chain);
    client.set_write_sink(Some(Box::new(HoldingSink {
        events: events.clone(),
        fail,
    })));
    (client, events)
}

#[tokio::test(flavor = "current_thread")]
async fn finalized_success_reads_the_result_and_fee() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(deploy_status_success(BLOCK, 5, 7)),
        block: Some(block_body(BLOCK, 5, "deploy-1", 120)),
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake.clone(), None);
    let state = client
        .check_receipt("deploy-1", NODE, None)
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::FinalizedSuccess);
    assert_eq!(state.block_hash.as_deref(), Some(BLOCK));
    assert_eq!(state.block_number, Some(5));
    assert_eq!(state.fee, Some(120));
    assert!(state.fee_charged);
    assert_eq!(state.reply.and_then(|value| value.as_int()), Some(7));
    assert_eq!(fake.count(&format!("/api/v1/block/{BLOCK}")), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn finalized_error_is_terminal_and_still_charges_phlo() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(deploy_status_error(BLOCK, 6, "deliberate")),
        block: Some(block_body(BLOCK, 6, "deploy-1", 99)),
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake, None);
    let state = client
        .check_receipt("deploy-1", NODE, None)
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::FinalizedError);
    assert_eq!(state.deploy_error.as_deref(), Some("deliberate"));
    assert_eq!(state.fee, Some(99));
    assert!(state.fee_charged);
}

#[tokio::test(flavor = "current_thread")]
async fn inclusion_alone_is_not_completion_and_keeps_the_block() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(deploy_status_success(BLOCK, 5, 7)),
        finalized: false,
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake.clone(), None);
    let state = client
        .check_receipt("deploy-1", NODE, None)
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::IncludedUnfinalized);
    assert_eq!(state.block_hash.as_deref(), Some(BLOCK));
    assert_eq!(state.block_number, Some(5));
    assert!(state.reply.is_none());
    assert_eq!(fake.count(&format!("/api/v1/block/{BLOCK}")), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn not_processed_keeps_the_receipt() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(
            serde_json::json!({ "NotProcessed": { "status": "Block not yet available" } }),
        ),
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake, None);
    let state = client
        .check_receipt("deploy-1", NODE, None)
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::NotProcessed);
    assert!(state.reachable);
}

#[tokio::test(flavor = "current_thread")]
async fn a_503_status_is_unknown_and_keeps_the_receipt() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: response(503, "unavailable"),
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake, None);
    let state = client
        .check_receipt("deploy-1", NODE, None)
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::Unknown);
    assert!(!state.reachable);
}

#[tokio::test(flavor = "current_thread")]
async fn a_block_without_the_deploy_is_inconsistent() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(deploy_status_success(BLOCK, 5, 7)),
        block: Some(block_body(BLOCK, 5, "someone-else", 1)),
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake, None);
    let state = client
        .check_receipt("deploy-1", NODE, None)
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::Inconsistent);
}

#[tokio::test(flavor = "current_thread")]
async fn a_different_genesis_cannot_clear_a_receipt() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(deploy_status_success(BLOCK, 5, 7)),
        block: Some(block_body(BLOCK, 5, "deploy-1", 1)),
        ..Script::default()
    }));
    let fake = scripted(script);
    let client = signing_client(fake, None);
    let state = client
        .check_receipt("deploy-1", NODE, Some(&"33".repeat(32)))
        .await
        .expect("state");
    assert_eq!(state.stage, ReceiptStage::ChainMismatch);
    assert_eq!(state.observed_genesis.as_deref(), Some(GENESIS));
}

#[tokio::test(flavor = "current_thread")]
async fn a_sink_failure_aborts_before_the_post() {
    let script = Arc::new(Mutex::new(Script::default()));
    let fake = scripted(script);
    let (client, _events) = with_sink(fake.clone(), None, true);
    let write = client.begin_write("Nil").await.expect("begin");
    let error = client.submit_write(&write).await.unwrap_err();
    assert!(matches!(error, SdkError::WriteSink(_)));
    assert_eq!(fake.posts(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn the_receipt_is_persisted_before_the_post() {
    let script = Arc::new(Mutex::new(Script::default()));
    let persisted = Arc::new(AtomicBool::new(false));
    let seen_at_post = Arc::new(AtomicBool::new(false));
    let persisted_for_handler = persisted.clone();
    let seen_for_handler = seen_at_post.clone();
    let script_for_handler = script.clone();
    let fake = Fake::new(move |request| {
        if path(request) == "/api/v1/deploy" {
            seen_for_handler.store(
                persisted_for_handler.load(Ordering::SeqCst),
                Ordering::SeqCst,
            );
            return script_for_handler
                .lock()
                .expect("script")
                .deploy_reply
                .clone();
        }
        let script = script_for_handler.lock().expect("script").clone();
        match path(request).as_str() {
            "/api/v1/status" => json_response(status_body("/root", "net", 10, script.min_phlo)),
            other if other.starts_with("/api/v1/deploy-status/") => script.deploy_status,
            other if other.starts_with("/api/is-finalized/") => {
                json_response(serde_json::json!(true))
            }
            "/api/blocks/0/0" => json_response(script.blocks_zero),
            _ => response(404, "not found"),
        }
    });
    struct FlagSink(Arc<AtomicBool>);
    #[async_trait(?Send)]
    impl WriteSink for FlagSink {
        async fn persist(&self, _write: &SignedWrite) -> Result<(), String> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
    }
    let mut client = signing_client(fake.clone(), None);
    client.set_write_sink(Some(Box::new(FlagSink(persisted))));
    let write = client.begin_write("Nil").await.expect("begin");
    assert!(matches!(
        client.submit_write(&write).await.expect("submit"),
        SubmitOutcome::Sent
    ));
    assert!(seen_at_post.load(Ordering::SeqCst));
    assert_eq!(fake.posts(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_duplicate_post_on_resume_is_accepted() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: json_response(serde_json::json!({ "NotProcessed": { "status": "pooled" } })),
        deploy_reply: response(200, "duplicate deploy"),
        ..Script::default()
    }));
    let fake = scripted(script);
    let (client, _events) = with_sink(fake.clone(), None, false);
    let mut write = client.begin_write("Nil").await.expect("begin");
    write.resumed = true;
    assert!(matches!(
        client.submit_write(&write).await.expect("submit"),
        SubmitOutcome::Sent
    ));
    assert_eq!(fake.posts(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn resuming_a_finalized_write_does_not_post() {
    let script = Arc::new(Mutex::new(Script::default()));
    let fake = scripted(script.clone());
    let (client, _events) = with_sink(fake.clone(), None, false);
    let mut write = client.begin_write("Nil").await.expect("begin");
    let deploy_id = write.deploy_id.clone();
    write.resumed = true;
    {
        let mut script = script.lock().expect("script");
        script.deploy_status = json_response(deploy_status_success(BLOCK, 5, 7));
        script.block = Some(block_body(BLOCK, 5, &deploy_id, 10));
    }
    let outcome = client.submit_write(&write).await.expect("submit");
    assert!(matches!(outcome, SubmitOutcome::AlreadyFinalized(_)));
    assert_eq!(fake.posts(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn an_unreadable_status_on_resume_does_not_post() {
    let script = Arc::new(Mutex::new(Script {
        deploy_status: response(503, "unavailable"),
        ..Script::default()
    }));
    let fake = scripted(script);
    let (client, _events) = with_sink(fake.clone(), None, false);
    let mut write = client.begin_write("Nil").await.expect("begin");
    write.resumed = true;
    let outcome = client.submit_write(&write).await.expect("submit");
    assert!(matches!(outcome, SubmitOutcome::InDoubt(_)));
    assert_eq!(fake.posts(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_phlo_floor_rise_aborts_before_signing_and_post() {
    let script = Arc::new(Mutex::new(Script {
        min_phlo: 5,
        ..Script::default()
    }));
    let fake = scripted(script);
    let (client, events) = with_sink(fake.clone(), None, false);
    let error = client.begin_write("Nil").await.unwrap_err();
    assert!(matches!(
        error,
        SdkError::PriceFloor {
            configured: 1,
            required: 5
        }
    ));
    assert_eq!(fake.posts(), 0);
    assert!(events.lock().expect("events").is_empty());
}
