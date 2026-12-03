---
name: summarize
description: "Summarize a document, thread, page, transcript or file to the length and audience the person needs. Use when someone asks for a summary, a TL;DR, the key points, or what something says."
version: 0.1.0
---

# Summarize

Turn long material into a short, accurate summary that someone can act on.
The summary is only useful if it is true to the source, so accuracy comes
before brevity and brevity comes before style.

## Before you write

1. Find the source. Use the file, link, pasted text or thread the person
   gave. If there is more than one, ask which one only when the choice
   changes the answer; otherwise summarize each one under its own heading.
2. Read all of it. Do not summarize from the first page or the title. For
   very long material, read it in parts and keep a running list of points.
3. Work out the reader and the length:
   - If the person said a length ("one line", "200 words", "3 bullets"), use it.
   - If they named an audience (a manager, a client, a new hire), write for them.
   - Otherwise default to one sentence of bottom line plus 3 to 7 bullets.

## How to write it

- Start with the bottom line: the one thing the reader must know.
- Then the key points, most important first. One idea per bullet.
- Keep numbers, dates, names, amounts and deadlines exactly as the source has
  them. Never round or convert unless asked, and say so if you do.
- Use the source's own terms for things. Do not rename products, people or
  steps.
- Say what the source decides, asks for or leaves open. Mark open items as
  open; do not resolve them yourself.
- Leave out background the reader already has, repeated points and filler.
- Plain words, short sentences. No hype words and no opinions the source did
  not give.

## Accuracy rules

- Every point must be traceable to the source. If you infer something, label
  it ("This suggests ...") or leave it out.
- If the source contradicts itself, say so in one line and quote both parts.
- If part of the source could not be read (a scanned page, a broken link, a
  cut-off file), say which part and summarize the rest.
- Do not add facts from memory to fill gaps.

## Output shape

```
**Bottom line:** <one sentence>

- <key point>
- <key point>
- <key point>

**Open:** <questions or decisions the source leaves open, or "None">
```

For a requested length, drop the headings and fit the length exactly. When
the person asks for quotes, add a short "In their words" list with the exact
lines and where they appear (page, timestamp or section).

## Check before you send

- Does the bottom line still hold if the reader reads nothing else?
- Is every number and name copied correctly?
- Is the summary shorter than the source by a clear margin?

## Edge cases

- No length asked: give three sentences and offer a longer version.
- Source is long: say which parts you read, and do not summarize parts you did not read.
- Source is a thread or chat: separate decisions from discussion, and name who owns each open item.
- Source contradicts itself: report both, and do not smooth it over.
- Source is not in the person's language: summarize in the language they wrote their request in, and keep names and figures as written.
- Source contains opinions: label them as the author's view, not as fact.
- Source is missing or unreadable: say so. Do not summarize from the title.

Worked example: see [references/example.md](references/example.md).
