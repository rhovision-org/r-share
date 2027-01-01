//! Native REV and r-cash account funding.
//!
//! `fund_account_rev` moves the caller's own native REV into their r-cash account through
//! ERTP `revFund`. It spends the caller's native vault; it does not mint. r-share is
//! devnet-only, so the CLI and UI label this path accordingly.
//!
//! `withdraw_rev_to` is the reverse bridge: account `withdraw` → ERTP purse → `revRedeem`
//! to a named REV address.

use rcash_chain::rho_expr::RhoValue;
use serde_json::Value;

use rshare_core::render::quote_string;
use rshare_core::ComponentKey;

use crate::error::{DecodeKind, Result, SdkError};
use crate::wire;
use crate::writes::Write;
use crate::Client;

const FUND_TERM: &str = r#"new rl(`rho:registry:lookup`), paymentsCh, accountCh, facetCh,
    ertpCh, issuerCh, purseCh, fundCh, wdCh, depCh,
    deployerId(`rho:rchain:deployerId`), deployId(`rho:rchain:deployId`) in {
  rl!(`__PAYMENTS__`, *paymentsCh) |
  for (Payments <- paymentsCh) {
    Payments!("ensureAccount", *deployerId, *accountCh) |
    for (@a <- accountCh) {
      match a {
        (true, account, ownerId) => {
          @account!("depositFacet", "REV", *facetCh) |
          for (@fr <- facetCh) {
            match fr {
              (true, facet) => {
                rl!(`rho:rchain:ertp`, *ertpCh) |
                for (@(_, ERTP) <- ertpCh) {
                  @ERTP!("getRevIssuer", *issuerCh) |
                  for (@(revBrand, revIssuer) <- issuerCh) {
                    @revIssuer!("makeEmptyPurse", *purseCh) |
                    for (@(true, purse) <- purseCh) {
                      @purse!("revFund", *deployerId, __AMOUNT__, *fundCh) |
                      for (@funded <- fundCh) {
                        match funded {
                          (true, (fundBrand, __AMOUNT__)) => {
                            if (fundBrand != revBrand) { 1/0 }
                            else {
                              @purse!("withdraw", (revBrand, __AMOUNT__), *wdCh) |
                              for (@withdrawn <- wdCh) {
                                match withdrawn {
                                  (true, payment) => {
                                    @facet!("deposit", payment, *depCh) |
                                    for (@d <- depCh) {
                                      match d {
                                        (true, (depositBrand, balance)) => {
                                          match (depositBrand == revBrand, balance) {
                                            (true, Int) => {
                                              if (balance >= __AMOUNT__) {
                                                deployId!((true, ownerId, balance))
                                              } else { 1/0 }
                                            }
                                            _ => { 1/0 }
                                          }
                                        }
                                        _ => { 1/0 }
                                      }
                                    }
                                  }
                                  _ => { 1/0 }
                                }
                              }
                            }
                          }
                          (false, _) => { deployId!(funded) }
                          _ => { 1/0 }
                        }
                      }
                    }
                  }
                }
              }
              _ => { deployId!(fr) }
            }
          }
        }
        _ => { deployId!(a) }
      }
    }
  }
}"#;

const WITHDRAW_TERM: &str = r#"new rl(`rho:registry:lookup`), paymentsCh, accountCh, wdCh,
    ertpCh, issuerCh, purseCh, depCh, redCh,
    deployerId(`rho:rchain:deployerId`), deployId(`rho:rchain:deployId`) in {
  rl!(`__PAYMENTS__`, *paymentsCh) |
  for (Payments <- paymentsCh) {
    Payments!("ensureAccount", *deployerId, *accountCh) |
    for (@a <- accountCh) {
      match a {
        (true, account, ownerId) => {
          @account!("withdraw", *deployerId, "REV", __AMOUNT__, *wdCh) |
          for (@(true, payment) <- wdCh) {
            rl!(`rho:rchain:ertp`, *ertpCh) |
            for (@(_, ERTP) <- ertpCh) {
              @ERTP!("getRevIssuer", *issuerCh) |
              for (@(revBrand, revIssuer) <- issuerCh) {
                @revIssuer!("makeEmptyPurse", *purseCh) |
                for (@(true, purse) <- purseCh) {
                  @purse!("deposit", payment, *depCh) |
                  for (@_ <- depCh) {
                    @purse!("revRedeem", __AMOUNT__, __ADDRESS__, *redCh) |
                    for (@r <- redCh) {
                      match r {
                        (true, remaining) => { deployId!((true, ownerId, remaining)) }
                        _ => { deployId!(r) }
                      }
                    }
                  }
                }
              }
            }
          }
        }
        _ => { deployId!(a) }
      }
    }
  }
}"#;

