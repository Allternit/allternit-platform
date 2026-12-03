---
name: meeting-briefing
description: "Prepare a briefing for a legal meeting and track its action items afterward: participants, background, open issues, legal considerations, talking points and decisions needed. Use when the user says prep me for this meeting, brief me on the deal review, board meeting prep, or log the action items."
---

# Meeting briefing

Build a short, usable brief for a legal meeting from what the user tells you and what connected apps hold. After the meeting, turn the notes into tracked action items.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

## Inputs

Required:
- Meeting name or counterparty, date, and meeting type: deal review, board or committee, vendor call, client call, regulator, dispute, internal sync.
- The jurisdiction, if the topic depends on it.

Helpful, ask once:
- Participants and their roles.
- What the user wants out of the meeting, and any red lines.
- Documents or threads to include.

If a calendar is connected, find the meeting and read the attendees and description first. Then search email, chat and documents for the counterparty, the matter, and earlier meetings. Ask only for what you cannot find.

## Steps

1. **Identify the meeting** and its type, and decide what preparation that type needs. A deal review needs contract status and open issues. A board meeting needs legal updates and pending matters. A regulator meeting needs the matter background and prior communications.
2. **Gather context** from the sources above. Read only what is relevant to this meeting.
3. **Build the participant list** with each person's role and likely interests. Use public or provided information only.
4. **List open issues** with status, owner and priority.
5. **Note the legal considerations**: obligations, deadlines, privilege concerns, anything that should not be said in the room. Mark each that you could not verify.
6. **Write talking points and questions**, and list decisions needed and the user's red lines.
7. **Flag preparation gaps**: documents you could not find and facts you could not confirm.

### After the meeting
1. From the user's notes or transcript, extract action items: one task, one owner, a deadline, a priority.
2. List decisions made and items left open.
3. Draft a follow-up message for the user to send. Do not send it.

## Output format

```
# Meeting brief: [name]
Date, type, participants (table: name / org / role / interests / notes)
## Purpose and expected topics
## Background
## Key documents
## Open issues (table: issue / status / owner / priority)
## Legal considerations
## Talking points / Questions to raise
## Decisions needed / Red lines
## Prior follow-ups
## Preparation gaps
```

Action items:

```
| # | Action | Owner | Deadline | Priority | Status |
```

## Rules

- Never cite a case, statute or regulation unless the user supplied it or you checked it against a real source in this conversation. Mark anything you could not verify as "unverified: confirm before relying".
- Name the jurisdiction (and governing law, if a contract) the analysis assumes. If you do not know it, ask. Do not guess.
- Keep privileged and confidential material inside this conversation. Do not paste it into web searches or outside tools.
- Nothing is signed, sent, filed or published. The user does that, after an attorney has reviewed it.
- Output is a draft for review, not advice. Do not present it as final, and do not give a guarantee about how a clause, regulator or court will act.
- Keep the brief to what the user can read in five minutes. Cut background before cutting open issues.
- Do not guess a participant's position. Write "unknown" instead.
- Do not contact participants or circulate the brief.
