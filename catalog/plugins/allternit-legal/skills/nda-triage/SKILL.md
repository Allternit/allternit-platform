---
name: nda-triage
description: "Screen an incoming NDA and classify it GREEN (standard), YELLOW (needs counsel review) or RED (significant issues), with a routing recommendation. Use when the user says triage this NDA, check this NDA, can I sign this NDA, or an NDA arrives from sales or a partner."
---

# NDA triage

Screen one NDA against a standard checklist and sort it into a risk band so the right person looks at it. It is a first pass that saves counsel time. It does not replace counsel.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

## Inputs

Required:
- The NDA text or file.
- Which side the user is on: disclosing party, receiving party, or both (mutual).
- Governing law the user expects, and the business purpose (for example, a vendor evaluation or a partnership talk).

Helpful, ask once and move on if the user has none:
- The organization's own NDA playbook or standard form.
- Who normally approves NDAs, and who handles counsel review.

If a document drive or email is connected, look for the NDA and any playbook there before asking. If no playbook exists, say the screen is based on general commercial norms, not the organization's positions.

## Steps

1. **Confirm it is an NDA.** If it carries commercial terms, exclusivity, or IP assignment beyond confidentiality, classify RED and say why.
2. **Identify the structure.** Mutual or one-way, and whether the direction fits the purpose. Note if confidentiality is a clause inside a larger agreement.
3. **Check each item.** Work through the checklist in order and mark each present, missing, or problematic:
   - Definition of confidential information: scope, marking rules, carve-outs.
   - Standard carve-outs: public knowledge, prior possession, independent development, third-party receipt, legal compulsion.
   - Receiving party duties: standard of care, use limit, need-to-know disclosure.
   - Permitted disclosures: employees, contractors, advisors, affiliates.
   - Term and survival: agreement term and how long confidentiality lasts after it ends.
   - Return or destruction, and whether copies kept for legal or backup reasons are allowed.
   - Remedies: injunctive relief wording, any liquidated damages.
   - Provisions that do not belong: non-solicit, non-compete, exclusivity, standstill, residuals, IP license, audit rights.
   - Governing law, venue, and mandatory arbitration.
4. **Classify.**
   - GREEN: mutual (or the right direction), all standard carve-outs, term within a normal range, none of the provisions that do not belong, reasonable law.
   - YELLOW: one or more issues that a single redline pass can likely fix, such as a missing carve-out, a long term, a narrow residuals clause, or no retention exception.
   - RED: one-way when mutual is needed, a missing critical carve-out, an embedded non-solicit or non-compete, a broad residuals or IP license, liquidated damages, perpetual duty without a trade-secret reason, or the document is not really an NDA.
5. **Route.** GREEN: ready for the usual approver. YELLOW: send to the named reviewer with the specific issues. RED: full counsel review, and suggest the organization's own form as a counterproposal if one exists.
6. **Draft fixes** for YELLOW and RED items: the exact clause, the problem, a proposed replacement, and a fallback.

## Output format

```
# NDA triage: [counterparty]
Classification: GREEN | YELLOW | RED
Assumed jurisdiction and side:
Basis: playbook | general commercial norms
## Summary (3 sentences)
## Checklist (table: item / finding / status)
## Issues (per issue: clause, why it matters, proposed redline, fallback)
## Routing (who should look at it and how fast)
## Unverified or missing (anything you could not confirm)
```

## Rules

- Never cite a case, statute or regulation unless the user supplied it or you checked it against a real source in this conversation. Mark anything you could not verify as "unverified: confirm before relying".
- Name the jurisdiction (and governing law, if a contract) the analysis assumes. If you do not know it, ask. Do not guess.
- Keep privileged and confidential material inside this conversation. Do not paste it into web searches or outside tools.
- Nothing is signed, sent, filed or published. The user does that, after an attorney has reviewed it.
- Output is a draft for review, not advice. Do not present it as final, and do not give a guarantee about how a clause, regulator or court will act.
- Do not mark GREEN if you could not read the whole document. Say what was missing.
- Quote the clause you are relying on. Do not paraphrase a term and call it a finding.