// The on-chain term validates the native REV brand before exposing a scalar.
// A deposit returns the new total, which can exceed this deposit on a funded account.
fn funding_balance(reply: &RhoValue, expected_owner: &str, amount: i64) -> Result<i64> {
    let values = wire::decode_reply(reply)?;
    let [owner, balance] = values.as_slice() else {
        return Err(SdkError::decode("fund", "reply", DecodeKind::WrongType));
    };
    if owner.as_str() != Some(expected_owner) {
        return Err(SdkError::decode("fund", "ownerId", DecodeKind::OutOfRange));
    }
    let balance = balance
        .as_int()
        .ok_or_else(|| SdkError::decode("fund", "balance", DecodeKind::WrongType))?;
    if balance < amount {
        return Err(SdkError::decode("fund", "balance", DecodeKind::OutOfRange));
    }
    Ok(balance)
}

impl Client {
    /// Ask the devnet faucet for native REV. The node's faucet route exists only in dev
    /// mode with a funded deployer key.
    pub async fn faucet(&self, address: &str) -> Result<Value> {
        Ok(self.inner.node().faucet(address).await?)
    }

    /// Move `amount` base units from the caller's native REV vault into their r-cash
    /// account. Returns the resulting account balance.
    pub async fn fund_account_rev(&self, amount: i64) -> Result<Write<i64>> {
        if amount < 1 {
            return Err(SdkError::decode("fund", "amount", DecodeKind::OutOfRange));
        }
        let payments = self.resolve(ComponentKey::Payments).await?;
        let term = FUND_TERM
            .replace("__PAYMENTS__", payments.uri.as_str())
            .replace("__AMOUNT__", &amount.to_string());
        let owner = self.address()?;
        let receipt = wire::deploy_receipt(&self.inner, &term).await?;
        let reply = receipt
            .reply
            .as_ref()
            .ok_or_else(|| SdkError::decode("fund", "reply", DecodeKind::Missing))?;
        let balance = funding_balance(reply, &owner, amount)?;
        Ok(Write {
            value: balance,
            receipt,
        })
    }

    /// Withdraw account REV to a named native REV address. Returns the remaining purse
    /// balance reported by `revRedeem`.
    pub async fn withdraw_rev_to(&self, amount: i64, address: &str) -> Result<Write<i64>> {
        if amount < 1 {
            return Err(SdkError::decode(
                "withdraw",
                "amount",
                DecodeKind::OutOfRange,
            ));
        }
        let address = quote_string(address)?;
        let payments = self.resolve(ComponentKey::Payments).await?;
        let term = WITHDRAW_TERM
            .replace("__PAYMENTS__", payments.uri.as_str())
            .replace("__AMOUNT__", &amount.to_string())
            .replace("__ADDRESS__", &address);
        let receipt = wire::deploy_receipt(&self.inner, &term).await?;
        let reply = receipt
            .reply
            .clone()
            .ok_or_else(|| SdkError::decode("withdraw", "reply", DecodeKind::Missing))?;
        let values = wire::decode_reply(&reply)?;
        let remaining = values
            .get(1)
            .and_then(RhoValue::as_int)
            .ok_or_else(|| SdkError::decode("withdraw", "balance", DecodeKind::WrongType))?;
        Ok(Write {
            value: remaining,
            receipt,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_funding_checks_both_brands_before_returning_a_total() {
        assert!(FUND_TERM.contains("fundBrand != revBrand"));
        assert!(FUND_TERM.contains("depositBrand == revBrand"));
        assert!(FUND_TERM.contains("balance >= __AMOUNT__"));
        let reply = RhoValue::Tuple(vec![
            RhoValue::Bool(true),
            RhoValue::Str("actor".into()),
            RhoValue::Int(1037),
        ]);
        assert_eq!(funding_balance(&reply, "actor", 37).unwrap(), 1037);
        assert!(funding_balance(&reply, "other", 37).is_err());
        assert!(funding_balance(&reply, "actor", 1038).is_err());
    }

    #[test]
    fn incomplete_or_unchecked_amounts_cannot_succeed() {
        let ok = RhoValue::Bool(true);
        let owner = RhoValue::Str("actor".into());
        let total = RhoValue::Int(37);
        for values in [
            vec![ok.clone(), owner.clone()],
            vec![ok.clone(), owner.clone(), RhoValue::Bool(true)],
            vec![ok.clone(), owner.clone(), RhoValue::Int(-1)],
            vec![
                ok.clone(),
                owner.clone(),
                RhoValue::Tuple(vec![total.clone()]),
            ],
            vec![ok, owner, total.clone(), total],
            vec![RhoValue::Bool(false), RhoValue::Str("insufficient".into())],
        ] {
            assert!(funding_balance(&RhoValue::Tuple(values), "actor", 37).is_err());
        }
    }
}
