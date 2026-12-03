# Example: work breakdown (fictional)

Northwind Bakery is a made-up business. Estimates are ranges in working days and rest on the stated assumptions.

# Work breakdown: Northwind Bakery second shop
Scope source: the draft charter dated 2026-01-12. Start: unknown, placeholder 2026-02-02. Prepared 2026-01-14.

## Tasks
| id | Task | Owner | Low days | High days | Depends on | Assumption |
|---|---|---|---|---|---|---|
| T1 | Sign lease | Maya | 5 | 15 | none | Terms agreed in principle |
| T2 | Permit application | Dev | 10 | 30 | T1 | Complete first submission |
| T3 | Order oven and equipment | Dev | 40 | 60 | T1 | Supplier quote holds |
| T4 | Fit-out | Contractor (tbc) | 20 | 35 | T1 | Contractor not yet chosen |
| T5 | Hire and train staff | Head baker | 15 | 25 | T2 | Two bakers, three counter staff |
| T6 | Opening week | Dev | 5 | 5 | T3, T4, T5 | None |

## Critical path
T1, T3, T6: 50 to 80 working days. It changes if the oven lead time moves or fit-out cannot start before the oven arrives.

## Gantt
```mermaid
gantt
  title Northwind second shop (low-end estimate, placeholder start)
  dateFormat YYYY-MM-DD
  section Property
  T1 Sign lease :t1, 2026-02-02, 5d
  T2 Permit application :t2, after t1, 10d
  section Build
  T3 Order oven and equipment :t3, after t1, 40d
  T4 Fit-out :t4, after t1, 20d
  section People
  T5 Hire and train staff :t5, after t2, 15d
  section Open
  T6 Opening week :t6, after t3, 5d
```
The start date is a placeholder; the chart shows the low end only.

## Gaps
- T4 has no named owner or estimate source.
- T2 depends on the permits office, outside our control.
