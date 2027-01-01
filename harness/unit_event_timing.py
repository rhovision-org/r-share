#!/usr/bin/env python3
"""Event settlement timing regression (F-005), using real held slots and bonds."""

from __future__ import annotations

import actors
from assertions import expect_ok, expect_refusal
from preflight import require_devnet
from unit_events import booking


def main() -> int:
    print("unit-event-timing")
    if not require_devnet("unit-event-timing"):
        return 2

    market, uri = booking("event-timing-settle")
    expect_ok("redeem", actors.invoke(
        uri, "redeem", '*dId, "opR"', key=market.provider))
    expect_refusal("settle before event end",
                   actors.invoke(uri, "settle", '"opEarly"'), "too early")

    # The identical authentic booking must settle after its recorded end.
    actors.wait_height(market.booking_info(uri)["checkOutHeight"] + 1)
    expect_ok("settle after event end", actors.invoke(uri, "settle", '"opS"'))

    _, uri = booking("event-timing-close")
    early_close = actors.invoke(uri, "closeEvent", '"opC"')
    expect_refusal("closeEvent before event end", early_close, "too early")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
