#!/usr/bin/env python3
"""Current-only real native REV amount/credit shape witness before rail install."""

from __future__ import annotations

import json
import os
from pathlib import Path

import deploy as node
from assertions import expect, one
from current_d1 import LOOPBACK

ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    if os.environ.get("RSHARE_D1_CURRENT") != "1" or node.NODE != LOOPBACK:
        raise SystemExit("current native probe requires explicit disposable loopback qualification")
    helper = (ROOT / "contracts/src/lib/NativeNat.rho").read_text()
    term = """
new nativeNat, fundPurse, probeAmounts, probeCredit,
    rl(`rho:registry:lookup`), ertpCh, issuerCh, sourceCh, destinationCh,
    fundedSourceCh, fundedDestinationCh, measuredCh, wrongCh, badTypeCh,
    negativeCh, untaggedCh, wrongBrand,
    deployerId(`rho:rchain:deployerId`), deployId(`rho:rchain:deployId`) in {
""" + helper + """
  contract fundPurse(@purse, @brand, @amount, ret) = {
    new rawCh in {
      @purse!("revFund", *deployerId, amount, *rawCh) |
      for (@raw <- rawCh) { nativeNat!(brand, raw, *ret) }
    }
  } |

  contract probeCredit(@brand, @destination, @payment, @measured,
                       @prior, @legacyEqual, ret) = {
    new rawCh, afterCh in {
      @destination!("deposit", payment, *rawCh) |
      for (@raw <- rawCh) {
        nativeNat!(brand, raw, *afterCh) |
        for (@after <- afterCh) { ret!([legacyEqual, measured, prior, after]) }
      }
    }
  } |

  contract probeAmounts(@issuer, @brand, @source, @destination, ret) = {
    new withdrawalCh in {
      @source!("withdraw", (brand, 7), *withdrawalCh) |
      for (@w <- withdrawalCh) {
        match w {
          (true, payment) => {
            new rawCh, beforeCh, measuredCh2, priorCh in {
              @issuer!("getAmountOf", payment, *rawCh) |
              @destination!("getCurrentAmount", *beforeCh) |
              for (@raw <- rawCh; @before <- beforeCh) {
                nativeNat!(brand, raw, *measuredCh2) |
                nativeNat!(brand, before, *priorCh) |
                for (@measured <- measuredCh2; @prior <- priorCh) {
                  match raw {
                    (true, legacyValue) => {
                      probeCredit!(brand, destination, payment, measured,
                                   prior, legacyValue == 7, *ret)
                    }
                    _ => { ret!((false, "raw amount")) }
                  }
                }
              }
            }
          }
          _ => { ret!(w) }
        }
      }
    }
  } |

  rl!(`rho:rchain:ertp`, *ertpCh) |
  for (@(_, ERTP) <- ertpCh) {
    @ERTP!("getRevIssuer", *issuerCh) |
    for (@(revBrand, revIssuer) <- issuerCh) {
      @revIssuer!("makeEmptyPurse", *sourceCh) |
      @revIssuer!("makeEmptyPurse", *destinationCh) |
      for (@(true, source) <- sourceCh; @(true, destination) <- destinationCh) {
        fundPurse!(source, revBrand, 100, *fundedSourceCh) |
        for (@fundedSource <- fundedSourceCh) {
          fundPurse!(destination, revBrand, 3, *fundedDestinationCh) |
          for (@fundedDestination <- fundedDestinationCh) {
            probeAmounts!(revIssuer, revBrand, source, destination, *measuredCh) |
            nativeNat!(revBrand, (true, (*wrongBrand, 7)), *wrongCh) |
            nativeNat!(revBrand, (true, (revBrand, "bad")), *badTypeCh) |
            nativeNat!(revBrand, (true, (revBrand, -1)), *negativeCh) |
            nativeNat!(revBrand, (true, 7), *untaggedCh) |
            for (@measured <- measuredCh; @wrong <- wrongCh; @badType <- badTypeCh;
                 @negative <- negativeCh; @untagged <- untaggedCh) {
              deployId!([fundedSource, fundedDestination, measured,
                         wrong, badType, negative, untagged])
            }
          }
        }
      }
    }
  }
}
"""
    reply = one(term, key="deployer", phlo_limit=4_000_000)
    expected = [
        (True, 100), (True, 3),
        [False, (True, 7), (True, 3), (True, 10)],
        (False, "brand"), (False, "amount"),
        (False, "amount"), (False, "amount"),
    ]
    expect("native branded Nat, legacy scalar mismatch, and new balance", reply, expected)
    output = ROOT / "target/current-full/native-abi-probe.json"
    output.write_text(json.dumps({
        "scope": "actual current native REV amount envelope and deposit post-balance",
        "legacy_scalar_equality": False,
        "normalized_amount": 7,
        "deposit_pre_balance": 3,
        "deposit_post_balance": 10,
        "negative_cases": ["wrong brand", "not Int", "negative", "untagged"],
        "actual": reply,
    }, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
