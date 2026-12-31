//! Explore/deploy glue and Rholang call templates.
//!
//! Read terms reply on the first `new`-bound name because that is what
//! `explore-deploy` captures. Signed terms reply on `rho:rchain:deployId`.

use rcash_chain::node::DeployStatus;
use rcash_chain::rho_expr::{Reply, RhoValue};
use rcash_chain::{ChainIdentity, SigningPolicy};
use rcash_sdk::{Client as RcashClient, DeployOutcome};

use rshare_core::render::{check_project_size, quote_string};
use rshare_core::{ComponentKey, RegistryUri};

use crate::error::{DecodeKind, Result, SdkError};

/// Where a value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadSource {
    Explore,
    SignedDeploy,
}

/// Metadata attached to every read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadMeta {
    pub at_height: i64,
    pub block_hash: String,
    pub source: ReadSource,
    pub deploy_id: Option<String>,
}

/// A read value and its provenance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read<T> {
    pub value: T,
    pub meta: ReadMeta,
}

/// A deploy's receipt. A finalized successful deploy is not yet a success: the caller
/// must check the protocol reply.
#[derive(Clone, Debug, PartialEq)]
pub struct DeployReceipt {
    pub deploy_id: String,
    pub finalized: bool,
    pub block_hash: Option<String>,
    pub block_number: i64,
    pub term_bytes: usize,
    pub status_text: String,
    pub reply: Option<RhoValue>,
}

/// Build an explore-term call to a capability.
///
/// `args` are already-rendered Rholang expressions.
pub fn call_term(uri: &RegistryUri, arm: &str, args: &[String]) -> Result<String> {
    let arm = quote_string(arm)?;
    let args = render_args(args);
    let term = format!(
        "new reply, rl(`rho:registry:lookup`), capabilityCh, resultCh in {{ \
         rl!(`{uri}`, *capabilityCh) | \
         for (capability <- capabilityCh) {{ \
         capability!({arm}{args}, *resultCh) | \
         for (@replyValue <- resultCh) {{ reply!(replyValue) }} }} }}"
    );
    check_project_size(&term)?;
    Ok(term)
}

/// Build a signed call to a capability. The reply goes to `deployId`.
pub fn call_term_signed(uri: &RegistryUri, arm: &str, args: &[String]) -> Result<String> {
    let arm = quote_string(arm)?;
    let args = render_args(args);
    let term = format!(
        "new rl(`rho:registry:lookup`), capabilityCh, resultCh, \
         deployerId(`rho:rchain:deployerId`), deployId(`rho:rchain:deployId`) in {{ \
         rl!(`{uri}`, *capabilityCh) | \
         for (capability <- capabilityCh) {{ \
         capability!({arm}{args}, *resultCh) | \
         for (@replyValue <- resultCh) {{ deployId!(replyValue) }} }} }}"
    );
    check_project_size(&term)?;
    Ok(term)
}

/// Build a native REV vault balance read.
pub fn native_rev_balance_term(address: &str) -> Result<String> {
    let address = quote_string(address)?;
    let term = format!(
        "new reply, revVault(`rho:rchain:revVault`), resultCh in {{ \
         revVault!(\"getBalance\", {address}, *resultCh) | \
         for (@balance <- resultCh) {{ reply!(balance) }} }}"
    );
    check_project_size(&term)?;
    Ok(term)
}

/// Build a Root `resolve` read.
pub fn resolve_term(root: &RegistryUri, key: ComponentKey) -> Result<String> {
    call_term(
        root,
        "resolve",
        &[quote_string(key.as_str())?, "1".to_string()],
    )
}

/// Build a Root `resolveMany` read.
pub fn resolve_many_term(root: &RegistryUri, keys: &[ComponentKey]) -> Result<String> {
    let keys = keys
        .iter()
        .map(|key| quote_string(key.as_str()).map_err(SdkError::from))
        .collect::<Result<Vec<_>>>()?;
    call_term(
        root,
        "resolveMany",
        &[format!("[{}]", keys.join(", ")), "1".to_string()],
    )
}

