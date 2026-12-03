---
name: fill-template
description: "Fill a document template from the user's data, using content controls or clearly marked placeholders. Use when the user says fill in this template, complete this form letter, populate the placeholders, or turn this template into a finished document."
---

# Fill a template

Complete a template with real values. Fill content controls by tag or title when the template has them, and bracketed placeholders when it does not. Anything missing stays visibly open.

## Inputs

Required:
- The template (open document or uploaded .docx).
- The data: pasted values, a table, or a source document.

Helpful, ask once and move on:
- For several documents from one template: the list of records. Do them one at a time and confirm the first before the rest.
- Format rules: date style, currency, name order.

If the document is open in the Allternit add-in for Word, read it before asking anything the document already answers. If you only have an uploaded .docx, work on a copy.

## Before you change the document

1. Read first. Use the document body, the outline and the current selection before you propose anything. If the file is an uploaded .docx rather than a document open in the Word add-in, read the file and work on a copy.
2. Say what will change: which sections or paragraphs, what kind of change, and how many. Wait for a clear yes from the user.
3. If the user asked only for advice or a plan, change nothing.

## Steps

1. List the content controls in the document with their tag, title and current text. If there are none, find placeholders: [Name], {{date}}, ___ and lines of XXXX.
2. Match each control or placeholder to a value in the data. Build a table: field, value, source. Show it with the unmatched fields at the top.
3. Ask for the missing values. Do not guess names, amounts, dates or addresses. A field with no value stays as it is and is listed.
4. Check formats: dates in one style, money with the currency, names spelled as given.
5. Wait for a yes, then fill the controls by tag or title. For placeholders, replace the text; use tracked changes when the user wants to see what was filled.
6. Leave the template's formatting alone. The filled text takes the control's own style.
7. Read the filled document and search it for leftover brackets, braces and blanks.
8. For a batch, produce one filled copy per record only after the first is approved, and never overwrite the master template.

## Output format

- The filled document (a copy, not the master).
- A table: field, value, source, and a list of fields still open.

## Check before you finish

- No placeholder is silently dropped. Each is filled or listed as open.
- Every value matches the data exactly, including spelling and numbers.
- The master template is unchanged.
- Dates, amounts and names are formatted the same way everywhere they appear.
- Nothing was sent to the people named in it.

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
