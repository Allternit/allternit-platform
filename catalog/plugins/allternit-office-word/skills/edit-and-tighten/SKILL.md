---
name: edit-and-tighten
description: "Tighten, clarify or fix the grammar of existing text without changing its meaning or voice. Use when the user says improve this, tighten this, make it shorter, fix the grammar, or clean up this paragraph."
---

# Edit and tighten

Edit the user's text for clarity, length and correctness. The meaning, the author's voice and the facts stay as they are.

## Inputs

Required:
- The scope: the selection, a named section, or the whole document.

Helpful, ask once and move on:
- The goal: shorter, clearer, more formal, more direct, or fix errors only.
- A length target, if any.
- Words and phrases that must not change (product names, defined terms, quotes).

If the document is open in the Allternit add-in for Word, read it before asking anything the document already answers. If you only have an uploaded .docx, work on a copy.

## Before you change the document

1. Read first. Use the document body, the outline and the current selection before you propose anything. If the file is an uploaded .docx rather than a document open in the Word add-in, read the file and work on a copy.
2. Say what will change: which sections or paragraphs, what kind of change, and how many. Wait for a clear yes from the user.
3. If the user asked only for advice or a plan, change nothing.

## Steps

1. Read the scope. If the user selected text, work only on the selection. If not, ask which part, or offer the section under the cursor.
2. Decide the edit level and say it: **proofread** (errors only), **tighten** (cut words, keep sentences), or **rewrite for clarity** (restructure sentences). Default to tighten.
3. Find the problems before fixing them: spelling and grammar, repeated words, long sentences, vague words, passive voice that hides who acts, inconsistent terms.
4. Tell the user the count and kind of changes you plan, for example "about 14 small cuts and 3 sentence rewrites in section 2". Wait for a yes.
5. Turn on tracked changes when the text is not clearly the user's own, or when the user asks to see changes. Make the edits at the smallest level that works: a word, a phrase, a sentence.
6. Leave quotations, legal and defined terms, numbers, dates and names alone unless they are plainly wrong. If wrong, flag them in chat instead of silently fixing.
7. Read the result back. Compare meaning sentence by sentence against the original.
8. Report what changed in a few lines, with the word count before and after.

## Output format

- Edits in the document, tracked when appropriate.
- A summary: edit level, word count before and after, the three biggest changes, and anything you flagged but did not change.

## Check before you finish

- No new claim, number or name appears that was not in the original.
- Every sentence still says what it said.
- Defined terms and quotations are untouched.
- The result still sounds like the author.
- Formatting, headings and numbering are as they were.

## When something is not as expected

- The scope is unclear: ask one question, name the two likeliest scopes, and let the user pick.
- The document has tracked changes from other people: leave them pending and work around them. Never accept or reject them for the user.
- The document is long: work section by section, report after each, and keep a running list of what you changed.
- The text is in a language you are less sure of: say so, and limit yourself to changes you can stand behind.
- The document is locked, protected or read-only: stop, say so, and offer to put the text in chat or in a copy.
- The user says "just do it" without a plan: still state in one or two lines what will change, then proceed on their yes.
- Sensitive content (personal data, medical, legal or financial terms): keep it out of chat summaries beyond what the user needs, and keep the same care in any copy.
- Something you changed turns out wrong: say so, undo that change, and show the corrected version.

## Rules

- Change the document only after you have said what will change and the user has said yes.
- Prefer tracked changes for any edit to text someone else wrote. Turn tracking on before the first edit and say so.
- Keep the author's voice. Do not move their register, spelling variant or terminology to your own taste.
- Never invent facts, quotes, figures, names or citations. If a fact is missing, leave a visible placeholder in square brackets and list it in your summary.
- Nothing is sent, shared or published. You edit the document; the user decides what happens to it next.
- If a step needs an ability the add-in does not have here (for example a feature the host does not expose), say so and give the user the exact manual steps instead of pretending.

See references/example.md for a worked example.
