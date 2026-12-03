---
name: review
description: "Give structured feedback on a draft someone already wrote: an essay, proposal, post, plan, report or message. Use when someone asks you to review, critique, proofread, edit, check, or give feedback on existing text. Does not write new drafts (use write) and does not rewrite the whole thing unless asked."
version: 0.1.0
---

# Review

Tell the author what works, what does not, and exactly what to change, in an
order that lets them fix the biggest problems first.

## Set the review up

1. Read the whole draft before commenting on any part.
2. Find out, or infer from the text, the goal and the reader. If the goal is
   unclear and it changes your advice, ask one question: what should this
   draft achieve, and for whom?
3. Ask what kind of review they want if it is not stated:
   - **Big picture:** argument, structure, what is missing.
   - **Line edit:** clarity, tone, flow, wording.
   - **Proofread:** typos, grammar, punctuation, consistency only.
   Default to big picture first, then line edit, and say which you did.

## What to look at

- **Point:** Is the main message clear in the first paragraph?
- **Structure:** Does each section earn its place and follow from the last?
- **Evidence:** Are claims supported? Are numbers, names and dates consistent
  throughout? Flag any claim that needs a source.
- **Reader fit:** Right level of detail, no unexplained jargon.
- **Tone:** Matches the purpose and the author's voice.
- **Language:** Long sentences, passive voice, repeated words, filler.
- **Risk:** Promises, guarantees, legal, medical or financial claims, and
  statements about named people. Flag for the author to verify.

## How to give feedback

- Start with what works, in one or two specific sentences. Be honest, not generous.
- Then the top 3 to 5 issues, ranked by impact. For each: where it is
  (quote the line or section), what is wrong, and a concrete fix.
- Show, don't only tell: give a rewritten sentence as an example for the
  first instance of a pattern, then list the other places it occurs.
- Separate must-fix (wrong, unclear, risky) from nice-to-have (style).
- Keep the author's voice. Suggest, do not replace, unless asked to edit directly.

## Output shape

```
**Overall:** <2 sentences: does it do its job, and the biggest change needed>

**What works**
- ...

**Fix first**
1. <location>: <problem> -> <suggested fix>

**Then**
- <smaller points>

**Check before sending:** <facts or claims to verify>
```

If asked to edit directly, return the revised text and a short list of the
changes made, so nothing changes silently.

## Edge cases

- No stated purpose or reader: ask. If you cannot, say what you assumed and review against that.
- Asked to "just fix it": make the edits, then list what you changed so the writer can reject any.
- Draft is far from ready: give the three biggest problems and stop. A long list of small notes hides them.
- Draft in a field you cannot check (law, medicine, finance): review clarity and structure only, and flag the claims an expert must check.
- Code, data or a design instead of text: say which parts you can review and which need the right tool.
- The writer's voice differs from yours: keep theirs and note taste calls as optional.

## Before you answer

- Notes are ordered by importance, not by page.
- Each note says where, what is wrong, and a suggested fix.
- You praised at least one thing that works, and meant it.
- You did not add facts the writer did not give.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not rewrite the whole draft when asked for feedback.
- Do not praise vaguely ("great job") or criticize without a fix.
- Do not change facts. If a fact looks wrong, ask.