fn render_args(args: &[String]) -> String {
    if args.is_empty() {
        String::new()
    } else {
        format!(", {}", args.join(", "))
    }
}

/// Run a public read and decode its value.
pub async fn explore_value(client: &RcashClient, term: &str) -> Result<(RhoValue, ReadMeta)> {
    let response = client.node().explore(term).await?;
    let first = response
        .expr
        .first()
        .ok_or_else(|| SdkError::decode("explore-deploy", "reply", DecodeKind::Missing))?;
    let value = RhoValue::decode(first)?;
    Ok((
        value,
        ReadMeta {
            at_height: response.block.block_number,
            block_hash: response.block.block_hash,
            source: ReadSource::Explore,
            deploy_id: None,
        },
    ))
}

/// Sign, submit and wait for a deploy. Returns the receipt even when it carries no reply.
pub async fn deploy_receipt(client: &RcashClient, term: &str) -> Result<DeployReceipt> {
    check_project_size(term)?;
    let SigningPolicy::DomainV1 {
        expected: Some(identity),
    } = client.signing_policy()
    else {
        return Err(rshare_core::RshareError::Manifest(
            "signed deploy requires a reviewed chain_identity".into(),
        )
        .into());
    };
    if identity
        .network_id
        .as_ref()
        .is_none_or(|id| id.trim().is_empty())
    {
        return Err(rshare_core::RshareError::Manifest(
            "signed deploy requires a reviewed networkId".into(),
        )
        .into());
    }
    let outcome = client.deploy_term(term).await?;
    receipt_from_outcome(outcome, term.len(), identity)
}

fn receipt_from_outcome(
    outcome: DeployOutcome,
    term_bytes: usize,
    identity: &ChainIdentity,
) -> Result<DeployReceipt> {
    let status_text = outcome.status.status_text();
    let Some(inclusion) = outcome.inclusion.as_ref().filter(|_| outcome.finalized) else {
        return Err(SdkError::Unknown {
            deploy_id: outcome.deploy_id,
            last: format!("no verified finalized inclusion: {status_text}"),
        });
    };
    if inclusion.genesis_hash != Some(identity.genesis_hash)
        || inclusion.shard_id != identity.shard_id
    {
        return Err(SdkError::Unknown {
            deploy_id: outcome.deploy_id,
            last: "finalized inclusion does not match reviewed chain_identity".into(),
        });
    }
    if outcome.status.block().is_none_or(|block| {
        block.block_hash != inclusion.block_hash || block.block_number != inclusion.block_number
    }) {
        return Err(SdkError::Unknown {
            deploy_id: outcome.deploy_id,
            last: "provisional status contradicts verified finalized inclusion".into(),
        });
    }
    let block_hash = Some(inclusion.block_hash.clone());
    let block_number = inclusion.block_number;
    if inclusion.errored {
        return Err(SdkError::DeployFailed {
            error: inclusion
                .system_deploy_error
                .clone()
                .unwrap_or_else(|| "verified finalized inclusion records a deploy error".into()),
            block_hash,
        });
    }
    let reply = match &outcome.status {
        DeployStatus::ProcessedWithSuccess { deploy_result, .. } => {
            deploy_result.first().map(RhoValue::decode).transpose()?
        }
        DeployStatus::ProcessedWithError {
            deploy_error,
            block,
        } => {
            return Err(SdkError::DeployFailed {
                error: deploy_error.clone(),
                block_hash: Some(block.block_hash.clone()),
            })
        }
        DeployStatus::NotProcessed { status } => {
            return Err(SdkError::Unknown {
                deploy_id: outcome.deploy_id,
                last: status.clone(),
            })
        }
    };
    Ok(DeployReceipt {
        deploy_id: outcome.deploy_id,
        finalized: true,
        block_hash,
        block_number,
        term_bytes,
        status_text,
        reply,
    })
}

/// Decode the protocol `(true, ...)` / `(false, reason)` convention.
pub fn decode_reply(value: &RhoValue) -> Result<Vec<RhoValue>> {
    match Reply::from_value(value)? {
        Reply::Ok(values) => Ok(values),
        Reply::Refused(reason) => Err(SdkError::refused(reason)),
    }
}

