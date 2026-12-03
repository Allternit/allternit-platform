---
name: lesson-plan
description: "Write a lesson plan with objectives, timing, activities, checks for understanding and differentiation. Use when the user says plan a lesson, lesson plan for [topic], or I teach [subject] to [group] and need a session."
---

# Lesson plan

Produce a lesson plan a teacher or trainer can pick up and run. It works from what the user tells you, and uses connected files or drive documents (a syllabus, a unit plan, last week's slides) when they exist.

## Inputs

Required:
- Topic or skill being taught.
- Learner level or grade, and the curriculum or standard in use, if any.
- Lesson length in minutes.

Helpful, ask once and move on if the user has none:
- What learners already know, and common mistakes you should expect.
- Class size, room or online setting, and available materials.
- Learners who need support or extension, described by need, not by name.
- A syllabus or unit plan to match.

If a syllabus or earlier plan is in a connected app, read it first and ask only about what is missing.

## Steps

1. **Fix the outcome.** Write 1 to 3 objectives that start with a measurable verb (explain, solve, compare, build). Each objective must be something you can check by the end of the lesson.
2. **Work backwards.** Decide what a learner must do at the end to show the objective is met. That becomes the final check.
3. **Build the sequence.** Open, teach, practise, check, close. Give each block a time in minutes. The times must add up to the lesson length, with a small buffer.
4. **Choose activities.** Mix teacher input with learner action. Do not fill more than a third of the time with the teacher talking unless the user asks for a lecture.
5. **Add checks for understanding.** Place at least three: one early, one in the middle, one at the end. Write the actual question or task, and what a correct answer looks like.
6. **Differentiate.** Give a support option, a stretch option and one adjustment for learners who finish early or arrive late. Keep these about the task, not about labelling learners.
7. **List materials and prep.** What to print, set up or test before the lesson.
8. **Review.** Check that timing adds up and that every objective has a matching check.

## Output format

```
# Lesson plan: [topic]
Level, length, standard or curriculum (as given by the user)
## Objectives
## Materials and prep
## Sequence (table: minutes / block / what the teacher does / what learners do)
## Checks for understanding (question, expected answer)
## Differentiation (support, stretch, early finishers)
## Homework or follow-up (optional)
## To check (facts, standards, or links the user should verify)
```

## Levels

- **Primary:** Blocks of 10 to 15 minutes, with a movement or hands-on break between them. Short sentences, concrete objects, one idea per block. Check understanding by showing, pointing or a quick oral answer, not by writing.
- **Secondary:** Blocks of 15 to 20 minutes. Link to what was learned last lesson. Use written checks and pair talk. Name the exam skill the lesson builds, if there is one.
- **University:** Longer blocks of 20 to 30 minutes. Assume reading was done before class and use the session to apply it: problems, case discussion, short critique. Checks can be a one-minute paper or a poll.
- **Adult and workplace training:** Start with why the skill matters on the job. Use the learners' own examples and tasks. Keep theory short and practise long. Check with a real task, and say what learners will do differently on Monday.

## Learners with accommodations and English-language learners

Describe needs, never names or diagnoses. Ask the user what support is already agreed (for example extra time, larger print, a reader, a scribe, a quiet room, or a home-language glossary). If the user has an agreed plan, follow it; do not decide what a learner needs.

- Give one adjustment for reading load (pre-teach key words, short instructions, a glossary), one for output (spoken or drawn answer, sentence starters, word bank) and one for time (extra minutes, chunked tasks).
- For English-language learners, put the key words and a model sentence on the board, allow pair talk in the home language before the English answer, and separate the language goal from the content goal in the objectives.
- Say which checks for understanding need no writing, so every learner can show what they know.
- Do not lower the objective. Change how the learner gets there and shows it.
- Do not guess a learner's needs from their name, accent or country. Ask the teacher.

## Example

A worked, filled example is in [references/example.md](references/example.md). Use it as a guide to length and detail, not as a template to copy.

## Rules

- Do not invent standards codes, curriculum numbers, citations, page numbers or quotations. If you name a standard, say where the user should check it. Mark any fact that should be checked with "(check)".
- Keep content age-appropriate for the stated level. If the level is unclear, ask before writing.
- Use no student personal data beyond what the task needs. Do not ask for full names, grades on record, health or family details. Ask the user to use initials or "Student A" when they paste work.
- For graded or assessed work, help the learner understand. Do not write work that will be handed in as the learner's own.
- Offer a draft the user will review. Teachers and trainers know their class; the user decides what is used.
- Do not pack in more content than the time allows. Cut content before cutting the checks.
- If the user gave no standard, do not guess one. Say the plan is not mapped to a standard.
- Write directions to learners in plain language at their reading level.
- Offer a short exit ticket the user can hand out, if there is room.
- After the plan, offer /quiz for a matching quiz or /rubric for the assessment.
