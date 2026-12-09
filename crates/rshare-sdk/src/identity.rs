//! Chain identity probing and pin comparison.
//!
//! A manifest may pin the network, shard, genesis and node build an install was made
//! against. Before signing, a client that carries a pin compares the node's live identity
//! with it and refuses on any difference. This does not domain-separate the signature —
//! the pinned r-cash signer still signs plain `DeployData` — but it stops a write from
//! being prepared for a reset or unrelated chain.

use serde_json::Value;

use rshare_core::ChainPin;

use crate::error::{Result, SdkError};
use crate::http::RawHttp;

/// What a node reports about its chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainIdentity {
    pub network_id: Option<String>,
    pub shard_id: String,
    /// The shard the node serves over its primary HTTP surface, when it reports one.
    pub primary_shard: Option<String>,
    pub genesis_block_hash: String,
    pub node_version: Option<String>,
}

/// Probe status, shards and block zero.
///
/// `/api/v1/shards` at the pinned rholo revisions reports no per-shard `genesisHash`, so
/// the height-zero block is authoritative. The block is used only when it belongs to the
/// selected shard, and it must carry an actual `blockNumber == 0`.
pub(crate) async fn probe_chain(node: &str, http: &RawHttp) -> Result<ChainIdentity> {
    let status = http.get_json(node, "/api/v1/status").await?;
    let shard_id = field(&status, "shardId").ok_or_else(|| SdkError::ChainIdentity {
        field: "shardId".into(),
        expected: "a reported shard".into(),
        observed: "none".into(),
    })?;
    let network_id = field(&status, "networkId");
    let node_version = status
        .get("version")
        .and_then(|version| field(version, "node"));

    // The shard list is advisory: an older node may not publish it. When it does, its
    // primary shard is the only one whose genesis the primary HTTP port can vouch for.
    let mut primary_shard = None;
    let mut shard_genesis = None;
    if let Ok(shards) = http.get_json(node, "/api/v1/shards").await {
        primary_shard = field(&shards, "primaryShard");
        if let Some(rows) = shards.get("shards").and_then(Value::as_array) {
            for row in rows {
                if field(row, "shardId").as_deref() == Some(shard_id.as_str()) {
                    shard_genesis = field(row, "genesisHash");
                    break;
                }
            }
        }
    }

    let blocks = http.get_json(node, "/api/blocks/0/0").await?;
    let block = blocks
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("blockNumber").and_then(Value::as_i64) == Some(0))
        })
        .ok_or_else(|| SdkError::ChainIdentity {
            field: "genesis".into(),
            expected: "a height-zero block".into(),
            observed: "none".into(),
        })?;
    let genesis = field(block, "blockHash").ok_or_else(|| SdkError::ChainIdentity {
        field: "genesis".into(),
        expected: "a block hash".into(),
        observed: "none".into(),
    })?;
    if let Some(block_shard) = field(block, "shardId") {
        if block_shard != shard_id {
            return Err(SdkError::ChainIdentity {
                field: "shardId".into(),
                expected: shard_id,
                observed: block_shard,
            });
        }
    }
    if let Some(reported) = shard_genesis {
        if !reported.eq_ignore_ascii_case(&genesis) {
            return Err(SdkError::ChainIdentity {
                field: "genesis".into(),
                expected: genesis,
                observed: reported,
            });
        }
    }

    Ok(ChainIdentity {
        network_id,
        shard_id,
        primary_shard,
        genesis_block_hash: genesis,
        node_version,
    })
}

/// Compare the live identity with the pin and the selected shard. Every present pin field
/// must match; a field the node cannot report counts as a mismatch.
pub(crate) fn compare_chain(
    pin: &ChainPin,
    selected_shard: &str,
    observed: &ChainIdentity,
) -> Result<()> {
    if let Some(primary) = &observed.primary_shard {
        if primary != selected_shard {
            return Err(SdkError::ChainIdentity {
                field: "shardId".into(),
                expected: selected_shard.to_string(),
                observed: primary.clone(),
            });
        }
    }
    if let Some(expected) = &pin.shard_id {
        if expected != &observed.shard_id {
            return Err(SdkError::ChainIdentity {
                field: "shardId".into(),
                expected: expected.clone(),
                observed: observed.shard_id.clone(),
            });
        }
    }
    if let Some(expected) = &pin.network_id {
        match &observed.network_id {
            Some(actual) if actual == expected => {}
            other => {
                return Err(SdkError::ChainIdentity {
                    field: "networkId".into(),
                    expected: expected.clone(),
                    observed: other.clone().unwrap_or_else(|| "none".into()),
                })
            }
        }
    }
    if let Some(expected) = &pin.genesis_block_hash {
        if !expected.eq_ignore_ascii_case(&observed.genesis_block_hash) {
            return Err(SdkError::ChainIdentity {
                field: "genesis".into(),
                expected: expected.clone(),
                observed: observed.genesis_block_hash.clone(),
            });
        }
    }
    if let Some(expected) = &pin.node_version {
        match &observed.node_version {
            Some(actual) if actual == expected => {}
            other => {
                return Err(SdkError::ChainIdentity {
                    field: "nodeVersion".into(),
                    expected: expected.clone(),
                    observed: other.clone().unwrap_or_else(|| "none".into()),
                })
            }
        }
    }
    Ok(())
}

fn field(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_string)
}