/// Decode a reply that may legitimately be a refusal (for probes and previews).
pub fn decode_reply_or_refusal(
    value: &RhoValue,
) -> Result<std::result::Result<Vec<RhoValue>, String>> {
    match Reply::from_value(value)? {
        Reply::Ok(values) => Ok(Ok(values)),
        Reply::Refused(reason) => Ok(Err(reason)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri() -> RegistryUri {
        RegistryUri::new("rho:id:abc123").unwrap()
    }

    #[test]
    fn receipt_requires_verified_inclusion_on_the_reviewed_chain() {
        use rcash_chain::node::{BlockInfo, VerifiedInclusion};
        use rcash_chain::GenesisHash;

        let genesis = GenesisHash::parse_hex(&"ab".repeat(32)).unwrap();
        let identity = ChainIdentity::new(Some("fixture".into()), "/fixture", genesis).unwrap();
        let status = DeployStatus::ProcessedWithSuccess {
            deploy_result: vec![],
            block: BlockInfo {
                block_hash: "verified".into(),
                block_number: 8,
                shard_id: "/fixture".into(),
                timestamp: 0,
            },
        };
        let included = VerifiedInclusion {
            block_hash: "verified".into(),
            block_number: 8,
            shard_id: "/fixture".into(),
            genesis_hash: Some(genesis),
            errored: false,
            system_deploy_error: None,
        };
        let outcome = |inclusion| DeployOutcome {
            deploy_id: "fixture-id".into(),
            status: status.clone(),
            finalized: true,
            inclusion,
        };
        assert!(matches!(
            receipt_from_outcome(outcome(None), 1, &identity),
            Err(SdkError::Unknown { .. })
        ));
        let mut wrong = included.clone();
        wrong.genesis_hash = Some(GenesisHash::parse_hex(&"cd".repeat(32)).unwrap());
        assert!(matches!(
            receipt_from_outcome(outcome(Some(wrong)), 1, &identity),
            Err(SdkError::Unknown { .. })
        ));
        let mut wrong = included.clone();
        wrong.shard_id = "/other".into();
        assert!(matches!(
            receipt_from_outcome(outcome(Some(wrong)), 1, &identity),
            Err(SdkError::Unknown { .. })
        ));
        let mut wrong = included.clone();
        wrong.block_hash = "other-block".into();
        assert!(matches!(
            receipt_from_outcome(outcome(Some(wrong)), 1, &identity),
            Err(SdkError::Unknown { .. })
        ));
        let mut failed = included.clone();
        failed.errored = true;
        assert!(matches!(
            receipt_from_outcome(outcome(Some(failed)), 1, &identity),
            Err(SdkError::DeployFailed { .. })
        ));
        let receipt = receipt_from_outcome(outcome(Some(included)), 1, &identity).unwrap();
        assert_eq!(receipt.block_hash.as_deref(), Some("verified"));
        assert_eq!(receipt.block_number, 8);
    }

    #[test]
    fn explore_terms_reply_on_the_first_private_name() {
        let term = call_term(&uri(), "info", &[]).unwrap();
        assert!(term.starts_with("new reply,"));
        assert!(term.contains("capability!(\"info\", *resultCh)"));
        assert!(term.contains("reply!(replyValue)"));
        assert!(!term.contains("deployId"));
    }

    #[test]
    fn signed_terms_reply_on_the_deploy_id() {
        let term = call_term_signed(&uri(), "activate", &["*deployerId".into()]).unwrap();
        assert!(term.contains("deployId(`rho:rchain:deployId`)"));
        assert!(term.contains("deployId!(replyValue)"));
    }

    #[test]
    fn resolve_many_renders_every_key() {
        let term = resolve_many_term(&uri(), &[ComponentKey::Terms, ComponentKey::Remedy]).unwrap();
        assert!(term.contains("\"component:terms\""));
        assert!(term.contains("\"component:remedy\""));
    }
}
