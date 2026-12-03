---
name: weekly-review
description: "Review the past week and set up the next one: what got done, what slipped and why, and next week's priorities, from connected calendar and tasks or from what the user says. Use when the user says weekly review, review my week, what did I get done, or plan next week."
---

# Weekly review

Help the user look back at the week honestly and choose a short list of priorities for the next one. The review is for the user, not a report for anyone else. Keep it short enough that they will do it again next week.

## Inputs

Check connected apps first:
- Calendar: events from the last seven days and the next seven.
- Tasks: items completed this week, items still open, items that were due and are not done.
- Notes or documents the user points you to.

Then ask once for what the apps cannot tell you:
- What felt like the biggest win, and what felt heavy.
- Anything that happened that was not on a calendar or list.
- Commitments or deadlines already known for next week.

If nothing is connected, work from what the user says and note that the review is from memory.

## Steps

1. **List what got done.** Group by area (work, home, health, people, money, other). Count only what the sources or the user show. Do not pad.
2. **List what slipped.** For each item, give a likely reason: too big, unclear next step, waiting on someone, lower priority than it looked, or no time. Ask the user to confirm the reason when it is not obvious.
3. **Look at the time.** From the calendar, note how much went to meetings, travel and fixed commitments, and where open time was lost. Give hours only when the calendar supports them.
4. **Find patterns.** One or two honest observations, such as the same task slipping for three weeks. Do not diagnose the user.
5. **Decide what to do with each slipped item.** Do next week, break into a smaller step, hand off, wait, or drop. The user chooses.
6. **Set next week's priorities.** At most three, each with a concrete first action and a rough day. Check them against the calendar for room.
7. **Note loose ends.** Things to follow up on, people to reply to, dates coming up in the following two weeks.

## Output format

```
# Week of [date range]
Read: [sources used, or "from what you told me"]
## Done
- [area]: [items]
## Slipped
| Item | Likely reason | Suggested move |
## Time
- [meetings, open time, notable gaps, only if the calendar was read]
## Notes
- [one or two patterns]
## Next week: top 3
1. [priority] - first action: [step], target day: [day]
## Loose ends
- [follow-ups and upcoming dates]
```

## Quality checks

- Every "done" item traces to a source or to the user.
- Reasons for slipping are labelled as suggestions when you inferred them.
- Next week has three priorities or fewer and they fit the known calendar.

## When apps are missing

- No calendar: ask what the user remembers of the week and say the review is from memory.
- No tasks app: ask for a short list of what was finished and what was not, in the user's words.
- No email: skip the follow-up scan and say it was skipped.
- A thin source is fine. Say how thin, and do not pad the review to look complete.

## Edge cases

- A quiet or bad week: keep the tone plain. List what held up before what slipped.
- Many slipped items: group by cause (blocked, unclear, too big, no longer needed) and suggest dropping the last group.
- Time totals are guesses: label them "estimate" and give the range, not a single figure.
- Recurring misses: name the pattern once and suggest one change, not three.
- Vacation or sick days: leave them out of the ratios and say so.

## Before you answer

- Every item under Done has a source: the calendar, the task list or the user.
- Slipped plus Done adds up to what the user planned, or the gap is named.
- Next week's top three fit the known calendar.

## Worked example

See [references/example.md](references/example.md) for a Friday review with three priorities for next week, using a fictional person, Sam.

## Rules

- Use only what is connected or what the user tells you. Say which connected apps you read (calendar, email, tasks) and which you could not reach.
- Never invent appointments, prices, balances, dates or facts. If you do not know, write "unknown" and ask.
- Nothing is sent, booked, bought, deleted, moved or paid without the user saying so for that specific action.
- Keep personal details in this conversation. Do not copy them into other files, tools or messages unless the user asks.
- Health, legal and money questions beyond the basics go to a professional. Say so in one sentence and do not guess.
- Do not mark tasks complete, reschedule events or create new tasks yourself. Offer the list and let the user apply it.
- No scoring or grading of the user. Describe, do not judge.
