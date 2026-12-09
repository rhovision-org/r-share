import { useCallback, useEffect, useRef, useState } from "react";
import * as db from "../lib/db";
import { checkPending, onPendingChanged } from "../lib/pending";
import { useWallet } from "../lib/store";

/** Saved signed writes whose outcome is still unknown. Checking never posts. */
export default function PendingWrites() {
  const client = useWallet((state) => state.client);
  const [rows, setRows] = useState<db.PendingWriteRecord[]>([]);
  const [checking, setChecking] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const checked = useRef<Set<string>>(new Set());

  const load = useCallback(async () => {
    setRows(await db.listPendingWrites());
  }, []);

  useEffect(() => {
    void load();
    return onPendingChanged(() => void load());
  }, [load]);

  // After a reload, take one read-only look at each restored receipt. Never resend.
  useEffect(() => {
    if (!client) return;
    let cancelled = false;
    const restore = async () => {
      for (const row of await db.listPendingWrites()) {
        if (cancelled || checked.current.has(row.id)) continue;
        checked.current.add(row.id);
        try {
          await checkPending(client, row);
        } catch {
          // Unreachable now; the receipt stays and can be checked again.
        }
      }
      if (!cancelled) await load();
    };
    void restore();
    return () => {
      cancelled = true;
    };
  }, [client, load]);

  if (rows.length === 0) return null;

  const check = async (row: db.PendingWriteRecord) => {
    if (!client) return;
    setChecking(row.id);
    setError(null);
    try {
      await checkPending(client, row);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setChecking(null);
      await load();
    }
  };

  return (
    <section className="panel warn" aria-label="Waiting to hear about">
      <div className="panel-head">
        <h2>Waiting to hear about</h2>
        <span className="muted small">
          Signed writes that may still land. Checking does not send them again.
        </span>
      </div>
      <div className="stack">
        {rows.map((row) => (
          <div key={row.id} className="row">
            <span>
              <strong>{row.title}</strong>{" "}
              <span className="mono small">{row.deployId.slice(0, 12)}…</span>{" "}
              <span className="muted small">
                {row.lastStatus ?? row.stage ?? "not checked yet"}
              </span>
            </span>
            <button
              className="ghost small"
              disabled={!client || checking === row.id}
              onClick={() => void check(row)}
            >
              {checking === row.id ? "Checking…" : "Check it"}
            </button>
          </div>
        ))}
        {error && <span className="error-inline">{error}</span>}
      </div>
    </section>
  );
}
