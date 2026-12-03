# Example: review of a change in northwind-orders

Fictional repo. Change: "Apply loyalty discount at checkout" (PR 212).

## Summary
Adds a 10% discount for customers with 5 or more past orders. The core
calculation is right; two paths can charge the wrong amount, and the tests
miss both. Assumed intent: discount applies to the item subtotal, not shipping.

## Blocking
1. `src/orders/pricing.ts:48` The discount is applied to `order.total`, which
   already includes shipping. Trigger: a 40.00 subtotal with 8.00 shipping
   gets 4.80 off instead of 4.00. Fix: use `order.subtotal`.
2. `services/billing/charge.py:91` `except Exception: return None` hides a
   failed charge, and the caller treats `None` as "no charge needed".
   Trigger: the payment API times out; the order ships unpaid. Fix: raise
   `ChargeFailed` and let `create_order` roll back.

## Should fix
- `services/billing/quote.py:33` The Python quote uses float math while
  `pricing.ts:61` uses integer cents, so totals can differ by 1 cent. Use
  integer cents on both sides.
- `tests/pricing.test.ts:20` Only the 5-order case is tested. Add 4 orders
  (no discount) and exactly 5 (boundary).

## Nit
- `src/orders/pricing.ts:12` `loyaltyOk` reads better as `isLoyaltyCustomer`.

## Questions
- `src/orders/pricing.ts:55` Should a refunded order count towards the 5?

## Not reviewed
`migrations/0042_add_order_count.sql` (generated).
