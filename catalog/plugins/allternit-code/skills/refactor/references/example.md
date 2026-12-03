# Example: refactor plan for northwind-orders

## Goal
After this, `createOrder` is easier to change because stock, pricing and
billing are separate functions instead of one 180-line body.

## Safety net
- `pnpm test orders`: 52 passed before.
- `createOrder` has no test for "charge fails after stock reserved". Add a
  characterization test that pins today's behaviour (reservation released,
  no row written) before any edit.

## Steps (one commit each, tests run after each)
1. Rename `doIt` to `reserveStock` (`src/orders/create.ts:22`). Move only.
2. Extract `priceCart(cart)` from lines 60-118. No logic edits.
3. Extract `chargeCustomer(order)` from lines 120-160.
4. Replace the `isRetry` flag passed through three layers with a field on
   the order. Check callers: `src/api/orders.ts:31`, `jobs/retry_failed.ts:14`.
5. Delete the unused `legacyTotal` function (no callers; searched).

## Out of scope
- The float rounding in `services/billing/quote.py:33` looks like a bug. Not
  fixed here; noted for its own change.

## Behaviour
Unchanged. Same tests pass; no output, message or ordering changes.
