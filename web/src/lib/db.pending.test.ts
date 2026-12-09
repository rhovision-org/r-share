// @vitest-environment node
import "fake-indexeddb/auto";
import { beforeEach, describe, expect, it } from "vitest";
import * as db from "./db";

const record = (id: string): db.PendingWriteRecord => ({
  id,
  title: "Test write",
  node: "http://localhost:40403",
  genesis: "ab".repeat(32),
  deployId: `deploy-${id}`,
  createdAt: Date.now(),
  termBytes: 120,
  termHash: "cd".repeat(32),
});

describe("pending-write storage", () => {
  beforeEach(async () => {
    for (const row of await db.listPendingWrites()) {
      await db.deletePendingWrite(row.id);
    }
  });

  it("stores, lists and deletes a receipt", async () => {
    await db.putPendingWrite(record("one"));
    expect((await db.listPendingWrites()).map((row) => row.id)).toEqual(["one"]);
    await db.deletePendingWrite("one");
    expect(await db.listPendingWrites()).toEqual([]);
  });

  it("is idempotent by receipt id", async () => {
    await db.putPendingWrite(record("one"));
    await db.putPendingWrite({ ...record("one"), lastStatus: "finalising" });
    const rows = await db.listPendingWrites();
    expect(rows).toHaveLength(1);
    expect(rows[0]?.lastStatus).toBe("finalising");
  });
});
