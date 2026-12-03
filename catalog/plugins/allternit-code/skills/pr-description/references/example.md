# Example: PR description for northwind-orders

Apply loyalty discount to the item subtotal

## What
Customers with 5 or more past orders get 10% off the item subtotal at
checkout. Shipping is not discounted.

## Why
Closes #198. Marketing promised the discount from 1 December.

## How
`priceCart` in `src/orders/pricing.ts` now takes the order count and applies
the discount in integer cents. The Python quote service
(`services/billing/quote.py`) uses the same rule through a shared fixture of
cases, so both sides agree.

## Verify
- `pnpm test pricing`: 14 passed (3 new: 4 orders, 5 orders, shipping excluded).
- `pytest services/billing -k quote`: 9 passed.
- Manual: not run against the payment sandbox.

## Risk
Medium: changes what is charged. No migration. Roll back by reverting; past
orders keep the price stored on the order row.

## Review notes
Start at `pricing.ts:40-70`. `tests/fixtures/discount_cases.json` is data only.
