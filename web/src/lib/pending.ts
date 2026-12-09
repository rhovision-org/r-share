// Durable receipts for signed writes that may still land.
//
// The wasm module calls the sink before it posts a deploy. A rejection (or a failed
// IndexedDB commit) aborts the write. A saved receipt is only cleared when its deploy
// finalizes on the chain it was signed for; a timeout or a 503 keeps it.

import type { Rshare } from "../wasm";
import * as db from "./db";
import { record } from "./journal";

const EVENT = "rshare:pending";

interface Descriptor {
  phase: "persist" | "settled" | "refused";
  id?: string;
  title?: string;
  deployId: string;
  node?: string;
  genesis?: string | null;
  termBytes?: number;
  termHash?: string;
  stage?: string;
  blockHash?: string | null;
  blockNumber?: number | string | null;
  fee?: number | string | null;
  deployError?: string | null;
  observedGenesis?: string | null;
  reason?: string;
}

export interface ReceiptState {
  deployId: string;
  stage: string;
  status: string;
  blockHash: string | null;
  blockNumber: number | null;
  reply: unknown;
  deployError: string | null;
  feeCharged: boolean;
  fee: number | null;
  observedGenesis: string | null;
  reachable: boolean;
  detail: string | null;
}

const str = (value: unknown): string | undefined =>
  typeof value === "string" && value.length > 0 ? value : undefined;
const num = (value: unknown): number | null => {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && value.trim() !== "") {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
};

function descriptor(raw: string): Descriptor {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    throw new Error("the signed write descriptor is not JSON");
  }
  if (!value || typeof value !== "object") throw new Error("the signed write descriptor is empty");
  const row = value as Record<string, unknown>;
  const phase = row.phase;
  if (phase !== "persist" && phase !== "settled" && phase !== "refused") {
    throw new Error(`unknown pending-write phase: ${String(phase)}`);
  }
  const deployId = str(row.deployId);
  if (!deployId) throw new Error("the signed write has no deploy id");
  return {
    phase,
    id: str(row.id),
    title: str(row.title),
    deployId,
    node: str(row.node),
    genesis: row.genesis === null ? null : str(row.genesis) ?? null,
    termBytes: num(row.termBytes) ?? 0,
    termHash: str(row.termHash),
    stage: str(row.stage),
    blockHash: row.blockHash === null ? null : str(row.blockHash) ?? null,
    blockNumber: num(row.blockNumber),
    fee: num(row.fee),
    deployError: row.deployError === null ? null : str(row.deployError) ?? null,
    observedGenesis: row.observedGenesis === null ? null : str(row.observedGenesis) ?? null,
    reason: str(row.reason),
  };
}

function emit(): void {
  window.dispatchEvent(new CustomEvent(EVENT));
}

export function onPendingChanged(listener: () => void): () => void {
  window.addEventListener(EVENT, listener);
  return () => window.removeEventListener(EVENT, listener);
}

/** Persist a signed write before the POST. Throwing here stops the write. */
export async function persistPending(raw: string): Promise<void> {
  const row = descriptor(raw);
  if (row.phase !== "persist") return;
  const id = row.id ?? row.deployId;
  const write: db.PendingWriteRecord = {
    id,
    title: row.title ?? "Signed write",
    node: row.node ?? "",
    genesis: row.genesis ?? null,
    deployId: row.deployId,
    createdAt: Date.now(),
    termBytes: row.termBytes ?? 0,
    termHash: row.termHash ?? "",
  };
  if (!write.node) throw new Error("the signed write has no node");
  await db.putPendingWrite(write);
  // A commit that silently lost the row is not a receipt.
  const stored = (await db.listPendingWrites()).find((entry) => entry.id === id);
  if (!stored || stored.deployId !== write.deployId) {
    throw new Error("the signed write was not stored");
  }
  emit();
}

/** Apply a settlement. Terminal states delete the receipt; everything else keeps it. */
export async function settlePending(raw: string): Promise<void> {
  const row = descriptor(raw);
  if (row.phase === "refused") {
    const current = (await db.listPendingWrites()).find((entry) =>
      entry.id === row.deployId || entry.deployId === row.deployId,
    );
    if (current) {
      await db.deletePendingWrite(current.id);
      await record({
        id: current.id,
        kind: "write",
        deployId: current.deployId,
        status: "refused",
        refusal: row.reason,
        summary: `${current.title}: refused`,
      });
      emit();
    }
    return;
  }
  if (row.phase !== "settled" || !row.stage) return;
  const current = (await db.listPendingWrites()).find((entry) =>
    entry.id === row.deployId || entry.deployId === row.deployId,
  );
  if (!current) return;
  const terminal = row.stage === "finalizedSuccess" || row.stage === "finalizedError";
  if (!terminal) {
    await db.putPendingWrite({
      ...current,
      stage: row.stage,
      lastCheckedAt: Date.now(),
      lastStatus: row.stage,
    });
    emit();
    return;
  }
  if (
    current.genesis &&
    row.observedGenesis &&
    current.genesis.toLowerCase() !== row.observedGenesis.toLowerCase()
  ) {
    await db.putPendingWrite({
      ...current,
      stage: row.stage,
      lastCheckedAt: Date.now(),
      lastStatus: "different chain; receipt kept",
    });
    emit();
    return;
  }
  await db.deletePendingWrite(current.id);
  await record({
    id: current.id,
    kind: "write",
    deployId: current.deployId,
    status: row.stage === "finalizedSuccess" ? "finalized" : "failed",
    summary: `${current.title}: ${row.stage}`,
  });
  emit();
}

/** Install the sink on a freshly built wasm client. */
export function attachPendingSink(client: Rshare): void {
  client.set_write_sink(async (raw: string) => {
    const row = descriptor(raw);
    if (row.phase === "persist") {
      await persistPending(raw);
    } else {
      await settlePending(raw);
    }
  });
}

function receiptState(raw: string): ReceiptState {
  const row = JSON.parse(raw) as Record<string, unknown>;
  return {
    deployId: String(row.deployId ?? ""),
    stage: String(row.stage ?? "unknown"),
    status: String(row.status ?? ""),
    blockHash: row.blockHash === null ? null : str(row.blockHash) ?? null,
    blockNumber: num(row.blockNumber),
    reply: row.reply,
    deployError: row.deployError === null ? null : str(row.deployError) ?? null,
    feeCharged: row.feeCharged === true,
    fee: num(row.fee),
    observedGenesis: row.observedGenesis === null ? null : str(row.observedGenesis) ?? null,
    reachable: row.reachable !== false,
    detail: row.detail === null ? null : str(row.detail) ?? null,
  };
}

/** One read-only look at a saved receipt. Never posts. */
export async function checkPending(
  client: Rshare,
  saved: db.PendingWriteRecord,
): Promise<ReceiptState> {
  const state = receiptState(
    await client.check_write(saved.deployId, saved.node, saved.genesis ?? ""),
  );
  const current = (await db.listPendingWrites()).find((entry) => entry.id === saved.id);
  if (!current) return state;
  const terminal = state.stage === "finalizedSuccess" || state.stage === "finalizedError";
  if (terminal) {
    // The wasm side normally settles through the sink; settle here too if it did not.
    await settlePending(
      JSON.stringify({
        phase: "settled",
        deployId: current.deployId,
        stage: state.stage,
        observedGenesis: state.observedGenesis,
        deployError: state.deployError,
      }),
    );
  } else {
    await db.putPendingWrite({
      ...current,
      stage: state.stage,
      lastCheckedAt: Date.now(),
      lastStatus: state.status || state.detail || state.stage,
    });
    emit();
  }
  return state;
}
