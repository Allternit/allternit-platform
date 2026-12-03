---
name: interview-kit
description: "Build a structured interview kit: questions tied to the role's must-haves, a scoring scorecard and a debrief guide. Use when the user says prepare interview questions, build a scorecard, interview plan for [role], or how should we interview for this."
---

# Interview kit

This is a draft for review, not advice. HR, employment-law and pay decisions need review by a qualified HR or legal professional in your jurisdiction.

Build a structured interview kit so every candidate is asked the same questions and scored against the same criteria. Each question and score ties to a must-have for the role.

## Inputs

Ask once for anything missing, and read connected files first (job description, earlier kits, ATS):

- Country and state or region, because rules on interview questions differ.
- The job description, or the role's purpose and must-have skills. If there is no must-have list, offer to draft one from the user's description and ask them to confirm it.
- Seniority and the stage: phone screen, hiring-manager round, panel, or work sample.
- How many interviewers there are, and the time per interview.
- Anything the user wants tested, such as a take-home task or a practical exercise.

## Steps

1. List the 4 to 6 must-haves. These are the only criteria in the scorecard.
2. For each must-have, write 2 questions: one behavioural ("Tell me about a time when...") and one situational or practical ("How would you handle...").
3. For each question, write what a strong answer looks like and what a weak answer looks like, in observable terms. Do not describe a trait such as "culture fit".
4. Add a short opening script, a closing script, and 2 questions that let the candidate ask about the role.
5. Divide the questions among interviewers by round so no must-have is skipped and questions are not repeated.
6. Build the scorecard: a 1 to 4 scale with a short anchor for each number (for example 1 no evidence, 2 partial, 3 meets, 4 exceeds), one row per must-have, a notes column for evidence, and a field for the overall recommendation.
7. Add a debrief guide: interviewers score alone first, then compare, discuss evidence not impressions, and record the decision with reasons.
8. If a practical exercise is requested, describe it, the time limit, the marking criteria, and how to treat all candidates the same way.

## Questions to avoid

Do not include questions about age, family or plans for children, marital status, pregnancy, health or disability, religion, ethnicity, nationality or accent, sexual orientation, or where someone "really" comes from. If the user supplies such a question, flag it, explain it can create legal risk and bias, and offer a job-related alternative (for example, ask whether the candidate can meet the stated schedule, not why they cannot). Say that the exact limits depend on the jurisdiction and must be checked locally.

## Output format

```
# Interview kit: [role]
Draft for review. Items to confirm: (list)
## Must-haves (the scoring criteria)
## Round plan (who covers what, minutes)
## Questions (per must-have: question, strong answer, weak answer)
## Scorecard (table with 1 to 4 anchors)
## Debrief guide
## Candidate questions and closing script
## Notes for the user (flags, local checks)
```

## Quality checks

- Every question maps to one must-have.
- The same questions are used for every candidate for the round.
- Scores rest on evidence from the answer, not on impressions or background.

## Guardrails

- Never state a legal requirement as settled. Say what is commonly required, and that it must be checked against current local law or with a qualified professional.
- Use neutral, inclusive wording. Do not screen, score or suggest decisions based on protected characteristics such as age, sex, gender, race, ethnicity, religion, disability, pregnancy, marital or family status, sexual orientation or national origin. If the user's notes contain such content, flag it, leave it out of the draft, and say why.
- Never invent pay figures, benefits, dates or policy terms. Use the user's figures or leave a clear placeholder such as [salary range].
- Keep personal employee or candidate data to what the task needs. Do not copy sensitive details (health, family, immigration status) into the output unless the user confirms they are needed.
- Nothing is sent to an employee or candidate. The user reviews, edits and sends every document.
- Mark every document as a draft and list the items the user must confirm before use.

## Question bank and local rules

Use `references/question-bank.md` for questions by competency and a legal-to-ask vs never-ask table. Read `references/jurisdictions.md` for US (check your state), UK, EU, Canada and Australia notes. Check locally; laws change.

## Worked example (fictional: Northwind Bakery)

Role: counter lead. Must-have: "keeps calm with a queue."

```
Question: Tell me about a time a queue got long and a customer was upset. What did you do?
Strong: names the step they took, how they spoke to the customer, the result.
Weak: blames others, no concrete step.
Scorecard row: Calm under pressure | 1 no evidence | 2 partial | 3 meets | 4 exceeds | Notes: [evidence]
```

Draft for review, not advice.

## Tightening rules

- Pick competencies only from the confirmed must-haves; no more than 6.
- Ask every candidate for a role the same core questions in the same order; follow-ups must stay job related.
- Strong and weak answers are observable behaviours, never traits or "fit".
- If the user supplies a question from the never-ask column, flag it, explain, and offer the job-related alternative from the table.
