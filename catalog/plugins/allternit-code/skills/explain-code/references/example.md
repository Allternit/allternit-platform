# Example: explaining `createOrder` in northwind-orders

Question: "What happens when someone clicks Place order?"

## In one paragraph
`createOrder` checks stock, prices the cart, charges the card, then writes
the order. If the charge fails, nothing is written.

## How it flows
1. The route validates the body (`src/api/orders.ts`: `postOrder`).
2. Stock is reserved for each line (`src/orders/stock.ts`: `reserve`).
3. The price is computed (`src/orders/pricing.ts`: `priceCart`).
4. The billing service charges the card over HTTP
   (`services/billing/charge.py`: `charge`).
5. The order row and its lines are saved in one transaction
   (`src/orders/repo.ts`: `insertOrder`).
6. A confirmation email is queued (`src/mail/queue.ts`: `enqueue`).

## The parts
- `src/orders/`: TypeScript API and rules.
- `services/billing/`: Python service that talks to the payment provider.

## Worth knowing
- Stock is reserved before the charge. A failed charge releases it in
  `createOrder`'s `finally` block; a crash between the two leaves the
  reservation until the 15-minute expiry job runs.

## Not checked
- The expiry job (`jobs/expire_reservations.py`); I read its name, not the code.
