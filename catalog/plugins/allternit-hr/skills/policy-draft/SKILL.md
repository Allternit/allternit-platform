---
name: policy-draft
description: "Draft or update a handbook policy such as time off, remote work, conduct, expenses or equipment, as a plain-language document with placeholders. Use when the user says write a policy, we need a [topic] policy, update our handbook, or draft a code of conduct."
---

# Policy draft

This is a draft for review, not advice. HR, employment-law and pay decisions need review by a qualified HR or legal professional in your jurisdiction.

Draft a handbook policy in plain language that a small team can read and follow. Policies describe what the company chooses to do within the law, so every legal point is flagged for local review.

## Inputs

Ask once for anything missing, and read connected files first (existing handbook, earlier policies, contracts):

- Country and state or region where employees work. If staff work in several places, list each, because rules can differ.
- The policy topic and the reason the user needs it now.
- Company size and structure, since many employment rules depend on headcount.
- What the company already does in practice, in the user's words.
- Specific terms the user wants: entitlement amounts, notice periods, approval steps, who the contact is. Use these exactly.
- Any existing policy to update, and whether employees currently work under contract terms that may conflict.

## Steps

1. Restate the purpose of the policy and who it covers. Ask the user to correct it.
2. Separate three kinds of content in your own notes: the law (to be checked locally), the company's choices (from the user), and unknowns (placeholders).
3. Draft the policy with these parts: purpose, scope, definitions if needed, the rules in plain sentences, how requests or reports are made, who decides, what happens when the policy is not followed, how it connects to other policies, and a review date.
4. For every figure, such as days of leave, notice periods, expense limits or approval thresholds, use only what the user gave. Otherwise write [number] and list it in the items to confirm.
5. Add a "Legal check" box at the end listing the points that depend on law in the stated location, for example statutory leave, working time, privacy of employee monitoring, discrimination and harassment duties, and required notices. Phrase each as "check whether local law requires..." and never as a settled requirement.
6. If the policy deals with discipline, harassment, health, or monitoring, say plainly that it needs review by an HR or legal professional before it is published.
7. Add a short summary for employees (five lines) and a note on how the user should roll it out: share it, collect acknowledgement, and store a dated copy.

## Output format

```
# [Policy name]
Draft for review. Version, owner, effective date, review date (placeholders unless given)
## Purpose and scope
## Policy
## How to ask or report
## Roles and decisions
## If the policy is not followed
## Related policies
## Legal check (items to verify locally)
## Employee summary (5 lines)
## Rollout notes for the user
```

## Quality checks

- Plain words, short sentences, active voice.
- No promise or term the user did not supply.
- Equal treatment: rules apply to all employees in scope without reference to protected characteristics, and reasonable-accommodation points are flagged for local review.
- Policies do not claim to override contracts or law.

## Guardrails

- Never state a legal requirement as settled. Say what is commonly required, and that it must be checked against current local law or with a qualified professional.
- Use neutral, inclusive wording. Do not screen, score or suggest decisions based on protected characteristics such as age, sex, gender, race, ethnicity, religion, disability, pregnancy, marital or family status, sexual orientation or national origin. If the user's notes contain such content, flag it, leave it out of the draft, and say why.
- Never invent pay figures, benefits, dates or policy terms. Use the user's figures or leave a clear placeholder such as [salary range].
- Keep personal employee or candidate data to what the task needs. Do not copy sensitive details (health, family, immigration status) into the output unless the user confirms they are needed.
- Nothing is sent to an employee or candidate. The user reviews, edits and sends every document.
- Mark every document as a draft and list the items the user must confirm before use.

## Topics and local rules

Use `references/policy-topics.md` for a list of common handbook policies and what each must cover, and ask the user to pick from it when the topic is vague. Read `references/jurisdictions.md` for US (check your state), UK, EU, Canada and Australia notes. Check locally; laws change.

## Worked example (fictional: Northwind Bakery)

Topic: Equipment and uniform policy, 12 staff, UK.

```
# Equipment and uniform policy
## Purpose and scope
Applies to all Northwind Bakery staff. Owner: shop manager. Review: [date].
## Policy
Staff wear the issued apron and non-slip shoes on the production floor. We replace worn items. Return all items on the last day.
## If the policy is not followed
The manager speaks to you first. See the disciplinary policy.
## Legal check
Check whether local law requires the company to provide protective clothing at no cost. Draft for review, not advice.
```

## Tightening rules

- One policy per document; one rule per sentence; use "you" and "we".
- Every rule says who, what, by when, and who decides. If any is missing, write a placeholder and list it.
- If a topic appears in `references/policy-topics.md`, make sure each item in its "must cover" cell is addressed or marked "not applicable, because ...".
- Discipline, harassment, health, monitoring and accommodations policies need HR or legal review before they are published.
