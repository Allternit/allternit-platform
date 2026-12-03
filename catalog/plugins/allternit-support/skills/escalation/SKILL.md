---
name: escalation
description: "Decide whether a support issue should leave support and package an escalation brief for engineering, product, security or leadership with impact, repro steps and a specific ask. Use when the user says escalate this, write an escalation, asks whether something warrants escalation, or needs a handoff to another team."
---

# Escalation

Write an escalation the receiving team can act on without asking a follow-up question. First decide if it should be escalated at all, then package it.

## Inputs

Required:
- The issue, and the customer or account if there is one.

Gather from connected apps before asking (help desk, chat, mail, issue tracker, docs). Then ask once for what is missing:
- What has been tried and the result of each attempt.
- Exact error text, timestamps, environment, plan.
- How many customers are affected, and any contract or response-time commitments. Use the user's real numbers; do not estimate revenue.
- The deadline and the specific ask.

## Steps

1. **Decide: handle in support or escalate.**
   - Handle in support when there is a documented fix or workaround, a setup problem, or a known limitation.
   - Escalate when a bug needs a code fix, the cause cannot be diagnosed with support access, several customers are affected, data may be lost, a response commitment is about to be missed, or the same issue has come back.
   Tell the user which and why, in two lines.
2. **Pick the target.** Engineering for confirmed bugs and outages. Product for gaps and trade-offs. Security for any possible exposure, immediately and without going through tiers. Leadership for large-account risk, policy exceptions, or public or legal exposure. A human owner for refund and billing disputes.
3. **Assess impact.** Breadth (how many), depth (blocked or annoyed), duration, and what is at stake, using only facts you have. Write "unknown" instead of guessing.
4. **Write repro steps** for bugs: numbered steps, expected result, actual result, environment. If it has not been reproduced, say so.
5. **Write the ask.** One specific request (investigate, fix, decide, approve) and a date.
6. **Plan follow-up.** Name who updates the customer and when, and what the next check is.

## Output format

```
ESCALATION: [one line]
Severity: [Critical / High / Medium]   To: [team]
IMPACT: customers affected, what is broken, SLA status, what is at stake (or unknown)
WHAT HAPPENED: 3 to 5 sentences with start time and scope
REPRODUCTION: steps, expected, actual, environment (or "not reproduced")
WHAT WAS TRIED: action then result, in order
CUSTOMER COMMUNICATION: last update, what they expect, risk of further escalation
WHAT IS NEEDED: the ask and the deadline
LINKS: tickets, threads, logs
```

## Rules

- The brief is a draft for the user to post. Do not message other teams or the customer yourself.
- Do not promise the customer a fix or date in the brief or in any suggested customer wording unless the user supplied it.
- Legal, safety, security and billing-dispute items always go to a named human; say so at the top.
- Keep customer personal data to what the receiving team needs. Use ticket IDs instead of pasting whole threads.
- Do not exaggerate severity to get attention. State facts and mark what is unknown.
