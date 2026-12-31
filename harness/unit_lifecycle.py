#!/usr/bin/env python3
"""Lifecycle suite: authentic bookings, dispute gate and default resolution."""

from __future__ import annotations

import actors
from assertions import expect, expect_ok, expect_refusal, one
from booking_fixture import booking_term, dummy_bond
from market_fixture import started
from preflight import require_devnet


def booking(label: str, instant_book: bool):
    market = started(
        label, kind="lodging", instant_book=instant_book,
        provider="lifecycle-provider", guest="lifecycle-guest",
    )
    booked = market.book(market.op("book"))
    expect_ok("authentic booking", booked)
    uri = booked[2]
    expect("booking status", market.booking_info(uri)["status"],
           "confirmed" if instant_book else "requested")
    return market, uri


def dispute(market, uri: str):
    market.wait_in()
    market.check_in(uri, market.op("in"))
    market.check_out(uri, market.op("out"))
    expect_ok("dispute", market.dispute(uri, market.guest, market.op("dispute"), "hash"))


def run() -> dict:
    print("unit-lifecycle")
    requested, requested_uri = booking("lifecycle-requested", False)

    # Negative control: the prior fake fixture must stop at origin validation, not reach dispute.
    owner = actors.address(requested.provider)
    forged = one(booking_term(
        dummy_bond(), owner, False,
        'B!("dispute", *dId, "opD", "hash", *out) | '
        'for (@r <- out) { deployId!(r) }',
    ), key=requested.provider)
    expect_refusal("legacy unregistered listing rejected", forged, "listing")

    refused = actors.invoke(
        requested_uri, "dispute", '*dId, "opD", "hash"', key=requested.guest)
    expect_refusal("dispute from requested", refused, "closed")

    confirmed, confirmed_uri = booking("lifecycle-confirmed", True)
    arbitrate = actors.invoke(confirmed_uri, "arbitrate", '1, 0, [], "opA"')
    expect_refusal("arbitrate outside dispute", arbitrate, "closed")

    dispute(confirmed, confirmed_uri)
    resolved = actors.invoke(confirmed_uri, "resolveDispute", '"op4"')
    expect_ok("dispute -> resolveDispute", resolved)

    evidence_market, evidence_uri = booking("lifecycle-evidence", True)
    dispute(evidence_market, evidence_uri)
    evidence = actors.invoke(evidence_uri, "info")
    expect_ok("evidence read", evidence)
    state = evidence[1]
    if state.get("disputeHash") != "hash" or state.get("disputeAtHeight") <= 0:
        raise AssertionError(f"evidence anchors: {state!r}")
    print("  ok evidence anchors")
    return {
        "dispute_from_requested": list(refused),
        "arbitrate_outside_dispute": list(arbitrate),
        "resolve_dispute": resolved[0],
        "evidence_hash": state.get("disputeHash"),
        "evidence_height_positive": state.get("disputeAtHeight") > 0,
    }


def main() -> int:
    if not require_devnet("unit-lifecycle"):
        return 2
    run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
