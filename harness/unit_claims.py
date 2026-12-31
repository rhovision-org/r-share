#!/usr/bin/env python3
"""Claim-class suite for the four implemented classes, across all five kinds.

Covered: no-fault cancellation, no-show, and the deposit claim path used by
`buyerUseBreach` and `damage`. `providerDeliveryBreach` and `partialPerformance` are
design-only and are not exercised.
"""

from __future__ import annotations

import json
from pathlib import Path

import actors
from assertions import expect, expect_ok, one
from market_fixture import started
from preflight import require_devnet


ROOT = Path(__file__).resolve().parent.parent


def vector_checks() -> None:
    vectors = json.loads((ROOT / "spec" / "vectors" / "core.json").read_text())["vectors"]
    remedy = actors.resolve("component:remedy")
    fee_input = [int(x) for x in vectors["remedy.fee"]["input"].split(",")]
    fee = actors.invoke(remedy, "fee", f"{fee_input[0]}, {fee_input[1]}")
    expect("vector remedy.fee", fee[1], int(vectors["remedy.fee"]["output"]))
    split_input = [int(x) for x in vectors["remedy.depositSplit.total"]["input"].split(",")]
    split = actors.invoke(remedy, "depositSplit",
                          f"{split_input[0]}, {split_input[1]}")
    total = split[1]["providerDamage"] + split[1]["guestRefund"]
    expect("vector remedy.depositSplit", total,
           int(vectors["remedy.depositSplit.total"]["output"]))
    full_input = [int(x) for x in vectors["remedy.full.total"]["input"].split(",")]
    policy = {"fullRefundBeforeBlocks": 0, "partialRefundBeforeBlocks": 0,
              "partialRefundBps": 0, "eventTransferCutoffBlocks": 0}
    cancelled = actors.invoke(
        remedy, "cancel",
        f'"lodging", {json.dumps(policy)}, 100, 100, {full_input[0]}, '
        f'{full_input[1]}, "guest"')
    total = sum(cancelled[1][key] for key in
                ("providerRent", "platformFee", "guestRefund", "providerDamage"))
    expect("vector remedy.full", total, int(vectors["remedy.full.total"]["output"]))

KINDS = ("lodging", "event", "bike", "car", "robot")


def booking(kind: str, branch: str, instant_book: bool, **terms):
    market = started(
        f"claims-{kind}-{branch}", kind=kind, instant_book=instant_book,
        provider="claims-provider", guest="claims-guest", **terms)
    booked = market.book(market.op("book"))
    expect_ok(f"{kind} {branch} authentic booking", booked)
    return market, booked[2]


def main() -> int:
    print("unit-claims")
    if not require_devnet("unit-claims"):
        return 2

    vector_checks()
    for kind in KINDS:
        market, uri = booking(kind, "cancel", False, fullRefundBeforeBlocks=0)
        cancelled = market.cancel(uri, market.op("cancel"))
        expect_ok(f"{kind} noFaultCancellation", cancelled)

        market, uri = booking(
            kind, "no-show", True, noShowBlocks=0, disputeWindowBlocks=10)
        market.wait_in()
        no_show = market.claim_no_show(uri, market.op("claim"))
        expect_ok(f"{kind} noShow", no_show)

        market, uri = booking(
            kind, "damage", True, depositReviewBlocks=1000, disputeWindowBlocks=0)
        market.wait_in()
        market.check_in(uri, market.op("in"))
        market.check_out(uri, market.op("out"))
        market.claim_deposit(uri, market.op("claim"), 20, "hash")
        damage = market.resolve_deposit(uri, market.op("resolve"))
        expect_ok(f"{kind} buyerUseBreach/damage", damage)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
