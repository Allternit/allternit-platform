---
name: rubric
description: "Write a grading rubric as criteria by levels with plain descriptors. Use when the user says make a rubric, grading criteria, how should I mark this assignment, or scoring guide for [task]."
---

# Rubric

Write a rubric that a teacher can mark with and a learner can read and understand. It works from the assignment brief the user gives you, or a connected file holding it.

## Inputs

Required:
- The task: what learners produce (essay, lab report, presentation, project, performance).
- Level or grade, and the curriculum or standard, if any.
- What the task is meant to assess (the objectives).

Helpful, ask once:
- Number of levels wanted (default four) and whether the school uses a fixed scale or labels.
- Total marks or weighting.
- Whether the rubric is for the teacher only or will be shared with learners.
- A sample of past work, anonymised, if the user wants calibration.

## Steps

1. **Pick the criteria.** Choose 3 to 6 criteria taken from the objectives, such as ideas, evidence, structure, accuracy, clarity. Each criterion measures one thing only. Do not mix content and neatness in one row.
2. **Set the levels.** Use the number of levels the user asked for. Name them in plain words (for example Beginning, Developing, Secure, Strong), or use the user's labels.
3. **Write the descriptors.** For each cell, say what the work shows, in observable terms. Describe the quality, not just the count: "explains the cause with one supporting example" is better than "good explanation".
4. **Keep the steps even.** The difference between levels should be the same kind of difference in every row. Do not make the top level just "more" of the one below.
5. **Weight and score.** Give marks or weights per criterion, and show how marks add up to a total. Check the arithmetic.
6. **Add a learner version.** If it will be shared, write each criterion as an "I can" line.
7. **Review.** Read each row as a marker: could two teachers pick the same level from the descriptor? Rewrite vague words such as good, nice, adequate, some.

## Output format

```
# Rubric: [task]
Level, objectives assessed, total marks
## Rubric (table: criteria down the side, levels across the top, a descriptor in every cell)
## Scoring (weights and how to total)
## Learner version (I can statements, optional)
## Marker notes (common problems, what to do at the borders between levels)
## To check (anything tied to a school or national standard)
```

## Levels

- **Primary:** Three levels at most, with child-friendly labels and "I can" wording. Use pictures or symbols beside each level if the class is young. Judge effort and the main skill, not polish.
- **Secondary:** Four levels. Tie criteria to the course or exam objectives the user names. Share the rubric with the task so students can self-check.
- **University:** Four or five levels with weights. Separate content, argument, evidence and writing. Descriptors can use discipline terms. Say how the rubric maps to the grade bands the institution uses.
- **Adult and workplace training:** Prefer "not yet competent / competent / exceeds" with observable on-the-job evidence. Say what a manager or assessor would see or read. Keep it to what the job needs.

## Feedback on student work

Use this when the user pastes a piece of student work and asks you to mark it against a rubric. Ask the user to use initials or "Student A", not full names.

1. **Confirm the rubric.** Use the rubric the user gives, or build one first. Do not mark against criteria you made up on the spot without saying so.
2. **Score each criterion.** Pick one level per criterion from the descriptors only. If the work sits between two levels, say so and give the lower level with the reason.
3. **Quote the evidence.** For each score, quote or point to the exact part of the work that shows it. No score without evidence.
4. **Name one strength.** One specific thing the work does well, in plain words.
5. **Give one next step.** One action the student can take that moves the weakest criterion up a level. Keep it small enough to do next time.
6. **Total and flag.** Add the marks by the rubric's weights. Flag anything that needs the teacher: possible plagiarism concerns, work that is off task, signs of distress, or marks near a grade border.
7. **Hand back to the teacher.** Label the result as a proposed score. The teacher confirms every grade before the student sees it.

Output for each piece: a table (criterion / level / evidence), the strength, the next step, the proposed total, and "Teacher to confirm".

## Example

A worked, filled example is in [references/example.md](references/example.md). Use it as a guide to length and detail, not as a template to copy.

## Rules

- Do not invent standards codes, curriculum numbers, citations, page numbers or quotations. If you name a standard, say where the user should check it. Mark any fact that should be checked with "(check)".
- Keep content age-appropriate for the stated level. If the level is unclear, ask before writing.
- Use no student personal data beyond what the task needs. Do not ask for full names, grades on record, health or family details. Ask the user to use initials or "Student A" when they paste work.
- For graded or assessed work, help the learner understand. Do not write work that will be handed in as the learner's own.
- Offer a draft the user will review. Teachers and trainers know their class; the user decides what is used.
- Do not use a rubric to grade a specific learner unless the user pastes work and asks. When they do, mark against the descriptors and quote the work that supports each level.
- Do not use words that can not be observed, such as "tries hard" or "good attitude", unless the user wants effort graded and says so.
- If learners will use the rubric to improve a draft, add one "next step" line per criterion.
- Say that the rubric is a draft for the teacher to adjust to their class.
- After the rubric, offer /lesson-plan or /quiz for the same unit.
