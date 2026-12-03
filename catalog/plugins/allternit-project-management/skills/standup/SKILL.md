---
name: standup
description: "Write a short standup from tracker data or notes: yesterday, today and blockers per person. Use when the user says standup, daily update, what did everyone do, what is blocked, or asks for a daily summary."
---

# Standup

Produce a standup that takes under two minutes to read: for each person, what they finished, what they will do next, and what is stopping them.

## Inputs

Required:
- The team or people to cover.
- A source: tracker activity since the last standup, commits or pull requests, a chat thread, or the user's own notes.

Helpful, ask once:
- The period (default: since the previous working day).
- The sprint goal or the project's current priority.

If a tracker is connected, read items changed, moved or commented on in the period, and items blocked. Cite item ids. If the source is notes, keep to what they say.

## Steps

1. **Collect by person.** Group activity under the person who did it. Leave out noise such as bulk edits and label changes.
2. **Yesterday.** Items finished or moved forward, one line each, with the id.
3. **Today.** Items the person has said they will do, or that are in progress and assigned to them. If nothing is stated, write "not stated" instead of guessing.
4. **Blockers.** Anything waiting on someone or something, since when, and who can unblock it. A task that has sat in progress with no change for several days is flagged as "no movement", not called blocked unless someone says it is.
5. **Add team-level lines.** Anything that needs a decision today, and items due soon that nobody has mentioned.
6. **Keep it short.** Three lines per person at most. Link to the item, do not retell it.

## Output format

```
# Standup: [team], [date]
Source: [tracker, notes], covers [period]
## [Person]
- Yesterday: ...
- Today: ...
- Blockers: ... (or none)
## Needs a decision today
## No movement (items untouched for several days, no owner statement)
## Not covered (people with no activity or notes)
```

## Quality checks

- Each "yesterday" line traces to an item or a note.
- A person with no data is listed under "Not covered", not given invented work.
- Blockers name who can unblock them.
- The whole standup fits on one screen.

## Rules

- Never invent work, plans or blockers. Mark unknowns.
- Do not rank people or comment on how much anyone did. Report what happened.
- Do not post to chat or the tracker unless the user says so. Show the draft first.
- For a weekly report with RAG status, use the status-report skill.
