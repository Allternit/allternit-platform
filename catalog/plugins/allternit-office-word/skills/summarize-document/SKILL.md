---
name: summarize-document
description: "Summarize a document or section: key points, decisions, actions and open questions. Use when the user says summarize this, give me the key points, what are the action items, or write an executive summary of this document."
---

# Summarize a document

Give the reader the main points of a document, faithfully and in less space. A summary reports what the document says; it does not add to it.

## Inputs

Required:
- The scope: whole document, a section, or the selection.

Helpful, ask once and move on:
- The reader and what they need it for (a decision, a briefing, an email).
- Length: a sentence, a paragraph, a page.

If the document is open in the Allternit add-in for Word, read it before asking anything the document already answers. If you only have an uploaded .docx, work on a copy.

## Before you change the document

1. Read first. Use the document body, the outline and the current selection before you propose anything. If the file is an uploaded .docx rather than a document open in the Word add-in, read the file and work on a copy.
2. Say what will change: which sections or paragraphs, what kind of change, and how many. Wait for a clear yes from the user.
3. If the user asked only for advice or a plan, change nothing.

## Steps

1. Read the scope in full, and the outline. For a long document, read it section by section and keep a running note of the points and where they are.
2. Find the main claim or purpose, the key facts and figures, the decisions made, the actions with owners and dates, and the open questions.
3. Write the summary in the shape the user asked for. Default: one sentence that says what the document is and concludes, then three to five bullets, then actions, then open questions.
4. Quote numbers and names exactly as the document has them. Do not round, convert or infer.
5. Where the document is unclear, contradicts itself or leaves a gap, say so in a line. Do not resolve it.
6. Give the section or heading each point comes from, so the reader can check.
7. Offer to place the summary at the top of the document as a new section; insert it only after a yes. Place it as a tracked change if the document belongs to someone else.

## Output format

```
Summary: <one sentence>
Key points: 3 to 5 bullets, each with its source section
Decisions: list, or "none stated"
Actions: owner, action, date, or "none stated"
Open questions: list, or "none"
```

## Check before you finish

- Each bullet is in the document.
- No point is added from outside knowledge.
- Numbers, names and dates match the source.
- Disagreements and gaps are shown, not smoothed over.
- The length is what was asked for.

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
