---
name: daily-briefing
description: "Build a prioritized sales briefing for today: meetings, deals that need attention, follow-ups owed, and the three things to do first. Use when the user says morning briefing, daily brief, what is on my plate today, prep my day, or start my day."
---

# Daily briefing

Give the user a short, ordered view of the day so they know what to do first. It works from what they tell you. It is better when a calendar, email, and CRM are connected.

## Inputs

If calendar, email, or CRM are connected, read them first and ask nothing you can look up. Otherwise ask, in one message:

1. Which meetings or calls are on today, with times and who is attending.
2. Which deals are closest to closing or at risk this week.
3. Anything promised to someone that is due today or overdue.
4. Any target for this week or month the briefing should track.

If the user answers only part of it, work with that and say what you left out.

## Steps

1. **Meetings.** List today's meetings in time order. For each, add: company, attendee titles, meeting type, and one line on what to get from it. Flag meetings that need prep and offer the call-prep skill.
2. **Deals needing attention.** From the CRM or the user's list, pick deals that match any of these: close date within 14 days, no activity in 14 or more days, stuck in one stage for 30 or more days, only one contact, or a past close date. Give each one a one-line reason and one next action.
3. **Follow-ups owed.** Email threads waiting on the user, promised documents, and open action items from earlier calls. Put the oldest first.
4. **Signals.** News or changes at accounts in play, only if found and sourced.
5. **Top three.** Pick the three actions with the most effect today. Be specific: who, what, by when.

## Output format

```
# Briefing for [date]
## Top three
1. ...
2. ...
3. ...
## Meetings (time order)
## Deals needing attention
## Follow-ups owed
## Signals
## Not covered
```

## Rules

- Only report what you read or were told. If a source is not connected, say so under "Not covered" and do not fill it in.
- Do not reorder the user's priorities silently. If you rank something differently than they said, say why in one line.
- Do not send, reply to, or reschedule anything. Offer drafts instead.
- Keep it to one screen. A briefing the user cannot read in two minutes has failed.
- No guesses about close probability or revenue. Use stage and dates as given.

## Check before you answer

- Is every meeting time and attendee from a real source?
- Does each item in the top three have an owner and a time?
- Did you say which sources you could not read?
- Is it short enough to read in two minutes?
