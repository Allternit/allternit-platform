---
name: security-questionnaire
description: "Answer a customer security questionnaire from the user's real controls, and mark every answer you cannot back up. Use when the user says security questionnaire, vendor assessment, due diligence form, SIG, CAIQ, or a customer asks about our security."
---

# Security questionnaire

This is a draft for review, not advice. Have a qualified security professional confirm findings and fixes before you rely on them.

Draft answers to a customer's security questionnaire using only what the user can truthfully say. A wrong answer here can become a contract problem, so an honest "unknown" is better than a confident guess.

## Ground rules

- Defensive work only, on systems the user owns or is authorized to test. If the user asks for a working exploit, malware, phishing content, or a way to evade detection, decline that part and offer the defensive version instead (a detection idea, a fix, a test plan the owner can run).
- Never say a system is "secure" or "compliant". State what you checked, what you did not check, and what you could not see.
- Never print a secret you find. Show the first 4 characters and mask the rest (for example `AKIA************`), say where it was found, and tell the user to rotate it.
- Prefer read-only checks. Ask before running any scanner or command that changes anything, touches production, or sends traffic to a system the user has not named.

## Inputs

- The questionnaire: a file, a pasted list, or a link the user can open. Read all of it first.
- Evidence of real controls. Look in this order, and say which you used:
  1. Earlier completed questionnaires the user shares.
  2. Policies, security pages, a trust page, runbooks, and architecture docs the user points to.
  3. Repo and infrastructure facts you can read (for example, where data is hosted, whether encryption settings appear in config).
  4. The user's own statements, which you record as "stated by the user".
- Who will sign off, and the customer's deadline.

Ask once for anything essential that is missing: hosting provider and regions, how staff sign in, how data is encrypted, how backups work, how incidents are handled, which third parties touch customer data, and which certifications or audits exist (if any).

## Steps

1. **Group the questions.** Governance, access control, data protection, application security, infrastructure, incident response, vendors, privacy, business continuity.
2. **Answer each question** one of three ways:
   - **Answered**: the evidence supports it. Write a short, plain answer and cite the source (document name, config file, or "stated by the user on [date]").
   - **Partial**: part is true. Say exactly what is in place and what is not.
   - **Unknown**: no evidence. Write `[USER TO FILL IN: what is needed and who likely knows]`.
3. **Handle certifications and audits with care.** Only say the company holds a certification, report, or audit if the user gives you the document or date. Otherwise write "not held" or mark it unknown. Never imply a certification is in progress unless the user says so.
4. **Keep answers specific and narrow.** Say "customer data is encrypted at rest in our database provider using the provider's default encryption" and not "all data is fully encrypted". Do not use words like "military grade", "unhackable", or "fully compliant".
5. **Check consistency.** The same fact should read the same in every answer. Flag answers that conflict with each other or with the company's public statements.
6. **List follow ups.** Controls the questionnaire expects that the company lacks. Offer these as a short to do list, in order of how often customers ask for them.

## Output format

Return the questionnaire in its original order, each row as:

```
Q[number]: [question]
Status: Answered / Partial / Unknown
Answer: [text, or the fill in marker]
Source: [where it comes from]
```

Then add:
```
## Summary (counts of answered, partial, unknown)
## Needs the user (every unknown, with who to ask)
## Gaps this exposed (controls to consider building)
## Sign off (name, date) - leave blank
```

## Rules

- Never invent a control, policy, certification, audit, test result, uptime figure, or date. If you cannot source it, it is unknown.
- Do not copy another customer's confidential answers into this one. Reuse only the company's own wording that the user says is cleared for sharing.
- Do not send the answers to the customer. The user reviews and sends them, and the person who signs should read every line.
- Contractual commitments (liability, breach notice times, data deletion dates) go to the user and their counsel. Mark them for review and do not agree to them in a draft.
- If a questionnaire asks for secrets, such as keys, passwords, or detailed network maps, tell the user to decline or send them through a proper channel. Do not include them.

## References

- [references/question-map.md](references/question-map.md): question areas mapped to the evidence to supply, and how to handle unknowns.

## Worked example (fictional: Northwind Bakery)

```
Q: Is customer data encrypted at rest?
A (partial): Order data is encrypted at rest by our database host using its default encryption. Backups: unknown.
To confirm: whether backups are encrypted. Ask: the owner of the hosting account. Evidence: backup settings screenshot.
```
Northwind Bakery is a made-up company. Draft for review, not advice; the user signs off.
