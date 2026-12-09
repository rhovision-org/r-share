# Client write safety

> **Status:** Implemented in the Rust SDK, WASM facade and reference web app, with offline
> regression tests. Finalized success still needs an acceptance run on the pinned devnet
> (see [Verification record](verification.md)).

A contract can be correct and the client still unsafe. This chapter is the write protocol
every r-share client follows: plan, sign once, persist a receipt **before** sending, follow
the deploy id, and decide the outcome only from finality of the exact inclusion block. It
generalises the hardening in rhogov #143–#145 to any app that writes to rholo.

## Receipt before send

1. Read the node's status and plan a write. Refuse if the node's phlo floor is above the
   price this client signs at; raising the price silently would make the signed bytes
   unadmittable.
2. Compare the node's live chain identity with the manifest pin. A mismatch stops the
   write **before signing**.
3. Sign once. The deploy id is the hex of the DER signature; the body embeds the term.
4. Hand a redacted receipt `{deployId, node, genesis, termBytes, termHash}` to the caller's
   sink and wait for it to commit. If the sink fails, nothing is posted.
5. POST the identical body. A duplicate is accepted; a definite admission refusal clears
   the receipt; a transport error, 429, 503 or timeout keeps it.

The receipt is `{id, title, node, genesis, deployId, createdAt, termBytes, termHash}`. It
never holds the key or the term. A native caller may persist the full signed body and
resubmit **the same bytes**; the browser deliberately does not retain the body and is
check-only after a reload.

## The write state table

```
Fresh ─▶ Signed ─▶ Persisted ─▶ Posted ─┬─▶ notProcessed      keep, may post again
                                        ├─▶ includedUnfinalized keep, block known
                                        ├─▶ unknown            keep, node unreadable
                                        ├─▶ inconsistent       keep, never clear
                                        ├─▶ chainMismatch      keep, wrong chain
                                        └─▶ finalizedSuccess / finalizedError  terminal
```

| Stage | Meaning | What clears the receipt |
|---|---|---|
| `notProcessed` | The node has no block for the deploy yet. | Nothing. Check again. |
| `includedUnfinalized` | A block contains it; the block is not final. | Nothing. Keep its hash and height. |
| `unknown` | The status read failed (transport, 429, 503). | Nothing. Do not resubmit blindly. |
| `inconsistent` | The node's block does not list the deploy, or its hash/height disagrees. | Nothing. Treat as a bug or a hostile node. |
| `chainMismatch` | The node's genesis differs from the receipt's. | Nothing. Check the original network. |
| `finalizedSuccess` | Final, and the reply is `(true, …)`. | The receipt may be deleted. |
| `finalizedError` | Final, the deploy reverted, and phlo was charged. | The receipt may be deleted after reporting the fee. |

Only the last two are terminal. A timeout is not failure, and a processed deploy is not
success.

## Ambiguity classification

| Response | Meaning | Action |
|---|---|---|
| 2xx after POST | Admitted (or already known). | Follow the deploy id. |
| `Duplicate` | These exact bytes are known. | Treat as admitted; do not re-sign. |
| `AdmissionRefused`, `DeployRejected`, term too large | Definite refusal. | Clear the receipt; the same bytes will not work. |
| Transport error, 429, 503, timeout | May have been carried. | Keep the receipt; check the original deploy id. |

Never derive a new deploy id for the same user intent. A new intent is a new operation id
passed **into the term**; the deploy id is derived from the signed bytes, so re-signing the
same intent produces a different deploy id and can double-apply the effect.

## Execution is not completion

Reading `processedWithSuccess` is not the end. The authoritative sequence is:

1. Read `GET /api/v1/deploy-status/{deployId}` and take the inclusion block hash and
   height from it.
2. Read `GET /api/is-finalized/{blockHash}`. If false, stop at `includedUnfinalized`.
3. Read `GET /api/v1/block/{blockHash}`. Require its `blockInfo.blockHash` and
   `blockNumber` to equal the status values, and require a `deploys[]` entry whose `sig`
   equals the deploy id. Otherwise `inconsistent`.
4. Only now decode the result. The block's `deploys[].cost` is the phlo charged, including
   on a finalized error.

A finalized error is terminal and reports its fee. A missing reply is a decode problem, not
permission to retry.

## Exactly once

- Keep one receipt per signed intent, keyed by deploy id.
- Resubmit only the identical body, and only after the node answered that the deploy is
  still pooled or unknown. `Duplicate` counts as accepted.
- If the signed body is unavailable (the browser), never resubmit. Offer a read-only check
  and a new intent with a new operation id only after the receipt is resolved.
