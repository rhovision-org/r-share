#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

//! Diagnostic only: real signed HTTP deploy against a fresh source-pinned local node.
//! The Root URI is a fixture placeholder; this does not exercise installed business contracts.

use std::path::PathBuf;

use rcash_chain::poll::PollPolicy;
use rcash_chain::rho_expr::RhoValue;
use rcash_chain::{ChainError, ChainIdentity, GenesisHash, KeyPair};
use serde_json::json;

use crate::{wire, Client, Manifest, SdkError};

const NODE: &str = "http://127.0.0.1:40403";

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the explicit disposable current-D1 qualification job"]
async fn reviewed_chain_signing_and_receipt() {
    assert_eq!(std::env::var("RSHARE_D1_LOCAL_QUALIFY").as_deref(), Ok("1"));
    let evidence = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/d1-runtime");
    let manifest = Manifest::from_json(
        &std::fs::read_to_string(evidence.join("local-manifest.json")).unwrap(),
    )
    .unwrap();
    let pin = manifest.chain_identity.as_ref().unwrap();
    let genesis = GenesisHash::parse_hex(&pin.genesis_block_hash).unwrap();
    let identity = ChainIdentity::new(
        Some(pin.network_id.clone()),
        pin.shard_id.clone(),
        genesis,
    )
    .unwrap();
    let client = Client::new(NODE, manifest.clone(), KeyPair::generate().unwrap()).unwrap();
    let shards = client.node().shards().await.unwrap();
    assert_eq!(
        shards.genesis_for(NODE, &identity.shard_id).unwrap(),
        genesis
    );

    // Fresh synthetic key, loopback-only devnet faucet. Confirm the transfer itself
    // reached verified finality before attempting the actual signed r-share path.
    let address = client.address().unwrap();
    let faucet = client.node().faucet(&address).await.unwrap();
    assert_eq!(faucet["to"].as_str(), Some(address.as_str()));
    assert_eq!(faucet["amount"].as_i64(), Some(30_000_000));
    assert_eq!(faucet.get("deployError"), Some(&serde_json::Value::Null));
    let faucet_id = faucet["deployId"].as_str().unwrap();
    let faucet_status = client
        .node()
        .wait_processed(faucet_id, PollPolicy::default())
        .await
        .unwrap();
    assert!(faucet_status.is_success());
    let funded = client
        .node()
        .verify_inclusion(
            faucet_id,
            &faucet_status,
            Some(&identity),
            PollPolicy::default(),
        )
        .await
        .unwrap();
    assert!(!funded.errored);

    let term = r#"new deployId(`rho:rchain:deployId`) in {
        deployId!("rshare-d1-receipt")
    }"#;
    let receipt = wire::deploy_receipt(&client.inner, term).await.unwrap();
    assert!(receipt.finalized);
    assert_eq!(
        receipt.reply.as_ref().and_then(RhoValue::as_str),
        Some("rshare-d1-receipt")
    );
    // Independent read of the receipt's exact deploy id and inclusion.
    let status = client
        .node()
        .deploy_status(&receipt.deploy_id)
        .await
        .unwrap();
    let inclusion = client
        .node()
        .verify_inclusion(
            &receipt.deploy_id,
            &status,
            Some(&identity),
            PollPolicy::default(),
        )
        .await
        .unwrap();
    assert!(!inclusion.errored);
    assert_eq!(inclusion.genesis_hash, Some(genesis));
    assert_eq!(inclusion.shard_id, identity.shard_id);
    assert_eq!(
        receipt.block_hash.as_deref(),
        Some(inclusion.block_hash.as_str())
    );
    assert_eq!(receipt.block_number, inclusion.block_number);

    // Exact same shard and network, wrong genesis. The upstream planner must reject
    // before signing or POST; generic failures, including insufficient funds, do not pass.
    let mut wrong = *genesis.as_bytes();
    wrong[0] ^= 1;
    let wrong = GenesisHash::from_bytes(wrong);
    let mut wrong_manifest = manifest;
    wrong_manifest
        .chain_identity
        .as_mut()
        .unwrap()
        .genesis_block_hash = wrong.to_hex();
    let wrong_client =
        Client::new(NODE, wrong_manifest, KeyPair::generate().unwrap()).unwrap();
    let err = wire::deploy_receipt(&wrong_client.inner, term)
        .await
        .unwrap_err();
    match err {
        SdkError::Chain(ChainError::GenesisMismatch {
            expected, actual, ..
        }) => {
            assert_eq!(expected, wrong.to_hex());
            assert_eq!(actual, genesis.to_hex());
        }
        other => panic!("expected exact genesis mismatch, got {other}"),
    }

    std::fs::write(
        evidence.join("receipt.json"),
        serde_json::to_string_pretty(&json!({
            "scope": "r-share signer and verified receipt transport only",
            "network_id": identity.network_id,
            "shard_id": identity.shard_id,
            "genesis_hash": genesis.to_hex(),
            "faucet_deploy_id": faucet_id,
            "faucet_finalized_block": funded.block_hash,
            "deploy_id": receipt.deploy_id,
            "block_hash": inclusion.block_hash,
            "block_number": inclusion.block_number,
            "finalized": receipt.finalized,
            "reply": "rshare-d1-receipt",
            "wrong_genesis": wrong.to_hex(),
            "wrong_genesis_refused": true
        }))
        .unwrap(),
    )
    .unwrap();
}
