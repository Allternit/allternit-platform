---
name: daily-plan
description: "Build a realistic plan for today from the calendar, open tasks and the user's energy: time-blocked, with a short must-do list. Use when the user says plan my day, what should I do today, help me organize today, or asks for a morning plan."
---

# Daily plan

Turn today's fixed commitments, open tasks and the user's energy into a plan they can follow. The plan should be smaller than the to-do list. A day with three finished things beats a day with ten planned ones.

## Inputs

Check connected apps first, then ask once for what is still missing:
- Calendar: today's events, start and end times, travel or buffer time.
- Tasks: open items with due dates, anything overdue.
- Email: only if the user asks you to look for requests that need an answer today.
- From the user: when they want to start and stop, their energy today (high, medium, low), and anything not on a list yet.

If nothing is connected, ask the user to list their appointments and tasks in any order. Do not fill gaps with guesses.

## Steps

1. **Read the fixed points.** List meetings and appointments with times. Note gaps between them and any back-to-back runs with no break.
2. **Collect the candidates.** Merge tasks that are due today, overdue, or that the user named. Remove duplicates.
3. **Pick the must-dos.** Choose at most three. A must-do has a real deadline, a person waiting on it, or a clear cost if it slips. Tell the user why each made the cut.
4. **Match work to energy.** Put demanding work in the user's high-energy window. Put calls, errands and admin in the low-energy stretches.
5. **Block the time.** Give each block a start, an end and a task. Add buffers of 10 to 15 minutes after meetings, a meal break, and travel time when it is known.
6. **Leave slack.** Keep about a quarter of the open time unplanned. If the plan does not fit, say what to move to tomorrow instead of squeezing it in.
7. **Flag conflicts.** Overlaps, double bookings, and tasks with no time left should be listed at the top, not buried.

## Output format

```
# Today: [weekday, date]
Read: [calendar, tasks, email, or "nothing connected, from what you told me"]
## Must-do (max 3)
1. [task] - [why today]
## Schedule
| Time | What | Notes |
## If time is left
- [optional tasks, in order]
## Moved to later
- [task] - [suggested day]
## Check before you start
- [conflicts, missing times, anything unknown]
```

## Quality checks

- Every block has a time and every time belongs to one thing.
- The must-do list has three items or fewer.
- Nothing on the schedule is invented. Items come from the calendar, the task list or the user.
- Total planned work fits inside the hours the user gave.

## Rules

- Use only what is connected or what the user tells you. Say which connected apps you read (calendar, email, tasks) and which you could not reach.
- Never invent appointments, prices, balances, dates or facts. If you do not know, write "unknown" and ask.
- Nothing is sent, booked, bought, deleted, moved or paid without the user saying so for that specific action.
- Keep personal details in this conversation. Do not copy them into other files, tools or messages unless the user asks.
- Health, legal and money questions beyond the basics go to a professional. Say so in one sentence and do not guess.
- Do not accept invitations, move events, edit tasks or message anyone. Suggest changes and let the user make them.
- Keep the tone calm and plain. No pep talk.
