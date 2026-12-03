---
name: competitive-intelligence
description: "Research competitors and produce a battlecard: positioning, features, pricing signals, recent releases, where we win and lose, and talk tracks. Use when the user says competitive intel, research competitors, how do we compare to [competitor], battlecard for [competitor], or what is new with [competitor]."
---

# Competitive intelligence

Produce a battlecard a seller can use in a live deal. Base it on public sources, mark what is confirmed and what is inferred, and keep it honest about where the competitor is better.

## Inputs

Ask for what is missing:

- The user's company or product, with a link to its site or a short description. Without it you cannot say where it wins.
- Which competitors, or whether you should find the top 3 to 5.
- The segment or deal type that matters (small business, enterprise, a specific industry).
- What the user already knows: past losses, objections heard, pricing seen. Take it as given and label it as the user's input.

## Steps

1. **Research each competitor.** Read their site, pricing page, docs, changelog, blog, job posts, and public reviews. Capture positioning, target customer, main features, pricing model, integrations, and security or compliance claims.
2. **Recent releases.** What shipped in the last 90 days, with dates and links.
3. **The user's side.** The same facts for the user's product and what shipped recently that answers a competitor move.
4. **Compare.** Build a matrix by capability: who has it, partial, or none, and the source. Do not score what you cannot verify.
5. **Where we win, where they win.** Be specific. A card that lists only wins will not be trusted by the team.
6. **Talk tracks.** For each competitor: how to position, 2 or 3 questions that bring out real differences without attacking, and answers to the objections sellers will hear.
7. **Landmines and traps.** Questions a competitor will plant about us, and an honest reply.

## Output format

Default is a Markdown page. If the user wants an interactive version, build a single self-contained HTML file with one tab per competitor and an overview matrix, and save it where the user can open it.

```
# Battlecard: [competitor]
Snapshot | Who they sell to | Pricing signals | Recent releases
Where we win | Where they win | Talk track | Questions to ask
Objection handling | Sources | Confidence (confirmed / inferred / unknown)
```

## Rules

- Public sources only. Do not use leaked material, fake accounts, or private documents.
- Cite every pricing, feature, or customer claim. Mark pricing as "signal" unless it is published.
- Do not disparage. State facts and let the seller position them.
- No promised outcomes ("you will win the deal"). Battlecards inform; they do not predict.
- Date the card. Competitor facts age fast; say to refresh it every quarter.

## Check before you hand it over

- Does every competitor have at least one dated source for pricing and one for features?
- Does the card admit at least one real strength of each competitor?
- Are inferred items labeled as inferred?
- Can a seller use the talk track in a call without reading it aloud word for word?
- Does it say when it was written and when to refresh it?
