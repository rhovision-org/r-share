#!/usr/bin/env python3
"""Bond payout through the r-sure Distribution primitive."""

from __future__ import annotations

import json

import actors
from assertions import expect, expect_ok, expect_refusal, one
from preflight import require_devnet

import deploy as node


def buckets(legs: list[tuple[str, int]]) -> str:
    return "[" + ", ".join(
        json.dumps({"owner": owner, "amount": amount}) for owner, amount in legs
    ) + "]"


def create_and_pay(expected: int, legs: list[tuple[str, int]],
                   pay_expected: int | None = None, wrong_token: bool = False,
                   second_pay: bool = False) -> str:
    factory = actors.resolve("component:bond-factory")
    pay_expected = expected if pay_expected is None else pay_expected
    token = "wrongToken" if wrong_token else "settleToken"
    if second_pay:
        tail = f"""
                Bond!("pay", plan, {pay_expected}, *settleToken, *secondRet) |
                for (@s <- secondRet) {{ deployId!([p, s]) }}"""
        first_reply = ""
    else:
        tail = ""
        first_reply = "deployId!(p)"
    return f"""
new rl(`rho:registry:lookup`), bfCh, BF, ch, Bond, settleToken, wrongToken,
    ret, payRet, secondRet, planCh, deployId(`rho:rchain:deployId`),
    dId(`rho:rchain:deployerId`) in {{
  rl!(`{factory}`, *bfCh) |
  for (BF <- bfCh) {{
    BF!("createFromAccount", *dId, "REV", {expected}, *settleToken, *ret) |
    for (@r <- ret) {{
      match r {{
        (true, bondUri) => {{
          rl!(bondUri, *ch) |
          for (Bond <- ch) {{
            new plan in {{
              planCh!({buckets(legs)}) |
              for (@plan <- planCh) {{
                Bond!("pay", plan, {pay_expected}, *{token}, *payRet) |
                for (@p <- payRet) {{
                  match p {{
                    (true, Nil) => {{ {first_reply}{tail} }}
                    _ => {{ deployId!(p) }}
                  }}
                }}
              }}
            }}
          }}
        }}
        _ => {{ deployId!(r) }}
      }}
    }}
  }}
}}
"""


def main() -> int:
    print("unit-bond-distribution")
    if not require_devnet("unit-bond-distribution"):
        return 2

    keys = node.load_keys()
    admin1 = actors.ensure_account("admin1")
    admin2 = actors.ensure_account("admin2")
    owner = keys["deployer"]["address"]
    actors.fund("deployer", 10_000)

    before1 = actors.balance("admin1")
    before2 = actors.balance("admin2")

    reply = one(create_and_pay(100, [(owner, 60), (admin1, 40)]))
    expect_ok("two-leg pay", reply)
    expect("admin1 paid", actors.balance("admin1") - before1, 40)

    reply = one(create_and_pay(100, [(admin1, 0), (admin2, 100)]))
    expect_ok("zero leg filtered", reply)
    expect("admin2 paid", actors.balance("admin2") - before2, 100)

    reply = one(create_and_pay(100, [(admin1, 100)], pay_expected=101))
    expect_refusal("wrong expected refused", reply, "amount")

    reply = one(create_and_pay(100, [(admin1, 100)], wrong_token=True))
    expect_refusal("wrong token refused", reply, "not holder")

    reply = one(create_and_pay(100, [(admin1, 99)]))
    expect_refusal("short bucket sum refused", reply, "amount")

    reply = one(create_and_pay(100, [(admin1, 100)], second_pay=True))
    if not (isinstance(reply, list) and len(reply) == 2):
        raise AssertionError(f"second pay reply: {reply!r}")
    expect("first pay ok", reply[0][0], True)
    expect_refusal("second pay refused", reply[1], "closed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
