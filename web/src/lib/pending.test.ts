// @vitest-environment jsdom
import "fake-indexeddb/auto";
import { beforeEach, describe, expect, it } from "vitest";
import * as db from "./db";
import { onPendingChanged, persistPending, settlePending } from "./pending";

const descriptor = (genesis = "ab".repeat(32)) =>
  JSON.stringify({
    phase: "persist",
    id: "intent-1",
    title: "Leave group",
    deployId: "deploy-1",
    node: "http://localhost:40403",
    genesis,
    termBytes: 120,
    termHash: "cd".repeat(32),
  });

const settled = (stage: string, observedGenesis: string | null = "ab".repeat(32)) =>
  JSON.stringify({
    phase: "settled",
    deployId: "deploy-1",
    stage,
    observedGenesis,
  });

async function clean() {
  for (const row of await db.listPendingWrites()) {
    await db.deletePendingWrite(row.id);
  }
}

describe("pending receipts", () => {
  beforeEach(clean);

  it("persists a signed write and announces it", async () => {
    let announced = 0;
    const off = onPendingChanged(() => {
      announced += 1;
    });
    await persistPending(descriptor());
    off();
    const rows = await db.listPendingWrites();
    expect(rows).toHaveLength(1);
    expect(rows[0]?.deployId).toBe("deploy-1");
    expect(announced).toBeGreaterThan(0);
  });

  it("refuses a descriptor without a deploy id", async () => {
    await expect(
      persistPending(JSON.stringify({ phase: "persist", node: "n" })),
    ).rejects.toThrow(/deploy id/);
    expect(await db.listPendingWrites()).toEqual([]);
  });

  it("keeps a receipt for a non-terminal settlement", async () => {
    await persistPending(descriptor());
    await settlePending(settled("includedUnfinalized"));
    const rows = await db.listPendingWrites();
    expect(rows).toHaveLength(1);
    expect(rows[0]?.stage).toBe("includedUnfinalized");
  });

  it("clears a finalized receipt", async () => {
    await persistPending(descriptor());
    await settlePending(settled("finalizedSuccess"));
    expect(await db.listPendingWrites()).toEqual([]);
  });

  it("keeps a receipt when the chain identity differs", async () => {
    await persistPending(descriptor("ab".repeat(32)));
    await settlePending(settled("finalizedSuccess", "ef".repeat(32)));
    const rows = await db.listPendingWrites();
    expect(rows).toHaveLength(1);
    expect(rows[0]?.lastStatus).toMatch(/different chain/);
  });
});
