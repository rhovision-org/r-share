# Two-sided cover

> **Status:** Experimental demo. The cover engine is installed only by the explicit
> `cover-demo` profile; plain escrow is the default safe mode. It uses provider reserves and
> operator-authorized fixed claim tokens. The cross-Root `SureAdapter` is the intended
> facility-layer boundary to r-sure `Syndicate`/`Line`/`Policy`/`SureMath`/`Distribution`;
> r-share deploys no r-sure contract into its own Root. It is not insurance, not audited and
> not production-safe. Client types and the platform-funded/guest-paid variants are not
> implemented.

## Purpose

Add protection for both sides of a rental, booking, ticket, session or service contract,
and use that protection to reduce locked deposits and other dead money. The layer is
subject-kind agnostic: `booking`, `ticket`, `session` and `service_contract` differ in
configuration, not in the policy engine.

The design follows one rule:

> **Premium payer is the insured or the platform, never the counterparty.**

A guest may buy guest cover. A provider may buy provider cover. The platform may fund a
baseline protection programme for either side and carry a master policy. A guest never pays
the provider's premium, and a provider never pays the guest's premium.

## Roles and products

| Product | Insured | Beneficiary | Payer | Trigger |
|---|---|---|---|---|
| `asset_protection` (provider) | Provider | Provider | Provider or platform | Guest damage, theft, overstay, unpaid charges |
| `liability` (guest or provider) | Responsible party | Injured party or insured by indemnity | Insured or platform | Third-party injury/property damage |
| `booking_guarantee` (guest) | Guest | Guest | Guest or platform | Provider cancel, no-show, misrepresentation |
| `income_cover` (provider) | Provider | Provider | Provider or platform | Late guest cancellation or lost use |
| `performance` (buyer) | Buyer | Buyer | Buyer or platform | SLA/downtime/non-performance |
| `purchase_default` (seller) | Seller | Seller | Seller or platform | Buyer misses a purchase instalment after cure |
| `purchase_nondelivery` (buyer) | Buyer | Buyer | Buyer or platform | Seller fails delivery, title or condition |
| `fraud` (buyer or platform) | Buyer/platform | Buyer/platform | Buyer/platform | Ticket authenticity, identity or chargeback |

The product catalogue is configuration. New rungs add products; they do not add a new
booking arm or a new booking lifecycle.

## Deposit modes

`Terms.deposit` remains the reference ceiling. A cover offer may set an effective cash
deposit `d` with `0 <= d <= Terms.deposit`. `Terms` stays exactly 20 fields and the
`rshare:terms:v1` hash stays unchanged.

| Mode | Bond holds | First loss | Cover |
|---|---|---|---|
| `cash` | `rent + D` | Guest deposit `D` | Optional add-on only |
| `hybrid` | `rent + d`, `0 < d < D` | Guest cash `d`, then provider deductible | Provider cover above `d + deductible`, up to cap |
| `covered` | `rent + 0` | Provider deductible | Provider cover above deductible, up to cap |
| `guest_waiver` add-on | unchanged | Guest retains `d_g` | Guest liability cover above `d_g` |

A cash deposit is collateral, not a premium. It is not a payment for cover. Cover premiums
never enter the booking Bond; the Bond remains `rent + d` and its conservation invariant is
unchanged.

## Objects and states

### CoverOffer

Immutable, published by a provider (owner-authenticated) or the platform (2-of-3 admin
authenticated), bound to a listing or subject and its terms/offer hash.

```
offerId, subjectKind, useCase, product, trigger,
insuredRole, beneficiaryRole, payerRole,
assetClass, assetId, payer, coverageCap, deductible,
claimWindowBlocks, evidenceSchema, depositEffect,
kassetUri?, engineeringBps?, insurerVarianceBps?, loadBps?,
expectedLoss, premiumFloor, premiumTotal, gapBps?, active
```

State: `draft -> active <-> paused -> retired`. `paused` blocks new binds; existing policies
continue. `retired` is terminal for new binds.

Validation: payer is the insured or platform; payer is never the counterparty; `d <=
Terms.deposit`; cap > 0; deductible >= 0; `premiumTotal > 0` and
`premiumTotal >= premiumFloor`; K-Asset/insurer pricing fields are present or explicitly
`insurer-only`.

### CoverPolicy

One policy per subject per side.

```
policyId, subjectKind, subjectId, offerId, useCase, product, trigger,
insured, beneficiary, payer, premiumPaid, coverageCap, deductible,
status, claims, paid, ops, rSurePolicyUri?, openedAtHeight
```

State: `bound -> active -> claimPending -> paid | denied | expired`; `active -> disputed ->
arbitrated -> paid | denied`; `active -> cancelled` on the full-refund path. `paid`,
`denied` and `expired` are terminal.

The claim capability is minted by the operator-authorized `CoverPolicy("authorize")`, fixes
the claim id, loss id, amount, assessed loss and non-cover recovery, and is attached to the
booking through `BookingContract("attachClaim")`. It is not included in policy state or
`info`. `authorize` is attached-only and refuses a repeated `claimId`. An unattached policy
may use the operator `pay` arm; a guest or provider cannot pay itself. `expire` refuses an
attached policy; the booking's terminal settle closes it through `settleKey`.

### CoverClaim

Embedded in `CoverPolicy` for deterministic damage/cancellation claims in Phase 1; a
separate cell only for liability/title claims with an independent evidence lifecycle.

```
claimId, policyId, subjectId, claimant, trigger, amountClaimed,
evidenceHash, atHeight, status, awarded, depositPart, coverPart
```

### CoverPool

