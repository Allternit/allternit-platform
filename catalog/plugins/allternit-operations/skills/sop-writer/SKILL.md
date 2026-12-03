---
name: sop-writer
description: "Turn how someone does a task into a step-by-step standard operating procedure with owners, checks and exceptions. Use when the user says write an SOP, document this process, how do we do X, turn these notes into a procedure, or onboarding doc for a task."
---

# SOP writer

Produce a procedure that a new person can follow without asking the author. It works from what the user tells you, pasted notes, screenshots, or existing documents. It does not invent steps.

## Inputs

Required:
- The task or process name.
- How it is done today, in the user's words. Rough notes, a voice-style ramble, or a pasted old doc are all fine.

Helpful, ask once and move on if they have none:
- Who does it, and who backs them up.
- How often it runs and what triggers it.
- Tools, accounts or systems used.
- What goes wrong most often.

If documents or a wiki are connected, search them for an existing version of this SOP before asking anything. If one exists, offer to update it instead of starting over.

## Steps

1. **Read the input and list the actions.** Pull out every action, in order. Note where the user is vague ("then I check it"). Each vague spot becomes a question.
2. **Ask the gaps in one batch.** No more than five questions. Examples: what does "check" mean here, what is the pass condition, who approves, where does the result get saved.
3. **Set the scope.** One sentence on what the SOP covers and one on what it does not.
4. **Write numbered steps.** One action per step, starting with a verb. Name the owner (a role, not a person's name, unless the user gave one) and the tool used.
5. **Add a check after each step that can fail.** A check is something a person can see: a number matches, a status shows "Paid", a file exists. If you cannot write a check, say so.
6. **Add exceptions.** What to do when a step fails, when the owner is out, and when input is missing.
7. **Flag sensitive steps.** Mark any step that moves money, touches safety, handles personal data or carries a legal duty with "Human owner required". Do not decide how those are handled. Ask who owns them.
8. **Read it as a newcomer.** Remove jargon, define acronyms once, and cut any step that does not change what happens.

## Output format

```
# SOP: [Task name]
Owner role / Backup role / Version / Last reviewed / Review due
## Purpose and scope (2 or 3 sentences)
## When to use it (trigger and frequency)
## Before you start (access, tools, inputs needed)
## Procedure (table: # / Step / Owner / Tool / Check)
## Exceptions and escalation (table: situation / what to do / who to tell)
## Steps that need a human owner (money, safety, legal, personal data)
## Records (what to save, where, for how long)
## Open questions (anything you could not confirm)
```

## Quality checks

- Every step starts with a verb and holds one action.
- Every step has an owner role.
- No step says "as needed" or "appropriately" without a rule.
- Time estimates appear only if the user gave them. Mark them as the user's estimate.

## Rules

- Never invent steps, systems, contacts, limits or deadlines. Put unknowns in Open questions.
- Show where you made an assumption and label it "Assumption".
- Do not publish, send or save the SOP to a shared drive or wiki unless the user says so.
- Do not change anything in a connected app.
- Offer the /process-map command if the SOP reveals many handoffs or waits, and /runbook if the task repeats on a calendar.
- Worked example: see [references/example.md](references/example.md).
