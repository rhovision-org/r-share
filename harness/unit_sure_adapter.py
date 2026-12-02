#!/usr/bin/env python3
"""SureAdapter: cross-Root r-sure resolution, health and admin guards."""

from __future__ import annotations

import time

import actors
from assertions import expect, expect_ok, expect_refusal
from preflight import require_devnet
from unit_pause import admin_sigs

import deploy as node


def adapter_uri() -> str:
    return actors.resolve("component:sure-adapter")


def main() -> int:
    print("unit-sure-adapter")
    if not require_devnet("unit-sure-adapter"):
        return 2

    uri = adapter_uri()

    health = actors.invoke(uri, "health")
    expect("health ok", health[0] is True, True)
    present = health[1] if health[0] is True else {}
    for key in ("component:distribution-factory", "component:suremath",
                "component:syndicate-book", "component:line-factory",
                "component:policy-factory", "component:risk-book"):
        expect(f"health has {key}", key in present, True)

    resolved = actors.invoke(uri, "uri", '"component:distribution-factory"')
    expect("uri ok", resolved[0] is True, True)
    expect("uri is registry", resolved[1].startswith("rho:id:"), True)
    expect("uri version", resolved[2] >= 1, True)

    missing = actors.invoke(uri, "uri", '"component:not-a-sure-component"')
    expect_refusal("unknown key refused", missing, "sure unavailable")

    paused = actors.invoke(uri, "paused")
    expect("paused ok", paused[0] is True, True)
    expect("paused is bool", isinstance(paused[1], bool), True)

    premium = actors.invoke(uri, "loadedPremium", "800, 5000, 2000")
    expect("loadedPremium", premium, (True, 880))
    gap = actors.invoke(uri, "varianceGap", "4000, 4000, 100")
    expect("varianceGap", gap, (True, 0, False))
    stats = actors.invoke(uri, "solvencyStats", "3000, 2000, 0, 10000")
    expect("solvencyStats ok", stats[0], True)
    expect("solvent", stats[1].get("solvent"), True)
    required = actors.invoke(uri, "requiredSolvency", "0, 2500")
    expect("requiredSolvency", required, (True, 2500))

    keys = node.load_keys()
    nonce = int(time.time())
    sigs = admin_sigs(keys, "sure", nonce, "setMinVersion", "1")
    expect_ok("2-of-3 setMinVersion",
              actors.invoke(uri, "admin",
                            f'{nonce}, "setMinVersion", [1], {sigs}'))
    replay = actors.invoke(uri, "admin", f'0, "setMinVersion", [1], []')
    expect_refusal("replayed nonce refused", replay, "replay")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
