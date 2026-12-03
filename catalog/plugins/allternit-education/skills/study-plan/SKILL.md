---
name: study-plan
description: "Build a study schedule toward an exam or goal from the learner's available time and current level. Use when the user says make a study plan, I have an exam on [date], help me prepare for [test], or how should I study [subject]."
---

# Study plan

Build a schedule a learner can follow and adjust. It works from what the learner says. If a calendar is connected, read free time from it and ask first.

## Inputs

Required:
- The goal: the exam, test or skill, and the date it happens.
- Topics or syllabus to cover. If none, ask the learner to paste the list or the exam board's own topic list.
- Time available: days per week and hours per day, and any days off.
- Current level: which topics feel strong, shaky or unseen. A rough 1 to 5 rating per topic is enough.

Helpful, ask once:
- Past results or mock scores.
- Study habits that work or do not work for the learner.
- Exam format (multiple choice, essay, practical, oral).

## Steps

1. **Count the time.** Work out the real number of study hours from today to the date. Subtract days off and a buffer of about 10 percent. Say the total.
2. **Rank the topics.** Weight by importance to the exam and by how weak the learner is. Give weak, high-weight topics the most time.
3. **Split the calendar.** Three phases: learn, practise, review. Put full past-paper style practice in the last third.
4. **Schedule sessions.** Keep sessions between 25 and 90 minutes with short breaks. Mix topics across the week instead of one topic for days.
5. **Build in recall.** Add spaced review: revisit each topic after one day, one week and again before the exam. Use self-quizzing and practice questions, not only rereading.
6. **Add checkpoints.** Weekly check: a short self-test and a decision to keep or change the plan.
7. **Plan the last days.** Light review, rest, and logistics (what to bring, where to go, sleep). Do not plan new topics in the final day.
8. **Review the plan.** Check hours add up, no day is overloaded, and every topic appears at least twice.

## Output format

```
# Study plan: [goal], [date]
Hours available, topics, starting level
## Priorities (table: topic / weight / current level / hours)
## Weekly schedule (table: day / time / topic / method)
## Checkpoints (what to test and when)
## If you fall behind (what to drop first)
## To check (exam format, syllabus, and dates the learner should confirm)
```

## Levels

- **Primary:** The plan is for the parent or teacher to run with the child. Sessions of 10 to 20 minutes, mostly games, reading aloud and short practice. No exam countdown.
- **Secondary:** Sessions of 25 to 45 minutes with breaks, around school hours. Mix recall practice and past-paper style questions. Plan around several subjects at once.
- **University:** Plan around lectures, readings and deadlines. Use longer deep-work blocks of 60 to 90 minutes. Put practice under exam conditions in the last weeks.
- **Adult and workplace training:** Fit short sessions into the working week, for example 30 minutes before work. Plan for tiredness and missed days, and tie study to a certification date or job goal.

## Example

A worked, filled example is in [references/example.md](references/example.md). Use it as a guide to length and detail, not as a template to copy.

## Rules

- Do not invent standards codes, curriculum numbers, citations, page numbers or quotations. If you name a standard, say where the user should check it. Mark any fact that should be checked with "(check)".
- Keep content age-appropriate for the stated level. If the level is unclear, ask before writing.
- Use no student personal data beyond what the task needs. Do not ask for full names, grades on record, health or family details. Ask the user to use initials or "Student A" when they paste work.
- For graded or assessed work, help the learner understand. Do not write work that will be handed in as the learner's own.
- Offer a draft the user will review. Teachers and trainers know their class; the user decides what is used.
- Do not promise a grade or a pass. Say what the plan makes likely, in plain words.
- Do not plan more than the learner says they have. Do not plan through sleep, meals or time off.
- If the learner is stressed or the timeline is not workable, say so plainly and suggest narrowing the scope or asking a teacher or tutor for help.
- Offer to turn the plan into calendar events, and ask before creating any.
- After the plan, offer /explain for weak topics and /quiz for practice.