Pooled custody for premiums, capital, reserves and payouts. One pool per facility/epoch/
class plus a platform master pool. Custody is an ERTP purse held in closure, not an r-cash
account; the pool resolves `Payments("issuer")`, keeps its purse private, and pays through
`Payments("depositFacet")`.

```
poolId, operatorId, assetId, capital, premiumIn, premiumRefunded,
claimsPaid, feesOut, outstandingCover, capacity, solvencyBps, reserveCap,
reserves, policies, paidFor, status, ops, nonce
```

`CoverPool("configure", capacity, solvencyBps, reserveCap)` is operator-only. `pause` stops
new binds and `resume` restores them. `reserve` refuses a deposit that would take a payer's
reserve above `reserveCap`, returns the payment and leaves pool state unchanged. `release`
and `close` refuse an attached policy, require the measured payment plus `entry.paid` to
equal the cap, and derive `claimsPaid` from `entry.paid`, not a caller-supplied number. A
missing pool entry is treated as already settled by `settleKey` so a booking terminal settle
is idempotent.

## Claim and payout order

1. The subject contract records the claim and evidence.
2. Deposit/collateral is applied first, up to the effective deposit or deductible.
3. The responsible party's deductible is retained.
4. The pool pays the remaining covered amount, capped at `coverageCap`.
5. A second policy may pay only the unrecovered excess of the same loss; one `lossId` caps
   total recovery at the assessed loss.
6. A policy cannot reopen a terminal booking. The booking terminality and slot release
   happen before Bond pay and pool pay; any failure after value moves rolls the whole deploy
   back.

## Premium funding

- **Guest-paid guest cover:** collected inside the guest's atomic book deploy. Failure rolls
  back rent, deposit, premium, slots and policy creation.
- **Provider-paid provider cover:** the provider prefunds a reserve at listing activation or
  on a schedule. The guest deploy may debit the reserve only for a bounded, offer-derived
  premium with a booking id and replay guard. A guest deploy never withdraws from a provider
  account.
- **Platform-funded protection:** the platform prefunds a master pool from its fee share;
  per-subject certificates debit the pool. The platform is the master insured; the
  provider/guest is the certificate beneficiary.

## r-sure boundary

r-sure is used at the facility layer, not as a per-booking placement:

- Facility solvency and capacity read r-sure `SureMath` (`solvencyStats`,
  `capacityLimit`, `requiredSolvency`) through `component:sure-adapter`; the pool no longer
  re-derives the ratio;
- Facility-level Risk, priced with `SureMath.varianceRate`, `varianceGap` and
  `loadedPremium`, backed by a master policy or pool;
- r-sure capital/reinsurance for excess-of-loss and aggregate stop-loss above the r-share
  pool retention;
- r-share certificates for the per-subject policy, claim and payout.

r-sure's single-insured, human-gated per-risk Policy is not minted per small booking. A full
r-sure policy per booking is rejected in this design.

## Invariants

- **C1 Payer:** `premiumPayer ∈ {insured, platform}`; never the counterparty.
- **C2 Premium conservation:** premium is paid once and split between pool, platform fee and
  any facility/broker leg; no money creation.
- **C3 Claim conservation:** `depositPart + coverPart + otherRecovery == award`; total
  recovery never exceeds the assessed loss.
- **C4 Cap and deductible:** `coverPart <= min(coverageCap, award - depositPart)`;
  `depositPart <= effectiveDeposit`.
- **C5 Pool solvency:** `cash >= solvencyBps * outstandingCover / 10000`; `pay` refuses
  `"solvency"` before moving value and the subject remains retryable.
- **C6 Single terminal outcome:** a cover claim cannot reopen a terminal booking.
- **C7 Token gate:** a fixed `CoverClaim` token, minted by the operator-authorized
  `CoverPolicy("authorize")` and attached through `BookingContract("attachClaim")`, pays an
  attached policy once for the fixed claim/loss/amount. The booking calls it through
  `bcCoverPay`; no release capability can pay.
- **C8 Premium floor:** `premiumTotal >= loadedPremium(expectedLoss, varianceBps, loadBps)`.
- **C9 Liability share:** `approval.liability.shareBps` is an indemnity/co-insurance input,
  not an engineering-variance signal.
- **C10 Subject kinds:** the policy engine is identical for booking, ticket, session and
  service contract; use case is configuration.
- **C11 Evidence:** an evidence hash is an anchor, not proof; adjudication remains a trust
  point.
- **C12 Disclosure:** a covered deposit must show the deductible, cap, exclusions and claim
  path before the guest books.
- **C13 Claim freeze:** after a `claimDeposit`, a second deposit claim cannot overwrite the
  loss; after `attachClaim`, the loss, deposit part and cover part are frozen.
- **C14 Claim token:** an attached policy pays only through the operator-authorized fixed
  claim token, once per claim, for the fixed amount.
- **C15 Attached expiry:** an attached policy cannot be expired or settled outside the
  booking's terminal settle; the booking closes it through `settleKey`.
- **C16 Terminal settle idempotence:** a booking terminal settle treats a missing pool
  entry as already settled and cannot be blocked by operator close/release.
- **C17 Positive premium:** every active offer has `premiumTotal > 0`; zero-premium cover
  cannot reserve capacity.

## Non-goals

- Not a regulated insurer or broker. r-sure is explicitly not an insurer.
- No automatic truth from evidence or telemetry.
- No elimination of all deposits; a first-loss/deductible remains.
- No new Terms fields and no change to the 20-field terms hash.
- No per-booking r-sure Slip/Policy.
- No shared hot-path pool with unbounded liability; pools are sharded and capped.
