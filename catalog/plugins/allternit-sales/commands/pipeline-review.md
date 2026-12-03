---
description: Review pipeline health, rank deals, flag risks and produce a weekly action plan
argument-hint: "<segment, rep, or pipeline export>"
---

Review this pipeline: $ARGUMENTS

Source the data from a connected CRM if there is one. Otherwise ask the user to paste or attach a deal list (CSV or text) with: deal name, amount, stage, close date, last activity date, owner, and number of contacts. If columns are missing, work with what exists and say what that limits.

Steps:

1. **Clean the list.** Note duplicates, missing amounts, and missing close dates before you analyze. Do not fill blanks with guesses.
2. **Flag risks.** Stale deals (no activity in 14 or more days), stuck deals (same stage 30 or more days), past close dates, single-threaded deals (one contact), and large deals with no next step.
3. **Rank.** Group deals into: close this week, close this month, and nurture. Give a one-line reason for each of the top 10.
4. **Pipeline shape.** Totals by stage and by close month, and any month that looks thin or crowded. Report numbers as they are in the data.
5. **Hygiene.** List records the user should fix so the data can be trusted.
6. **Action plan.** The three most useful actions this week, each with the deal, the action, and why.

Output format: a health summary (what is solid, what is not, in plain words, no invented score unless the user asks for one and you state the rule), the priority actions, the deal table, the risk lists, the hygiene list, and the pipeline shape.

Rules: analysis from the data only. Do not predict that a deal will close. Do not change CRM records or message anyone; offer drafts for follow-ups the user can send.

## Questions to ask when data is thin

- Which stage names does the team use, and in what order?
- What counts as stale for this team? Default is 14 days, change it if the user says so.
- Is there a target for this review (a quarter, a rep, a segment)?
- Are there deals the user already knows are dead that should be excluded?

## Quality checks

- Totals in the summary equal the sum of the deal table.
- Each flagged deal names the rule that flagged it.
- Each action in the plan names a deal and a concrete step.
- Nothing is called "likely to close" without the user's own basis.
- Missing data is listed, not hidden.

## Not in scope

- Updating records, messaging customers, or reassigning deals.
- Compensation or quota decisions about people. Keep the review about deals.

## Example risk line

"Acme renewal, $24,000, negotiation: no activity for 19 days and one contact. Rule: stale 14+ days and single-threaded. Action: ask the user to confirm a second contact and book a call this week."

## Table columns for the deal list

Deal, owner, amount, stage, close date, days since last activity, days in stage, contacts, flags, next step.

## Sizing the review

- Under 25 deals: review every deal.
- 25 to 100 deals: review the top 25 by amount and every flagged deal.
- Over 100 deals: ask for a segment or owner to start with, and say what you did not review.

## Tone

Direct and useful. Say what the data shows, name the uncertain parts, and leave judgment about people out of it.

If the user names a rep or segment, filter to it and say how many deals that left.
