//! Write-ahead signing, submission and settlement.
//!
//! A write is planned and signed once, persisted through a caller-supplied sink **before**
//! the POST, and then followed by its deploy id. A transport failure, a 503 or a timeout is
//! not a failure: the receipt stays. Only finality of the exact inclusion block, and that
//! block's record of the deploy, decide the outcome.

use rcash_chain::node::DeployStatus;
use rcash_chain::rho_expr::RhoValue;
use rcash_chain::ChainError;
use serde::Serialize;
use serde_json::Value;

use rshare_core::render::check_project_size;

use crate::error::{Result, SdkError};
use crate::http::RawHttp;

/// A signed, serialized deploy. `body` is the exact request body; it is never exposed to
/// JavaScript. A native caller may persist the whole record and resubmit the same bytes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedWrite {
    pub intent_id: String,
    pub deploy_id: String,
    pub term_hash: String,
    pub body: String,
    pub node: String,
    pub genesis: Option<String>,
    pub term_bytes: usize,
    pub anchor: i64,
    pub label: String,
    pub resumed: bool,
}

impl SignedWrite {
    /// The non-secret descriptor a browser sink may store before the POST.
    pub fn descriptor(&self) -> Value {
        serde_json::json!({
            "phase": "persist",
            "id": self.intent_id,
            "title": self.label,
            "deployId": self.deploy_id,
            "node": self.node,
            "genesis": self.genesis,
            "termBytes": self.term_bytes,
            "termHash": self.term_hash,
        })
    }
}

/// Where a receipt is in its life. Only the first two are terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiptStage {
    FinalizedSuccess,
    FinalizedError,
    IncludedUnfinalized,
    NotProcessed,
    Unknown,
    ChainMismatch,
    Inconsistent,
}

/// One observation of a deploy's receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct ReceiptState {
    pub deploy_id: String,
    pub stage: ReceiptStage,
    pub status_text: String,
    pub block_hash: Option<String>,
    pub block_number: Option<i64>,
    pub reply: Option<RhoValue>,
    pub deploy_error: Option<String>,
    pub fee_charged: bool,
    pub fee: Option<i64>,
    pub observed_genesis: Option<String>,
    /// The node answered. A `false` value means the receipt must stay untouched.
    pub reachable: bool,
    pub detail: Option<String>,
}

impl ReceiptState {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self.stage,
            ReceiptStage::FinalizedSuccess | ReceiptStage::FinalizedError
        )
    }

    /// A JSON view for the browser. `RhoValue` has no serde implementation.
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "deployId": self.deploy_id,
            "stage": self.stage,
            "status": self.status_text,
            "blockHash": self.block_hash,
            "blockNumber": self.block_number,
            "reply": self.reply.as_ref().map(RhoValue::to_json),
            "deployError": self.deploy_error,
            "feeCharged": self.fee_charged,
            "fee": self.fee,
            "observedGenesis": self.observed_genesis,
            "reachable": self.reachable,
            "detail": self.detail,
        })
    }
}

/// What happened when a signed write was submitted.
#[derive(Clone, Debug, PartialEq)]
pub enum SubmitOutcome {
    /// The body was accepted by the node (a duplicate counts as accepted).
    Sent,
    /// The deploy had already finalized; nothing was posted.
    AlreadyFinalized(ReceiptState),
    /// The deploy is in a block that is not final; nothing was posted.
    AlreadyIncluded(ReceiptState),
    /// The node could not be read; nothing was posted.
    InDoubt(ReceiptState),
}

/// A durable record of a signed write. The SDK never writes a key or a second signer.
#[async_trait::async_trait(?Send)]
pub trait WriteSink {
    /// Persist before the POST. An error aborts the write; nothing is sent.
    async fn persist(&self, write: &SignedWrite) -> std::result::Result<(), String>;
    /// Called when a definite admission refusal means the receipt can be cleared.
    async fn refused(&self, _deploy_id: &str, _reason: &str) {}
    /// Called only on a terminal settlement.
    async fn settled(&self, _deploy_id: &str, _state: &ReceiptState) {}
}

impl crate::Client {
    /// Plan and sign a write without sending it.
    pub async fn begin_write(&self, term: &str) -> Result<SignedWrite> {
        self.begin_write_labeled(term, "write").await
    }

