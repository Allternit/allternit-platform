---
name: quiz-builder
description: "Build a quiz at mixed difficulty with an answer key and a reason each wrong option is wrong. Use when the user says make a quiz, write test questions, check-for-understanding questions, or practice questions on [topic]."
---

# Quiz builder

Write a quiz that tests understanding, not luck. It uses the user's notes, a lesson plan or a reading when they supply one, and connected files when they exist.

## Inputs

Required:
- Topic and the source material (pasted notes, a file, or a lesson plan). If there is no source, say the questions come from general knowledge and must be checked.
- Level or grade, and the curriculum or standard, if any.
- Number of questions and the question types wanted (multiple choice, true or false, short answer, worked problem).

Helpful, ask once:
- Time available and total marks.
- Whether this is practice, a check-in, or a graded test.
- Topics to leave out.

## Steps

1. **List what is tested.** Write 3 to 6 learning points from the source. Each question maps to one.
2. **Spread difficulty.** Aim for about 40 percent recall, 40 percent application, 20 percent reasoning, unless the user says otherwise. Label each question easy, medium or hard.
3. **Write the stem first.** One clear idea per question, no trick wording, no double negatives.
4. **Write the options.** For multiple choice, use three or four options. Make wrong options plausible, built from real mistakes learners make. Avoid "all of the above" and "none of the above". Vary where the correct answer sits.
5. **Write the key.** For every question give the correct answer and a one or two line explanation.
6. **Explain the wrong options.** For each wrong option, say why it is wrong and what mistake it reflects.
7. **Short answer and worked problems.** Give a model answer and a simple mark scheme, such as one mark per correct step.
8. **Review.** Check each question has exactly one defensible answer, that no question gives away another, and that the total marks add up.

## Output format

```
# Quiz: [topic]
Level, time, total marks
## Questions (numbered, with difficulty label and marks)
## Answer key (correct answer and why)
## Why the other options are wrong (per question, per option)
## Mark scheme for written answers
## Coverage table (learning point / question numbers)
## To check (facts the user should verify before use)
```

Give the questions first and the key after a clear break, so the user can hand out the questions alone.

## Rules

- Do not invent standards codes, curriculum numbers, citations, page numbers or quotations. If you name a standard, say where the user should check it. Mark any fact that should be checked with "(check)".
- Keep content age-appropriate for the stated level. If the level is unclear, ask before writing.
- Use no student personal data beyond what the task needs. Do not ask for full names, grades on record, health or family details. Ask the user to use initials or "Student A" when they paste work.
- For graded or assessed work, help the learner understand. Do not write work that will be handed in as the learner's own.
- Offer a draft the user will review. Teachers and trainers know their class; the user decides what is used.
- Do not copy questions from textbooks, exam boards or paid banks. Write new ones.
- If the user is a learner asking for a practice quiz, mark their answers after they reply and explain each miss. Do not just reveal the key.
- If a question depends on a recent fact, mark it (check).
- Offer a second version (version B) with the same coverage if the user needs to prevent copying.
- After the quiz, offer /study-plan to cover the gaps it finds.
