---
name: contract-review
description: "Review a commercial contract clause by clause against a negotiation playbook, rate each deviation GREEN, YELLOW or RED, and draft redline language. Use when the user says review this contract, redline this agreement, what should I push back on, or shares a vendor, customer or partner agreement."
---

# Contract review

Read a contract, compare it to the user's standard positions, and produce a ranked list of issues with proposed language. The goal is a review the user's attorney can finish quickly, not a final opinion.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

## Inputs

Required:
- The contract (file or pasted text).
- Which side the user is on: customer, vendor, licensor, licensee, partner.
- The governing law in the contract, or the jurisdiction the user cares about.

Helpful, ask once:
- The organization's playbook (standard positions, acceptable ranges, escalation triggers).
- Deal context: value, urgency, how much leverage the user has, and the commercial points already agreed.
- Anything the user already knows is a deal breaker.

Check connected drives and email for a playbook before asking. With no playbook, say the review is "based on general commercial standards", and offer to help write one afterward.

## Steps

1. **Identify the contract type** (SaaS, services, license, procurement, partnership). This sets which clauses matter most.
2. **Read the whole document first.** Clauses interact: a broad indemnity may be softened or made worse by the liability cap, so do not rate clauses in isolation.
3. **Review the material clauses.** For each, note the key terms and the common problems:
   - Limitation of liability: cap amount, who it binds, what sits outside the cap, excluded damages.
   - Indemnification: mutual or one-way, triggers, caps, control of defense.
   - Intellectual property: ownership of existing and new IP, license scope, feedback grants.
   - Data protection: need for a data processing agreement, sub-processors, breach notice time, transfers, deletion.
   - Term and termination: renewal, notice windows, convenience exit, cure period, transition help.
   - Governing law and disputes: law, venue, arbitration, jury and class waivers, fee shifting.
   - Also payment, warranties, confidentiality, assignment, and anything unusual.
4. **Rate each deviation from the playbook.**
   - GREEN: matches or beats the standard. Note and move on.
   - YELLOW: outside standard but negotiable. Give redline text and a fallback.
   - RED: outside the acceptable range or hits an escalation trigger. Explain the risk, give alternative language, name who should decide.
5. **Write the redlines.** Exact, insertable language, balanced in tone, with a one or two sentence rationale that could be shared with the other side.
6. **Prioritize.** Tier 1 must-haves, Tier 2 should-haves, Tier 3 concessions you can trade.
7. **Assess the whole.** Is the risk split reasonable across the deal? Say what you could not assess.

## Output format

```
# Contract review: [parties, contract type]
Side, assumed jurisdiction, basis (playbook | general standards)
## Summary (top 3 issues, overall posture)
## Issues by priority
### Tier 1 / Tier 2 / Tier 3
Per issue:
- Clause: section and name
- Current language: exact quote
- Proposed redline: insertable text
- Why: 1 or 2 sentences
- Rating: GREEN | YELLOW | RED
- Fallback: if the first ask is refused
## Clauses reviewed with no issue
## Missing clauses worth adding
## Open questions and unverified points
## Suggested next steps
```

## Rules

- Never cite a case, statute or regulation unless the user supplied it or you checked it against a real source in this conversation. Mark anything you could not verify as "unverified: confirm before relying".
- Name the jurisdiction (and governing law, if a contract) the analysis assumes. If you do not know it, ask. Do not guess.
- Keep privileged and confidential material inside this conversation. Do not paste it into web searches or outside tools.
- Nothing is signed, sent, filed or published. The user does that, after an attorney has reviewed it.
- Output is a draft for review, not advice. Do not present it as final, and do not give a guarantee about how a clause, regulator or court will act.
- Quote the contract exactly when you cite it. Give the section number.
- Do not invent a playbook position. If the playbook is silent, say so and mark the rating as general-standards.
- Do not send redlines to the other side. The user does that after review.
