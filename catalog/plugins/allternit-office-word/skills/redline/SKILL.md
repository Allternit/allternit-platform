---
name: redline
description: "Mark up a document with tracked changes and give a reason for each change. Use when the user says redline this, suggest edits, mark this up, or review and edit with tracked changes."
---

# Redline with tracked changes

Propose edits as tracked changes, so every change can be accepted or rejected, and attach a reason to each one. This skill is for edits to text the user or someone else wrote.

## Inputs

Required:
- The scope: selection, section or whole document.
- The goal of the redline: what the markup should achieve (shorter, firmer, aligned with a position, fixes against a checklist).

Helpful, ask once and move on:
- The position to take, if it is a negotiation.
- Terms that must not change.
- Who will read the markup and whether they want reasons in the text or in a list.

If the document is open in the Allternit add-in for Word, read it before asking anything the document already answers. If you only have an uploaded .docx, work on a copy.

## Before you change the document

1. Read first. Use the document body, the outline and the current selection before you propose anything. If the file is an uploaded .docx rather than a document open in the Word add-in, read the file and work on a copy.
2. Say what will change: which sections or paragraphs, what kind of change, and how many. Wait for a clear yes from the user.
3. If the user asked only for advice or a plan, change nothing.

## Steps

1. Read the scope and the outline. Note the author and any existing tracked changes. Do not accept or reject other people's changes.
2. Build a change list before touching the document. For each change: location, the old text, the new text, and one sentence of reason. Keep each change as small as it can be, so the reader sees exactly what moved.
3. Group the list: must-fix, should-fix, optional. Show the list to the user with counts, and wait for a yes. Offer to drop any item.
4. Turn tracked changes on. Say that you did.
5. Apply the approved changes one at a time. Replace phrases, not whole paragraphs, unless the paragraph is rewritten.
6. Put the reason where the user asked. Default: a numbered table or list in chat, and nothing extra in the document body.
7. Read the document back with changes shown. Confirm every change matches the list and nothing else moved.
8. Leave every change pending. The user accepts or rejects.

## Output format

- Tracked changes in the document.
- A change list: number, location, old text, new text, reason, priority.
- Open questions: anything that needs the author's decision.

Contract redlines: if the document is a contract or legal agreement, redline only what the user asked, and point the user to the Legal plugin's contract-review skill for a clause-by-clause review. Every contract redline carries this line: "Draft for review, not advice." Do not present markup as a legal position.

## Check before you finish

- Every change has a reason.
- No change is outside the approved list.
- No change accepted or rejected for the user.
- Numbers, dates, names and defined terms changed only where the list says so.
- The tracked changes show under the right author and can be rejected one by one.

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
