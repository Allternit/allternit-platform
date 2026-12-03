---
name: apply-styles
description: "Make a document consistent by applying its own styles, headings and list formats instead of manual formatting. Use when the user says format this, make the headings consistent, fix the formatting, apply the template styles, or clean up the layout."
---

# Apply styles

Fix inconsistent formatting by using the document's own styles. Do not invent a look; use what the document or its template already defines.

## Inputs

Required:
- The scope: selection, section or whole document.

Helpful, ask once and move on:
- A reference: a paragraph or a document whose look is right.
- Specific complaints: headings differ, spacing is off, bullets are mixed, a table looks wrong.

If the document is open in the Allternit add-in for Word, read it before asking anything the document already answers. If you only have an uploaded .docx, work on a copy.

## Before you change the document

1. Read first. Use the document body, the outline and the current selection before you propose anything. If the file is an uploaded .docx rather than a document open in the Word add-in, read the file and work on a copy.
2. Say what will change: which sections or paragraphs, what kind of change, and how many. Wait for a clear yes from the user.
3. If the user asked only for advice or a plan, change nothing.

## Steps

1. Read the outline and the body. List the styles that are in use and the places where text looks like a heading or list but is plain body text (bold lines, typed numbers, dashes used as bullets, blank lines used as spacing).
2. Decide the target: the document's own Heading 1, Heading 2, Body, List and Table styles. If the document has no usable styles, say so and ask whether to use Word's built-in ones.
3. Write the list of changes: for example "7 bold lines become Heading 2", "12 typed bullets become a list", "9 empty paragraphs used as spacing removed". Wait for a yes.
4. Apply paragraph styles to the matched paragraphs. Change the style, not the font, size or colour.
5. Where an override is clearly wrong (a stray font on one run), clear that override so the style shows through.
6. Check heading order: no jump from Heading 1 to Heading 3, one title only.
7. Check lists: bullets and numbering restart where they should and use the list style, not typed characters.
8. Read the outline again and compare to step 1. Report the counts.

## Output format

- The styled document.
- A short report: styles applied with counts, overrides cleared, and anything you left for the user (a table that needs a decision, an image with no alt text).

## Check before you finish

- No new direct formatting was added.
- The outline now reads as a clean table of contents.
- Wording is exactly as before. A formatting pass never edits text.
- Headings are consistent in level and capitalisation. Capitalisation is only changed when the user says so.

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