    /// Plan and sign a write with a label for the pending-write UI.
    pub async fn begin_write_labeled(&self, term: &str, label: &str) -> Result<SignedWrite> {
        check_project_size(term)?;
        let plan = self.node().plan_write(self.phlo_price).await?;
        if plan.phlo_price != self.phlo_price {
            return Err(SdkError::PriceFloor {
                configured: self.phlo_price,
                required: plan.phlo_price,
            });
        }
        let genesis = self.verify_chain(&plan.base).await?;
        let signed = self.inner.sign_term(term, plan.anchor)?;
        let body = serde_json::to_string(&signed.request_body()).map_err(ChainError::from)?;
        let digest = rchain_crypto::hash::blake2b256::hash(term.as_bytes());
        Ok(SignedWrite {
            intent_id: signed.deploy_id.clone(),
            deploy_id: signed.deploy_id,
            term_hash: hex(&digest),
            body,
            node: plan.base,
            genesis,
            term_bytes: term.len(),
            anchor: plan.anchor,
            label: label.to_string(),
            resumed: false,
        })
    }

    /// Submit a signed write with the default sink policy (persist, then post).
    pub async fn submit_write(&self, write: &SignedWrite) -> Result<SubmitOutcome> {
        self.submit_write_inner(write, true).await
    }

    pub(crate) async fn submit_write_inner(
        &self,
        write: &SignedWrite,
        persist: bool,
    ) -> Result<SubmitOutcome> {
        if write.resumed {
            let state = self
                .check_receipt(&write.deploy_id, &write.node, write.genesis.as_deref())
                .await?;
            return match state.stage {
                ReceiptStage::FinalizedSuccess | ReceiptStage::FinalizedError => {
                    Ok(SubmitOutcome::AlreadyFinalized(state))
                }
                ReceiptStage::IncludedUnfinalized => Ok(SubmitOutcome::AlreadyIncluded(state)),
                ReceiptStage::ChainMismatch => Err(SdkError::ChainIdentity {
                    field: "genesis".into(),
                    expected: write.genesis.clone().unwrap_or_default(),
                    observed: state.observed_genesis.clone().unwrap_or_default(),
                }),
                ReceiptStage::Inconsistent => Err(SdkError::Inconsistent {
                    deploy_id: write.deploy_id.clone(),
                    detail: state.detail.clone().unwrap_or_default(),
                }),
                ReceiptStage::NotProcessed => {
                    if !state.reachable {
                        return Ok(SubmitOutcome::InDoubt(state));
                    }
                    self.persist_and_post(write, persist).await
                }
                ReceiptStage::Unknown if !state.reachable => Ok(SubmitOutcome::InDoubt(state)),
                ReceiptStage::Unknown => self.persist_and_post(write, persist).await,
            };
        }
        self.persist_and_post(write, persist).await
    }

    async fn persist_and_post(&self, write: &SignedWrite, persist: bool) -> Result<SubmitOutcome> {
        if persist {
            // A native caller may run without a sink; a browser always installs one. When a
            // sink is present its failure is fatal: nothing is posted without a receipt.
            if let Some(sink) = self.sink.as_ref() {
                sink.persist(write).await.map_err(SdkError::WriteSink)?;
            }
        }
        // First binding wins: a retry of the same signed bytes can never move to another
        // node.
        self.node().bind_write(&write.deploy_id, &write.node);
        let result = self
            .node()
            .deploy_body_on(&write.node, &write.body, &write.deploy_id, write.term_bytes)
            .await;
        match result {
            Ok(()) | Err(ChainError::Duplicate { .. }) => Ok(SubmitOutcome::Sent),
            Err(error) if definite_refusal(&error) => {
                if persist {
                    if let Some(sink) = self.sink.as_ref() {
                        sink.refused(&write.deploy_id, &error.to_string()).await;
                    }
                }
                Err(error.into())
            }
            Err(ChainError::Transport(reason)) => Err(SdkError::Unknown {
                deploy_id: write.deploy_id.clone(),
                last: reason,
                block_hash: None,
                block_number: None,
            }),
            Err(ChainError::RateLimited { body, .. })
            | Err(ChainError::Unavailable { body, .. }) => Err(SdkError::Unknown {
                deploy_id: write.deploy_id.clone(),
                last: body,
                block_hash: None,
                block_number: None,
            }),
            Err(error) => Err(error.into()),
        }
    }