- Clear a receipt only on a terminal settlement **for the same genesis**.

## Chain identity pinning

A manifest may carry:

```json
"chain": {
  "network_id": "…", "shard_id": "/root",
  "genesis_block_hash": "…", "node_version": "…"
}
```

Before signing, the client reads `/api/v1/status`, `/api/v1/shards` and
`/api/blocks/0/0`. Every present pin field must match. The height-zero block must exist and
belong to the selected shard; at the pinned node revisions `/api/v1/shards` reports no
per-shard `genesisHash`, so block zero is authoritative for the primary shard. A missing
height-zero block, a non-primary pinned shard, or a mismatched network, shard, genesis or
node build stops the write. An absent pin skips the probe for backward compatibility;
`harness/install.py` writes a pin for every new install.

## What this is not

- **Not domain-separated signing.** The pinned r-cash signer signs plain `DeployData`. Chain
  pinning stops a write prepared for the wrong chain; it does not bind the signature to the
  genesis. Do not claim D-1 for this client.
- **Not remote binary attestation.** Only `status.version.node` is visible over HTTP. A
  binary hash must be checked locally by the acceptance runner.
- **Not multi-shard.** Non-primary shard genesis cannot be verified over the primary HTTP
  port, so the client refuses to pin a non-primary shard.
- **Not an indexer.** A receipt is a device record, not a chain index. It is safe to delete
  after a terminal settlement.

## Test matrix

| Case | Where |
|---|---|
| Finalized success: reply, block, fee | `crates/rshare-sdk/tests/settlement.rs` |
| Finalized error: terminal and phlo-charged | same |
| `notProcessed` keeps the receipt | same |
| Included-but-unfinalized keeps block hash/height | same |
| Missing/mismatched block or missing deploy sig | same |
| 503/timeout keeps the receipt | same |
| Duplicate on resume accepted; same body reused | same |
| Resume on finalized/included does not post | same |
| Unreadable status on resume does not post | same |
| Sink failure and ordering before POST | same |
| Phlo-floor rise aborts before signing | same |
| Pin success and every mismatch aborts before POST | `crates/rshare-sdk/tests/identity.rs` |
| IndexedDB migration, commit-before-resolve, terminal-only clear | `web/src/lib/db.pending.test.ts`, `web/src/lib/pending.test.ts` |
| WASM sink and check exports | `web/tests/wasm-smoke.mjs` |
| Dropped response, reload, exactly one POST, evidence | `web/e2e/release-candidate.spec.ts` |

## Running the checks

```sh
cargo test -p rshare-sdk --test settlement --test identity
npm --prefix web test && npm --prefix web run test:wasm
make docs-check
```

Pinned acceptance refuses to start unless every input is explicit:

```sh
export VITE_RSHARE_NODE=http://127.0.0.1:40403
(cd web && npm run build)
export RC_INDEX_SHA256=$(sha256sum web/dist/index.html | cut -d' ' -f1)
export RC_ACCEPT=1 RC_APP_URL=http://127.0.0.1:4173/index.html \
  RC_NODE_URL=$VITE_RSHARE_NODE \
  RC_FRONTEND_SHA=$(git rev-parse HEAD) \
  RC_NODE_SOURCE_DIR=../RNodeRust RC_NODE_SOURCE_SHA=$(git -C ../RNodeRust rev-parse HEAD) \
  RC_NODE_BINARY=../RNodeRust/target/debug/rnode \
  RC_NODE_BINARY_SHA256=$(sha256sum ../RNodeRust/target/debug/rnode | cut -d' ' -f1) \
  RC_NETWORK_ID=<network> RC_SHARD_ID=/root RC_GENESIS_BLOCK_HASH=<64-hex>
make client-rc-acceptance   # rebuilds with VITE_RSHARE_NODE=$RC_NODE_URL, then runs
```

The runner checks the clean frontend worktree and commit, the served `index.html` hash and
`version.json`, the node source and binary hashes, and the live network, shard and genesis
**before** the first deploy. `RC_ALLOW_DIRTY=1` is for a local dry run only; it is not
evidence. The Playwright case drops the real POST response, reloads, resumes the saved
receipt, waits for the inclusion block to finalize, verifies the reply against that block,
and asserts exactly one target POST. Evidence lands in the Playwright output directory.

> **Where to go deeper.** [Write a client](../guides/write-a-client.md) is the call surface.
> [Test your fork](../guides/test-your-fork.md) is the test ladder. [Client
> architecture](client-architecture.md) is the layer map.
