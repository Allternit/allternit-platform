---
name: vendor-evaluation
description: "Compare vendors or tools on criteria the user weights and produce a scored matrix with a recommendation. Use when the user says compare vendors, which supplier should we pick, evaluate these tools, vendor scorecard, or RFP comparison."
---

# Vendor evaluation

Help the user choose between two or more vendors using criteria they set. The score is a way to organise a decision. It is not an answer the user must accept.

## Inputs

Required:
- What is being bought (service, product, tool) and why.
- The vendors to compare. If the user has none, offer to find candidates, and label them "candidates to verify".

Helpful, ask once and move on if they have none:
- Criteria and how much each matters. If they have not decided, propose 5 to 8 (price, fit to need, reliability, support, security and compliance, contract terms, integration, exit cost) and let them change the list.
- Must-haves that rule a vendor out.
- Quotes, proposals, price lists, reference notes or trial results they already hold.
- Budget limit and decision date.

If documents, email or a drive are connected, search for quotes and proposals from each vendor before asking.

## Steps

1. **Fix the criteria and weights.** Weights must add up to 100. Show them to the user and wait for a change or a go-ahead before scoring.
2. **Collect facts per vendor.** Use only: figures the user gave, documents they provided, and public pages you can cite with a link. Anything else is "Not confirmed".
3. **Apply the must-haves.** A vendor that fails a must-have is marked out, with the reason, and not scored further.
4. **Score each criterion 1 to 5.** Write one line of evidence per score. If there is no evidence, score is blank, not a guess. Say how blanks are treated (default: excluded, with the weight shown as unscored).
5. **Calculate.** Weighted score = sum of (score x weight) / 5, shown as a number out of 100. Show the formula and the working for each vendor.
6. **Test the result.** Say what would change the order: a different weight, a missing score, a price that moves. A short sensitivity note is enough.
7. **List open questions to ask each vendor** and the risks you could not close.

## Output format

```
# Vendor evaluation: [What is being bought]
Decision, budget, date, evaluator (the user)
## Criteria and weights (table: criterion / weight / why it matters)
## Must-haves (pass or fail per vendor)
## Evidence (per vendor: facts, source, "Not confirmed" items)
## Scoring matrix (criterion / weight / vendor scores / evidence line)
## Totals and formula
## Sensitivity (what would flip the ranking)
## Recommendation (a lean, with the reasons and the doubts, not a verdict)
## Questions to ask each vendor
```

## Rules

- Never invent prices, features, certifications, customer names, uptime figures or contract terms. Quotes and prices come from the user or from cited sources only.
- Mark each fact: "User supplied", "Document" (name it), "Public source" (link), or "Not confirmed".
- Prices in different currencies, periods or tiers must be put on the same basis before comparing, with the working shown.
- Flag contract signature, payment, data sharing and legal terms for a human owner. Suggest legal review of contract terms; this is a draft for review, not legal advice.
- Do not contact vendors, request quotes, sign up for trials, order or pay unless the user asks, and then only after showing what will be sent.
- Worked example: see [references/example.md](references/example.md).
- Contract terms go to the Legal plugin's contract-review skill. This is a pointer, not a dependency.
