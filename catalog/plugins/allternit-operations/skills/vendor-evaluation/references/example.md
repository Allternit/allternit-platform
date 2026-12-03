# Worked example: Northwind Bakery (fictional)

Buying: a card terminal. Figures below are made up for the example. In a real run every fact is marked User supplied, Document, Public source or Not confirmed.

## Criteria and weights
| Criterion | Weight | Why |
|-----------|--------|-----|
| Total yearly cost | 40 | Margins are thin |
| Ease of use | 30 | Seasonal staff |
| Support hours | 20 | Open 6am |
| Reporting | 10 | Month-end |

## Scoring matrix (1 to 5, 5 best)
| Criterion | Weight | Vendor A | Vendor B | Evidence |
|-----------|--------|----------|----------|----------|
| Total yearly cost | 40 | 4 | 3 | User supplied quotes |
| Ease of use | 30 | 3 | 5 | Document: demo notes |
| Support hours | 20 | 5 | 2 | Not confirmed for B |
| Reporting | 10 | 3 | 4 | Public source |

## Totals and formula
Total = sum of (weight x score) / 100.
- Vendor A: (40x4 + 30x3 + 20x5 + 10x3) / 100 = (160 + 90 + 100 + 30) / 100 = 3.80
- Vendor B: (40x3 + 30x5 + 20x2 + 10x4) / 100 = (120 + 150 + 40 + 40) / 100 = 3.50

## Sensitivity
If B's support turns out to be 4 instead of 2: (120 + 150 + 80 + 40) / 100 = 3.90, and B ranks first. Confirm B's support hours before deciding.

## Recommendation
A leads by 0.30, but the lead depends on one unconfirmed fact. Contract terms go to the Legal plugin's contract-review skill.
