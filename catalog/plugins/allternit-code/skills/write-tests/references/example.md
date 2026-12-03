# Example: test file for northwind-orders

Matches the repo's existing style (vitest, `describe` per module, plain
`expect`, real in-memory SQLite, clock mocked at the edge).

```ts
// tests/pricing.test.ts
import { describe, it, expect, beforeEach } from "vitest";
import { priceCart } from "../src/orders/pricing";
import { makeDb, seedCustomer } from "./helpers";

describe("priceCart loyalty discount", () => {
  let db: ReturnType<typeof makeDb>;
  beforeEach(() => { db = makeDb(); });

  it("gives no discount at 4 past orders", () => {
    const c = seedCustomer(db, { pastOrders: 4 });
    expect(priceCart(db, c.id, [{ sku: "A1", qty: 1 }]).totalCents).toBe(4800);
  });

  it("takes 10% off the subtotal at exactly 5 past orders", () => {
    const c = seedCustomer(db, { pastOrders: 5 });
    // 4000 subtotal - 400 discount + 800 shipping
    expect(priceCart(db, c.id, [{ sku: "A1", qty: 1 }]).totalCents).toBe(4400);
  });

  it("rejects an empty cart", () => {
    const c = seedCustomer(db, { pastOrders: 5 });
    expect(() => priceCart(db, c.id, [])).toThrow("cart is empty");
  });
});
```

## Covers
No discount below 5, discount at the boundary, shipping excluded, empty cart.

## Not covered
Refunded orders counting towards 5: behaviour is undecided (asked in PR 212).

## Proof
Reverted `pricing.ts:48`; the boundary test failed with `4800 != 4400`.
Restored; 3 passed, 3 times, in random order.
