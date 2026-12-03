# Example: architecture notes for northwind-orders

# Move order emails to a queue
Status: Proposed   Date: 2026-12-01   Owner: Platform team

## Problem
`createOrder` sends the confirmation email inline. When the mail provider is
slow, checkout takes up to 9 s.

## Constraints
No new infrastructure this quarter; the Python billing service already uses
Redis.

## Options
### A. Keep inline, add a 2 s timeout
Cheap, but a timeout still drops the email.
### B. Redis queue and a worker
New worker process; emails survive a provider outage.

## Comparison
| Criterion | A | B |
| --- | --- | --- |
| Checkout latency | Up to 2 s | Under 100 ms |
| Lost emails | On timeout | None (retried) |
| New moving parts | None | One worker |

## How it fits
```mermaid
flowchart LR
  Web[API: createOrder] -->|enqueue| Q[(Redis queue)]
  Q --> Worker[mail worker]
  Worker --> Mail[Mail provider]
  Web --> Billing[billing service]
  Billing --> Pay[Payment provider]
```

## Decision
B, using the existing Redis.

## Consequences
Emails can arrive seconds late. We need an alert on queue depth.

## Revisit when
Queue depth stays above 500 for 10 minutes, or volume passes 50 orders a minute.

## Open questions
- Who is on call for the worker?
