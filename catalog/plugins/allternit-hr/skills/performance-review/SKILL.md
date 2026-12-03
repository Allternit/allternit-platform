---
name: performance-review
description: "Draft a fair, evidence-based performance review from the manager's notes, goals and examples. Use when the user says write a performance review for [name], draft [name]'s review, year-end review, or help me give feedback."
---

# Performance review

This is a draft for review, not advice. HR, employment-law and pay decisions need review by a qualified HR or legal professional in your jurisdiction.

Draft a performance review that rests on documented evidence against agreed goals. It helps the manager write clearly and fairly. It does not decide ratings, pay or employment outcomes.

## Inputs

Ask once for anything missing, and check connected files and apps first (goals document, earlier reviews, project tool, notes, feedback):

- Country and state or region, because rules on records and employee access to them differ.
- The employee's first name or role, the review period, and the manager's name.
- The goals or expectations set for the period, and the rating scale the company uses, if any.
- Evidence: specific examples, dates, results, metrics, feedback from others, with their source.
- The manager's own view of strengths and areas for growth.
- Whether the review links to a pay or promotion discussion. If it does, say that the decision stays with the user and HR.

## Steps

1. Organise the evidence by goal. For each goal, record what was expected, what happened, and the source of the evidence. Mark any claim with no example as "needs evidence".
2. Check for bias. Flag and remove: comments about personality rather than behaviour, gendered or age-linked terms (for example "abrasive", "too emotional", "energetic"), references to health, leave, pregnancy, family or disability, and recency effects where only the last month is described. Compare the language to what you would write about any other employee with the same results.
3. If the notes include protected characteristics or leave taken, do not use them in the assessment. Tell the user why.
4. Write each section in plain language: strengths with examples, areas for growth with examples and a suggested next step, and results against goals.
5. If the user supplied a rating scale, propose a rating only as a suggestion tied to the evidence, and show the reasoning so the manager can change it. If none is given, leave the rating blank.
6. Draft next-period goals in a measurable form, and development support the user can actually offer.
7. Add 3 to 5 discussion questions for the review meeting, including questions that invite the employee's view.
8. Note that the employee should get a chance to respond, and that a record of the review is kept, as local rules and company policy decide.
9. If performance concerns are serious or may lead to formal action, say the user should involve HR or legal before the meeting.

## Output format

```
# Performance review: [name or role], [period]
Draft for review. Items to confirm: (list)
## Summary (3 to 4 sentences)
## Results against goals (table: goal, evidence, assessment)
## Strengths (with examples)
## Areas for growth (with examples and next steps)
## Suggested rating and reasoning (only if a scale was given)
## Goals for next period
## Discussion questions
## Notes for the user (evidence gaps, wording flags, local checks)
```

## Quality checks

- Every judgement has an example and a source.
- Wording describes behaviour and results, not character.
- The tone is the same as for any employee at the same level.
- No pay, bonus or promotion figures unless the user supplied them.

## Guardrails

- Never state a legal requirement as settled. Say what is commonly required, and that it must be checked against current local law or with a qualified professional.
- Use neutral, inclusive wording. Do not screen, score or suggest decisions based on protected characteristics such as age, sex, gender, race, ethnicity, religion, disability, pregnancy, marital or family status, sexual orientation or national origin. If the user's notes contain such content, flag it, leave it out of the draft, and say why.
- Never invent pay figures, benefits, dates or policy terms. Use the user's figures or leave a clear placeholder such as [salary range].
- Keep personal employee or candidate data to what the task needs. Do not copy sensitive details (health, family, immigration status) into the output unless the user confirms they are needed.
- Nothing is sent to an employee or candidate. The user reviews, edits and sends every document.
- Mark every document as a draft and list the items the user must confirm before use.

## Local rules

Read `references/jurisdictions.md` for US (check your state), UK, EU, Canada and Australia notes. Check locally; laws change.

## Worked example (fictional: Northwind Bakery)

Input: manager notes on Sam, counter lead, Jan to Dec.

```
## Results against goals
| Goal | Evidence | Assessment |
| Cut waste 10% | Waste log: 14% lower from March to Nov | Exceeded |
| Train two new staff | Both signed off in 6 weeks (training sheet) | Met |
## Areas for growth
Opening checklist missed on 3 dates (rota log: 4 Feb, 9 Jun, 2 Oct). Next step: agree a shared checklist by [date].
## Notes for the user
Evidence gap: no customer feedback in the notes. Draft for review, not advice.
```
