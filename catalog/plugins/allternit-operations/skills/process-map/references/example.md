# Worked example: Northwind Bakery (fictional)

Process: custom cake order, from phone call to pickup. Owner: shop manager. Source: user description.

## As-is flowchart (handoffs marked with ==>)
```mermaid
flowchart TD
  A[Customer calls - Counter staff] ==> B[Write order on paper pad - Counter staff]
  B ==> C[Pass pad to baker at 4pm - Counter staff to Baker]
  C --> D{Order clear?}
  D -- No --> E[Baker calls customer back - Baker]
  E --> D
  D -- Yes --> F[Bake and decorate - Baker]
  F ==> G[Hand to counter - Baker to Counter staff]
  G --> H[Customer pickup - Counter staff]
```

## As-is table
| # | Step | Owner | Tool | Work time | Wait time | Problem type |
|---|------|-------|------|-----------|-----------|--------------|
| 2 | Write order | Counter staff | Paper pad | unknown | 0 | Rework (missing details) |
| 3 | Pass pad | Counter staff | Paper pad | unknown | until 4pm | Wait, handoff |

## Findings
1. Orders wait for the 4pm handoff (wait, handoff). Evidence: user said the pad moves once a day.
2. Callbacks after unclear orders (rework). Evidence: user said it happens "a few times a week"; count unknown, so measure it.

## Change table
| Change | Problem it fixes | Effort | Owner needed |
|--------|------------------|--------|--------------|
| Proposed: shared order form with required fields | Rework | user to confirm | Shop manager |
