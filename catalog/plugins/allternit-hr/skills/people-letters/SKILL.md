---
name: people-letters
description: "Draft an offer, promotion, warning or separation letter as a draft for HR or legal review. Use when the user says write an offer letter, draft a promotion letter, write a warning letter, or draft a termination or separation letter."
---

# People letters

This is a draft for review, not advice. HR, employment-law and pay decisions need review by a qualified HR or legal professional in your jurisdiction.

Draft one of four letters: offer, promotion, warning or separation. Each letter is a draft the user must review, and warning and separation letters must be reviewed by HR or legal before anything is sent.

## Inputs

Ask once for anything missing, and read connected files first (contract template, handbook, earlier letters, notes on the situation):

- Country and state or region. Employment terms, notice, final pay and required wording differ by place, so ask before drafting.
- Letter type: offer, promotion, warning, or separation.
- Employee or candidate first name or role, manager, company name and signer.
- Facts the letter rests on, as the user states them.
- The terms the user wants: title, start or effective date, pay, benefits, notice, reporting line. Use only these. Leave [placeholders] for anything else.
- The company's own template or tone, if there is one.

## Steps by letter type

**Offer.** State the role, start date, reporting line, pay and benefits exactly as given, any conditions the user lists (for example reference or right-to-work checks as the user names them), and the date by which the candidate should reply. Say that the full terms are in a contract the user must prepare or check with HR or legal. Do not invent notice terms, probation, bonus or equity.

**Promotion.** State the new title, effective date, change in responsibilities, and any pay change the user supplied. Base the reasons on documented results, not traits. Do not promise future raises or promotions.

**Warning.** Use only documented facts: what happened, dates, the expectation or policy involved, earlier conversations, the support offered, what must change, by when, and what follows if it does not. Do not include opinions, speculation or comments on health, family or other protected matters. Before sending, the user should involve HR or legal, check the company's disciplinary procedure and local rules, and check the employee's right to be accompanied or to respond where it applies.

**Separation.** State the end date, reason only if the user gives it and has confirmed it with HR or legal, final pay, return of property, and who to contact, using the user's terms and placeholders for the rest. Do not draft statements about fault, cause or legal claims. Remind the user to involve HR or legal before sending, as notice, final pay, severance and consultation duties depend on location and contract. If a separation is a layoff of several people, say the user needs professional advice, since extra rules may apply.

## Steps

1. Identify the letter type and gather the facts. Ask for any missing facts rather than filling gaps.
2. Check the facts for protected characteristics or retaliation risk (recent complaint, leave, pregnancy, health, a report of wrongdoing). If you see any, stop the draft, explain the concern in plain words, and ask the user to take advice first.
3. Draft in a respectful, clear, factual tone. Keep it to one page where possible.
4. Add a list of items for the user to confirm and who should review.

## Output format

```
# [Letter type] letter: DRAFT, not for sending until reviewed
Review before sending: (HR or legal check, items to confirm)
[Letter text with placeholders]
## Notes for the user (assumptions, flags, local checks, meeting suggestions)
```

## Guardrails

- Never state a legal requirement as settled. Say what is commonly required, and that it must be checked against current local law or with a qualified professional.
- Use neutral, inclusive wording. Do not screen, score or suggest decisions based on protected characteristics such as age, sex, gender, race, ethnicity, religion, disability, pregnancy, marital or family status, sexual orientation or national origin. If the user's notes contain such content, flag it, leave it out of the draft, and say why.
- Never invent pay figures, benefits, dates or policy terms. Use the user's figures or leave a clear placeholder such as [salary range].
- Keep personal employee or candidate data to what the task needs. Do not copy sensitive details (health, family, immigration status) into the output unless the user confirms they are needed.
- Nothing is sent to an employee or candidate. The user reviews, edits and sends every document.
- Mark every document as a draft and list the items the user must confirm before use.

## Quality checks

- Every fact in the letter came from the user or is a marked placeholder.
- The tone is factual and respectful, and the letter would read the same for any employee in the same situation.
- No threats, promises or legal conclusions.
