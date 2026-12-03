---
name: call-prep
description: "Prepare for a sales call: account context, attendee background, a suggested agenda, discovery questions and likely objections. Use when the user says prep me for my call with [company], I am meeting [company], call prep, or get me ready for [meeting]."
---

# Call prep

Produce a one-page brief the user can read in five minutes before a call. It works from what the user tells you plus web research, and uses connected calendar, email, CRM, chat, or transcripts when they exist.

## Inputs

Required:
- Company or contact name.
- Meeting type: discovery, demo, proposal or negotiation, check-in, renewal.

Helpful, ask once and move on if they have none:
- Attendees with titles.
- What the user wants out of the call.
- Pasted notes, emails, or earlier call summaries.

If a calendar is connected, find the meeting and read the attendees and description before asking anything.

## Steps

1. **Gather context.** From connected apps: account record, open deals, last activities, recent email threads with the company's domain, internal chat mentions, earlier call transcripts. From the web: company news in the last 30 days, funding, leadership changes, trends in their industry.
2. **Research attendees.** Role, background, and one professional point to reference. Public sources only.
3. **Find the gaps.** What do we not know about their situation, priorities, process, timeline, budget owner, and other stakeholders? Each gap becomes a discovery question.
4. **Anticipate objections.** Based on stage, history, and what they have said. Pair each with an honest response, not a script that dodges the concern.
5. **Draft the agenda.** Tailor it to the meeting type (below).

## Meeting types

- **Discovery:** more questions than talking. Output a next-step proposal.
- **Demo:** use their use case and their words. Output requirements and a decision timeline.
- **Proposal or negotiation:** address concerns directly, confirm what is agreed, and name what is still open.
- **Check-in or renewal:** review what was delivered, surface new needs, and note risks to renewal.

## Output format

```
# Call prep: [Company]
Meeting, date, attendees, user's goal
## Account snapshot (table: industry, size, status, last touch)
## Who you are meeting (per person: role, background, role in deal, talking point)
## History (what happened so far, open commitments, concerns raised)
## Recent news (2 or 3 items, why each matters)
## Suggested agenda (5 numbered items, ending with a clear next step)
## Discovery questions (5)
## Likely objections (table: objection / suggested response)
## Gaps (what you could not confirm)
```

## Rules

- Mark anything you could not confirm. Do not invent history, quotes, or numbers.
- Do not contact attendees or send the agenda. The user does that.
- Keep it to one page. Cut filler first.
- After the call, offer the /call-summary command.
