---
name: incident-postmortem
description: "Write a blameless postmortem for an outage, bug in production or near miss: timeline, impact, root cause, what worked, what failed, and owned follow-up actions. Use when someone asks for a postmortem, incident report, RCA or write-up after something broke."
version: 0.1.0
---

# Incident postmortem

Write down what happened, why it was possible, and what will change, so the
same failure is less likely. Blameless means the document looks for gaps in
systems, checks and information. It does not name a person as the cause.

## Inputs

- The incident: what broke, when it started and ended, who noticed.
- Evidence: logs, alerts, dashboards, chat history, deploy and config
  changes, the fix commits.
- People who took part, and what they saw and decided at each point.

If times are missing, ask. Where evidence is missing, write "unknown" and
list how to find out. Never fill a gap with a guess and present it as fact.

## Steps

1. **Summary.** Two or three sentences: what failed, how long, who was
   affected.
2. **Impact.** Count it: users, requests, orders, money, data lost, time to
   detect, time to resolve. Use real numbers and mark estimates as estimates.
3. **Timeline.** Build it from timestamps in the evidence, in one time zone,
   in order: the triggering change, first symptom, first alert, detection,
   each action taken, the mitigation, full recovery. Mark times you inferred.
4. **Root cause.** Ask "why" repeatedly until you reach something the team
   can change. Usually there is a trigger (a deploy, a load spike, an
   expired certificate) and conditions that let it do damage (no test, no
   alert, no limit, unclear ownership). Write both.
5. **Detection and response.** How was it found: an alert, or a customer?
   What slowed the diagnosis? What made the fix safe or risky?
6. **What went well.** Real things that helped, such as a quick rollback or
   a good runbook.
7. **Follow-up actions.** Each one is specific, has one owner and a date, and
   addresses a cause or a detection gap. Sort them: prevent, detect, reduce
   the damage next time.
8. **Open questions** that could not be answered from the evidence.

## Rules

- No names in the cause. Say "the deploy script did not check for X", not
  "Sam forgot X". Refer to roles when needed.
- Do not use "human error" as a root cause. It is where the questions start.
- Do not stop at the first cause. A bad deploy is a trigger, not the answer.
- Do not promise "this will never happen again". Say what is changed and what
  risk remains.
- Do not write an action like "be more careful". An action changes a system:
  a test, an alert, a limit, a runbook, an approval step.
- Keep it factual and short. Leave out speculation and drama.
- Do not include customer data or secrets in the document.

## Output shape

```
# Postmortem: <short title>
Date: <date>   Duration: <time>   Severity: <level>   Status: <Draft | Reviewed>

## Summary
## Impact
## Timeline
| Time (UTC) | Event |
| --- | --- |
## Root cause
## Detection and response
## What went well
## Follow-up actions
| Action | Type | Owner | Due |
| --- | --- | --- | --- |
## Open questions
```

## Check before sending

- Every timeline entry traces to evidence or is marked as inferred.
- Each action has an owner and a date, and fixes a named cause.
- The text could be read aloud to the whole team without blaming anyone.

## Reference

- `references/example.md`: a short postmortem, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