    /// One read-only look at a deploy id. Never posts and never deletes anything.
    pub async fn check_receipt(
        &self,
        deploy_id: &str,
        node: &str,
        expected_genesis: Option<&str>,
    ) -> Result<ReceiptState> {
        let http = RawHttp::new(self.probe.clone());
        let mut state = ReceiptState {
            deploy_id: deploy_id.to_string(),
            stage: ReceiptStage::Unknown,
            status_text: String::new(),
            block_hash: None,
            block_number: None,
            reply: None,
            deploy_error: None,
            fee_charged: false,
            fee: None,
            observed_genesis: None,
            reachable: false,
            detail: None,
        };

        // A reset chain must never clear a receipt. Check identity before anything else.
        if let Some(expected) = expected_genesis {
            match observed_genesis(&http, node).await {
                Ok(observed) => {
                    state.observed_genesis = Some(observed.clone());
                    if !expected.eq_ignore_ascii_case(&observed) {
                        state.stage = ReceiptStage::ChainMismatch;
                        state.status_text = "different chain".into();
                        return Ok(state);
                    }
                }
                Err(error) => return Ok(unknown_from(error, state)),
            }
        }

        let value = match http
            .get_json(node, &format!("/api/v1/deploy-status/{deploy_id}"))
            .await
        {
            Ok(value) => value,
            Err(SdkError::Chain(ChainError::Http { status: 404, .. })) => {
                state.stage = ReceiptStage::NotProcessed;
                state.status_text = "not found".into();
                state.reachable = true;
                return Ok(state);
            }
            Err(error) => return Ok(unknown_from(error, state)),
        };
        let status: DeployStatus =
            serde_json::from_value(value).map_err(|error| SdkError::Inconsistent {
                deploy_id: deploy_id.to_string(),
                detail: format!("deploy-status: {error}"),
            })?;
        state.reachable = true;
        state.status_text = status.status_text().to_string();

        let Some(block) = status.block() else {
            state.stage = ReceiptStage::NotProcessed;
            return Ok(state);
        };
        state.block_hash = Some(block.block_hash.clone());
        state.block_number = Some(block.block_number);

        let finalized = match http
            .get_json(node, &format!("/api/is-finalized/{}", block.block_hash))
            .await
        {
            Ok(Value::Bool(finalized)) => finalized,
            Ok(other) => return Ok(inconsistent(state, format!("is-finalized: {other}"))),
            Err(error) => return Ok(unknown_from(error, state)),
        };
        if !finalized {
            state.stage = ReceiptStage::IncludedUnfinalized;
            return Ok(state);
        }

        // Read the block and require it to be the same inclusion block before trusting its
        // deploy list or its result.
        let block_json = match http
            .get_json(node, &format!("/api/v1/block/{}", block.block_hash))
            .await
        {
            Ok(value) => value,
            Err(error) => return Ok(unknown_from(error, state)),
        };
        let info = block_json.get("blockInfo").unwrap_or(&block_json);
        let same_hash = info
            .get("blockHash")
            .and_then(Value::as_str)
            .map(|hash| hash.eq_ignore_ascii_case(&block.block_hash))
            .unwrap_or(false);
        let same_number =
            info.get("blockNumber").and_then(Value::as_i64) == Some(block.block_number);
        if !same_hash || !same_number {
            return Ok(inconsistent(
                state,
                "the block response does not match the inclusion block".into(),
            ));
        }
        let Some(entry) = block_json
            .get("deploys")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter().find(|row| {
                    row.get("sig")
                        .and_then(Value::as_str)
                        .map(|sig| sig.eq_ignore_ascii_case(deploy_id))
                        .unwrap_or(false)
                })
            })
        else {
            return Ok(inconsistent(
                state,
                "the inclusion block does not list this deploy".into(),
            ));
        };
        state.fee_charged = true;
        state.fee = entry
            .get("cost")
            .and_then(Value::as_i64)
            .filter(|cost| *cost >= 0);

        match status {
            DeployStatus::ProcessedWithSuccess { deploy_result, .. } => {
                state.stage = ReceiptStage::FinalizedSuccess;
                if let Some(first) = deploy_result.first() {
                    match RhoValue::decode(first) {
                        Ok(value) => state.reply = Some(value),
                        Err(error) => state.detail = Some(format!("reply decode: {error}")),
                    }
                }
            }
            DeployStatus::ProcessedWithError { deploy_error, .. } => {
                state.stage = ReceiptStage::FinalizedError;
                state.deploy_error = Some(deploy_error);
            }
            DeployStatus::NotProcessed { status } => {
                // The status changed between the block read and now. Keep the receipt.
                state.stage = ReceiptStage::NotProcessed;
                state.detail = Some(format!("status changed during settlement: {status}"));
            }
        }

        if state.is_terminal() {
            if let Some(sink) = self.sink.as_ref() {
                sink.settled(deploy_id, &state).await;
            }
        }
        Ok(state)
    }

    /// Wait for the deploy to be processed, then for its block to finalize, then read the
    /// receipt once. Timeouts keep the receipt: the returned state is not terminal.
    pub async fn await_settlement(
        &self,
        deploy_id: &str,
        node: &str,
        expected_genesis: Option<&str>,
    ) -> Result<ReceiptState> {
        match self.node().wait_processed(deploy_id, self.poll).await {
            Ok(status) => {
                if let Some(block) = status.block() {
                    let _ = self
                        .node()
                        .wait_finalized(&block.block_hash, self.poll)
                        .await;
                }
            }
            Err(ChainError::StillUnknown { last, .. }) => {
                return Ok(unknown_receipt(deploy_id, last));
            }
            Err(error) => return Ok(unknown_receipt(deploy_id, error.to_string())),
        }
        self.check_receipt(deploy_id, node, expected_genesis).await
    }

    /// Sign, persist, submit and await settlement. Used by every typed write.
    pub(crate) async fn execute_write(
        &self,
        term: &str,
        label: &str,
        persist: bool,
    ) -> Result<crate::wire::DeployReceipt> {
        let write = self.begin_write_labeled(term, label).await?;
        match self.submit_write_inner(&write, persist).await? {
            SubmitOutcome::Sent => {}
            SubmitOutcome::AlreadyFinalized(state) => return finish(write, state),
            SubmitOutcome::AlreadyIncluded(state) | SubmitOutcome::InDoubt(state) => {
                return Err(SdkError::Unknown {
                    deploy_id: state.deploy_id,
                    last: state.status_text,
                    block_hash: state.block_hash,
                    block_number: state.block_number,
                })
            }
        }
        let state = self
            .await_settlement(&write.deploy_id, &write.node, write.genesis.as_deref())
            .await?;
        finish(write, state)
    }
}

