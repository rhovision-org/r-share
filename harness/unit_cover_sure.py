#!/usr/bin/env python3
"""CoverPool solvency through the r-sure SureAdapter/SureMath path."""

from __future__ import annotations

import actors
from assertions import expect, expect_ok, expect_refusal
from preflight import require_devnet


def main() -> int:
    print("unit-cover-sure")
    if not require_devnet("unit-cover-sure"):
        return 2

    adapter = actors.resolve("component:sure-adapter")
    pool = actors.resolve("component:cover-pool")

    expect_ok("configure 10000", actors.invoke(
        pool, "configure", "*dId, 1000000, 10000, 1000000"))
    info = actors.invoke(pool, "info")
    expect("pool info", info[0], True)
    expect("solvency stored", info[1].get("solvencyBps"), 10000)

    expect_refusal("zero bps refused", actors.invoke(
        pool, "configure", "*dId, 1000000, 0, 1000000"), "config")
    expect_refusal("above 10000 refused", actors.invoke(
        pool, "configure", "*dId, 1000000, 10001, 1000000"), "config")
    expect_ok("configure 2500", actors.invoke(
        pool, "configure", "*dId, 1000000, 2500, 1000000"))
    expect_ok("restore 10000", actors.invoke(
        pool, "configure", "*dId, 1000000, 10000, 1000000"))

    stats = actors.invoke(adapter, "solvencyStats", "3000, 0, 0, 10000")
    expect("adapter stats", stats[0], True)
    expect("adapter solvent", stats[1].get("solvent"), True)
    expect("adapter capacity", stats[1].get("capacityLimit"), 3000)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
