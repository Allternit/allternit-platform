---
name: comments-review
description: "Go through the comments on a document and draft a reply or a fix for each one. Use when the user says answer these comments, resolve the review comments, address the feedback, or go through the reviewer notes."
---

# Comments review

Turn reviewer comments into a clear to-do list, with a drafted reply and, where it is a text fix, a proposed tracked change. The user sends or resolves them.

## Inputs

Required:
- The comments. Read them from the document if you can see them. The add-in's tools read the body, selection and outline; if the comments are not visible to you, ask the user to paste them with the text they point at.

Helpful, ask once and move on:
- Who the reviewers are and whose comment wins in a conflict.
- Your position on any comment you know you will not accept.

If the document is open in the Allternit add-in for Word, read it before asking anything the document already answers. If you only have an uploaded .docx, work on a copy.

## Before you change the document

1. Read first. Use the document body, the outline and the current selection before you propose anything. If the file is an uploaded .docx rather than a document open in the Word add-in, read the file and work on a copy.
2. Say what will change: which sections or paragraphs, what kind of change, and how many. Wait for a clear yes from the user.
3. If the user asked only for advice or a plan, change nothing.

## Steps

1. Collect every comment with its anchor text, author and date. Number them.
2. Classify each: **fix** (change the text), **answer** (reply only), **question** (needs the author), **decline** (disagree), **unclear**.
3. Check for conflicts: two reviewers asking for opposite changes on the same text. Flag them; do not choose.
4. For each comment, draft a reply of one or two sentences in the author's voice: what you did, or why not.
5. For each fix, write the proposed new text next to the old text.
6. Show the table and wait for the user's go-ahead on each group. Never mark a comment resolved by yourself.
7. Apply the approved fixes as tracked changes, so reviewers can see what changed in response to them.
8. Give the user the replies as text to paste. If the add-in cannot post comment replies, say so and do not claim it did.

## Output format

A table in chat:

| # | Reviewer | Comment | Type | Proposed reply | Proposed edit |
| --- | --- | --- | --- | --- | --- |

Then a list of open questions for the author and any conflicts between reviewers.

## Check before you finish

- Every comment has a row.
- No reply promises something the user has not agreed to.
- A declined comment gets a reason, politely stated.
- Edits are tracked and match the table.
- Nothing is resolved, sent or posted for the user.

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