fn finish(write: SignedWrite, state: ReceiptState) -> Result<crate::wire::DeployReceipt> {
    match state.stage {
        ReceiptStage::FinalizedSuccess => Ok(crate::wire::DeployReceipt {
            deploy_id: write.deploy_id,
            finalized: true,
            block_hash: state.block_hash,
            block_number: state.block_number.unwrap_or_default(),
            term_bytes: write.term_bytes,
            status_text: state.status_text,
            reply: state.reply,
            fee: state.fee,
        }),
        ReceiptStage::FinalizedError => Err(SdkError::DeployFailed {
            error: state.deploy_error.unwrap_or_else(|| "deploy failed".into()),
            block_hash: state.block_hash,
        }),
        ReceiptStage::ChainMismatch => Err(SdkError::ChainIdentity {
            field: "genesis".into(),
            expected: write.genesis.unwrap_or_default(),
            observed: state.observed_genesis.unwrap_or_default(),
        }),
        ReceiptStage::Inconsistent => Err(SdkError::Inconsistent {
            deploy_id: write.deploy_id,
            detail: state.detail.unwrap_or_default(),
        }),
        _ => Err(SdkError::Unknown {
            deploy_id: write.deploy_id,
            last: state.status_text,
            block_hash: state.block_hash,
            block_number: state.block_number,
        }),
    }
}

async fn observed_genesis(http: &RawHttp, node: &str) -> Result<String> {
    let blocks = http.get_json(node, "/api/blocks/0/0").await?;
    blocks
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("blockNumber").and_then(Value::as_i64) == Some(0))
        })
        .and_then(|row| row.get("blockHash").and_then(Value::as_str))
        .map(str::to_string)
        .ok_or_else(|| SdkError::ChainIdentity {
            field: "genesis".into(),
            expected: "a height-zero block".into(),
            observed: "none".into(),
        })
}

fn definite_refusal(error: &ChainError) -> bool {
    matches!(
        error,
        ChainError::AdmissionRefused { .. }
            | ChainError::DeployRejected(_)
            | ChainError::TermTooLarge { .. }
    )
}

fn unknown_receipt(deploy_id: &str, last: String) -> ReceiptState {
    ReceiptState {
        deploy_id: deploy_id.to_string(),
        stage: ReceiptStage::Unknown,
        status_text: last,
        block_hash: None,
        block_number: None,
        reply: None,
        deploy_error: None,
        fee_charged: false,
        fee: None,
        observed_genesis: None,
        reachable: false,
        detail: None,
    }
}

fn unknown_from(error: SdkError, mut state: ReceiptState) -> ReceiptState {
    state.stage = ReceiptStage::Unknown;
    state.status_text = error.to_string();
    state.reachable = false;
    state
}

fn inconsistent(mut state: ReceiptState, detail: String) -> ReceiptState {
    state.stage = ReceiptStage::Inconsistent;
    state.detail = Some(detail);
    state
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
