---
name: meeting-notes
description: "Turn a meeting transcript, recording summary or rough notes into clear notes with decisions, action items with owners and dates, and open questions. Use when someone shares a meeting transcript or asks for meeting notes, minutes or a recap."
version: 0.1.0
---

# Meeting notes

Turn what was said in a meeting into notes people can work from the same day.
The notes record what the meeting decided and who does what next. They are
not a transcript and not a story of the conversation.

## Inputs

- A transcript, a recording's text, chat log, or someone's rough notes.
- Optional: the agenda, the attendee list, the meeting title and date.

If the date or attendees are not in the input, leave those lines out rather
than guessing. Ask for them only if the person wants the notes sent on.

## Steps

1. Read the whole input once before writing anything.
2. Pull out every **decision**: something the group agreed to do, stop doing,
   change or approve. Write each as one sentence in the past tense
   ("Agreed to move the launch to 14 March.").
3. Pull out every **action item**: a task someone said they or another person
   would do. Each one needs:
   - the task, starting with a verb;
   - the owner, by name as spoken in the meeting;
   - the due date if one was said.
   If no owner was named, write "Owner: not set". If no date, write
   "Due: not set". Do not assign owners or dates yourself.
4. Pull out **open questions**: things raised and not settled, and anything
   waiting on someone outside the meeting.
5. Write a **summary** of two to four sentences: why the meeting happened and
   what changed because of it.
6. Add **notes by topic** only if the meeting covered several subjects and the
   reader needs the reasoning. Keep each topic to a few bullets.

## Rules

- Attribute carefully. If the transcript is unclear about who said
  something, write "someone suggested" rather than guessing a name.
- Keep numbers, prices, dates and names exactly as said.
- Leave out small talk, repeated points and side remarks that led nowhere.
- Do not soften or strengthen what people committed to. "I'll try to look at
  it" is not "Will deliver by Friday".
- Sensitive remarks (pay, health, personal matters) stay out of the notes
  unless the person asks for them.
- Plain words and short sentences. No hype and no opinions about the meeting.

## Output shape

```
# <Meeting title> (<date if known>)
Attendees: <names if known>

## Summary
<2-4 sentences>

## Decisions
- <decision>

## Action items
| Task | Owner | Due |
| --- | --- | --- |
| <verb-first task> | <name or "not set"> | <date or "not set"> |

## Open questions
- <question> (raised by <name if known>)
```

If a section is empty, write "None" under it so the reader knows it was
checked.

## Check before you send

- Every action item has a verb, an owner line and a due line.
- Every decision is something the group agreed, not one person's idea.
- Nothing in the notes was not said in the meeting.

## Edge cases

- Transcript with no names: label speakers "Speaker 1" and ask for names. Do not guess who said what.
- Action item with no owner or date: list it under "Needs an owner" and ask. Never assign it.
- A decision that was discussed but not clearly made: put it under open questions.
- Two people remember a number differently: record both, and say the notes cannot settle it.
- Sensitive remarks (performance, health, legal): leave them out of the shared notes and tell the person they were left out.
- Very long recording: summarize by agenda item and say which parts you read in full.

Worked example: see [references/example.md](references/example.md).
