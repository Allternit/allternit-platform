# Example: postmortem for northwind-orders

# Postmortem: Duplicate charges after billing timeout
Date: 2026-11-18   Duration: 52 min   Severity: Sev 2   Status: Draft

## Summary
Between 14:03 and 14:55 UTC, 37 customers were charged twice because the
API retried a charge that had already succeeded.

## Impact
37 customers, 74 charges, 37 refunds issued by 16:30. No data loss.

## Timeline
| Time (UTC) | Event |
| --- | --- |
| 13:58 | Deploy 2026.11.18-2 raises billing client timeout to 3 s from 10 s (inferred from config diff) |
| 14:03 | First duplicate charge (billing logs) |
| 14:31 | Support reports a double charge |
| 14:44 | On-call finds retry in `createOrder`; retries disabled |
| 14:55 | Duplicates stop |

## Root cause
The client timed out at 3 s while the provider took 4 s to confirm. The
retry sent a second charge with a new idempotency key, because the key was
built from a timestamp. Contributing: no alert on charges per order.

## Detection and response
Found by a customer report after 28 minutes. No alert covered it.

## What went well
Refund script was ready and ran without edits.

## Follow-up actions
| Action | Type | Owner | Due |
| --- | --- | --- | --- |
| Derive idempotency key from the order id | Prevent | Billing team | 2026-11-25 |
| Alert on more than 1 charge per order | Detect | On-call | 2026-11-27 |

## Open questions
- Why did the provider slow down at 14:00? Waiting on their report.
