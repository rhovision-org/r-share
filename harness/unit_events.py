#!/usr/bin/env python3
"""Event suite: redeem, closeEvent and transferTicket on authentic bookings."""

from __future__ import annotations

import actors
from assertions import expect_ok
from market_fixture import started
from preflight import require_devnet


def booking(label: str):
    market = started(
        label, kind="event", deposit=0, instant_book=True,
        provider="events-provider", guest="events-guest",
        eventTransferCutoffBlocks=0,
    )
    booked = market.book(market.op("book"))
    expect_ok("authentic event booking", booked)
    return market, booked[2]


def main() -> int:
    print("unit-events")
    if not require_devnet("unit-events"):
        return 2

    market, uri = booking("event-close")
    expect_ok("redeem", actors.invoke(
        uri, "redeem", '*dId, "opR"', key=market.provider))
    actors.wait_height(market.booking_info(uri)["checkOutHeight"] + 1)
    closed = actors.invoke(uri, "closeEvent", '"opC"')
    expect_ok("redeem -> closeEvent", closed)

    market, uri = booking("event-transfer")
    new_guest = actors.address("admin1")
    expect_ok("ticket transfer", actors.invoke(
        uri, "transferTicket", f'*dId, "{new_guest}", "opT"', key=market.guest))
    moved = actors.invoke(uri, "ticket")
    expect_ok("transfer ticket", moved)
    if moved[1].get("holderId") != new_guest:
        raise AssertionError(f"ticket holder: {moved!r}")
    print("  ok ticket moved to the new holder")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
