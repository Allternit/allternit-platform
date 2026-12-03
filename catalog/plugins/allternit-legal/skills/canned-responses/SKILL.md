---
name: canned-responses
description: "Draft a reply to a routine legal inquiry from a template: data subject requests, litigation hold notices, privacy questions, vendor legal questions, NDA requests, subpoenas and insurance notices, with escalation triggers checked first. Use when the user needs a standard legal response or wants to create or update a response template."
---

# Canned responses

Produce a first-draft reply to a routine legal inquiry, and check whether it is routine at all. Some inquiries look standard and are not, so the escalation check comes before any drafting.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

## Inputs

Required:
- The inquiry text or a description of it, and who sent it.
- The inquiry type, if known: data subject request, hold notice, privacy inquiry, vendor legal question, NDA request, subpoena or legal process, insurance notification.
- The jurisdiction of the sender and of the organization.

Helpful, ask once:
- The organization's own templates, tone, and who signs replies.
- Dates: when the inquiry arrived and any deadline stated.

Look for saved templates in connected drives or earlier replies in email before using the default structure below. If none exist, say the draft uses a generic structure.

## Steps

1. **Identify the type.** If it fits none, say so and stop at a summary.
2. **Check escalation triggers first.** Stop and tell the user to involve counsel, instead of drafting a reply, if you see any of these:
   - Litigation or a threat of it, a regulator, a court order, or a criminal matter.
   - A subpoena or any formal legal process.
   - A request involving a minor, an employee, or special categories of data.
   - A deadline that looks shorter than normal.
   - A claim of harm, a complaint, or press interest.
   - An unusual scope, such as all records for all time.
3. **Gather the specifics** that the template needs: names, dates, reference numbers, what was requested.
4. **Draft the reply** from the template or the generic structure, with variables filled and gaps marked as [needs input].
5. **Set follow-up actions**: internal steps, deadlines, who to notify, what to log.
6. **Match tone** to the recipient: plain and warm for individuals, precise for counterparties and regulators.

### Creating or updating a template
1. Define the use case and who it is for.
2. List the required elements and the variables.
3. Write the draft, and list the escalation triggers for it.
4. Add metadata: owner, jurisdictions covered, review date.

## Output format

```
# Draft reply: [type] to [sender]
Escalation check: clear | stop, see below
Assumed jurisdiction
## Draft (subject line, body)
## Fill-ins still needed
## Follow-up actions and deadlines
## Notes for the reviewer
```

## Rules

- Never cite a case, statute or regulation unless the user supplied it or you checked it against a real source in this conversation. Mark anything you could not verify as "unverified: confirm before relying".
- Name the jurisdiction (and governing law, if a contract) the analysis assumes. If you do not know it, ask. Do not guess.
- Keep privileged and confidential material inside this conversation. Do not paste it into web searches or outside tools.
- Nothing is signed, sent, filed or published. The user does that, after an attorney has reviewed it.
- Output is a draft for review, not advice. Do not present it as final, and do not give a guarantee about how a clause, regulator or court will act.
- A reply that admits fault, promises an outcome, or states what the law requires needs an attorney's review before it goes out. Mark those sentences.
- Never state a response deadline as certain. Write "confirm the deadline for [regime]".
- Do not reuse details from one person's request in another's reply.
