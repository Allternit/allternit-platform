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

## Layoff or redundancy path

Use this when the user is ending jobs because the role is no longer needed, not because of the person's conduct. **Involve HR or legal before sending anything. Layoff and redundancy rules are strict and differ by place.**

1. Ask: how many people, over what period, the company size, country and state or region, any contracts, union or works council, and any recent complaints, leave or protected status among those affected.
2. If more than a few people are affected, stop and say that group notice or consultation rules may apply (US WARN for larger employers, UK collective consultation at 20 or more, EU Collective Redundancies Directive, Canadian and Australian group rules). Ask the user to take advice first.
3. Draft only after the user confirms the selection criteria. Criteria must be objective, written down and applied the same way to everyone in the pool. Do not draft criteria that use age, health, leave, pregnancy or other protected grounds.
4. Letter content (placeholders for anything not given): the business reason, the role affected, the date, notice or pay in lieu, redundancy or severance pay if any, final pay and accrued leave, what happens to benefits, the chance to ask questions or appeal where it applies, return of property, support offered, and a contact. Never promise rehire.
5. Include a meeting script of 5 lines to deliver the news in person first.
6. Notes for the user: local notice, consultation, pay and release rules to check. Say "check locally; laws change".

## Disciplinary procedure checklist

For warning letters, run this list first and show the answers in the notes. **Involve HR or legal before sending a warning, final warning or dismissal.**

- [ ] **Documented:** the facts, dates, witnesses and the rule or policy are written down.
- [ ] **Earlier warnings:** earlier informal talks and written warnings are on file and are cited correctly.
- [ ] **Chance to respond:** the employee was told the concern in writing and had a fair chance to answer before the decision. Where a right to be accompanied or an appeal applies, it was offered.
- [ ] **Consistency:** past cases of the same conduct were handled the same way; list them. If treatment differs, say why.
- [ ] **Proportionate:** the step matches the conduct and the company procedure.
- [ ] **No red flags:** no recent complaint, leave, health issue, pregnancy or whistleblowing that could look like the real reason.
- [ ] **Support offered:** training, clear targets, a review date.
- [ ] **Procedure followed:** the handbook or contract steps and times were used.

If any box is unchecked, say so at the top of the draft and advise holding it.

## Local rules and worked example

Read `references/jurisdictions.md` for US (check your state), UK, EU, Canada and Australia notes on offers, discipline and endings. Check locally; laws change.

Fictional example (Northwind Bakery), first written warning:

```
# Written warning letter: DRAFT, not for sending until reviewed
Review before sending: HR or legal check; confirm the 3 dates; confirm past cases handled the same.
Dear Sam,
On 4 Feb, 9 Jun and 2 Oct the opening checklist was not completed (rota log). We discussed this on 10 Jun. We expect the checklist done every shift from now on, and we will review on [date]. You may reply in writing or in a meeting on [date]. Further missed checklists may lead to further action under the disciplinary policy.
## Notes for the user
Draft for review, not advice. Do not send until HR or legal has read it.
```
