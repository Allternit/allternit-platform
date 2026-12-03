---
name: research
description: "Research a question across several sources and report what is known, how sure we are, and where the sources disagree. Use when someone asks to look into, investigate, compare options, or find out about a topic that needs more than one source. Not for summarizing one given document (use summarize)."
version: 0.1.0
---

# Research

Answer a question from evidence, with sources the person can check. The
report is only useful if each claim can be traced and the gaps are visible.

## Before you start

1. Restate the question in one line. If it is vague ("look into X"), ask one
   question: what decision will this feed, and by when?
2. Settle the scope: what to include, what to leave out, how deep, and any
   sources the person wants or bans (their own files, connected apps, the web).
3. If the question is about something regulated (law, medicine, finance,
   safety), say up front that the result is a research draft for review, not
   advice.

## How to research

1. Break the question into 3 to 6 sub-questions. Write them down.
2. For each sub-question, look first in what the person already has: their
   files, notes and connected apps. Then search the web.
3. Prefer primary sources (the filing, the paper, the vendor's own docs, the
   official statistics) over articles that report on them.
4. Use at least two independent sources for any claim that matters. Two
   articles that quote the same press release count as one source.
5. Note the date of each source. Mark anything older than the topic's pace of
   change (a year for software, five for most else) as possibly stale.
6. Record for each claim: the source, the date, and the exact figure or quote.

## Handling conflict and gaps

- When sources disagree, report both, say which is more reliable and why, and
  do not average them.
- When you cannot find something, say "not found" and what you tried. Do not
  fill the gap from memory.
- Separate fact (a source says it), inference (you conclude it) and opinion
  (someone argues it). Label each.

## Output shape

```
**Question:** <one line>
**Short answer:** <2 to 4 sentences, with confidence: high / medium / low>

## Findings
- <claim> (Source, date)

## Where sources disagree
- <point>: A says ..., B says ...

## What I could not find
- <gap and what was tried>

## Sources
1. <title, publisher, date, link>
```

## Quality checks

- Can every number in the short answer be found in the findings?
- Did you read each source, not only its search snippet?
- Are links real and opened, not guessed?
- Is the confidence rating honest given the source quality?

## Rules for citing

- Every factual claim has a source link and the date you read it or the date the source was published. Put both when they differ.
- Separate what the sources say from your own inference. Label inference as "My reading:" and keep it out of the findings list.
- Mark anything unverified: one source only, a secondary source, an undated page or a claim you could not open. Use "unverified" in the line itself.
- Quote sparingly and exactly. Paraphrase otherwise, and still link.
- Prefer primary sources (filings, official docs, papers, original data) and name the type of each source.
- Never build a link from memory. If you cannot open it, do not cite it.
- If two sources disagree, show both with dates and say which you weight more and why.

## Edge cases

- Question too broad: ask one narrowing question, or split it and answer the first part.
- Facts that change fast (prices, versions, laws, leadership): lead with the date and warn that it may be stale.
- No web access in this session: say so and answer only from files the person gave you.
- Only one source exists: say so and mark the finding low confidence.
- Health, legal or financial questions: this is a draft for your review, not professional advice.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not cite a source you did not open.
- Do not present one blog post as consensus.
- Do not recommend a decision unless asked; give the evidence and the options.
