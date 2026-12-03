---
name: knowledge-synthesis
description: "Combine search results from several apps into one answer with sources, dates and a confidence note. Use after a search, or when the user asks to summarize what the team knows, reconcile conflicting information, or write up what was found with citations."
---

# Knowledge synthesis

Take results from several apps and write one answer the user can trust and check. The answer comes first, the evidence after.

## Inputs

Required:
- The user's question.
- The search results (from the search-strategy skill, or pasted by the user).

Helpful, ask once:
- Who the answer is for. If it will be shared with others, apply the privacy rule below.

## Steps

1. **De-duplicate.** Merge results that are the same item: same text, same author, same day, or one pointing at another ("as discussed in chat"). Keep the fullest version as the main text and cite every place it appeared. Keep items separate when they reach different conclusions, come from different people, or are different versions of a decision.
2. **Group.** Cluster the rest by topic or by question part.
3. **Check dates.** Put the items in time order. For a status or decision question, the newest authoritative item wins, but older items that disagree are still reported.
4. **Rate confidence.** High: several recent, authoritative sources agree. Moderate: one source, or older than a month. Low: old, informal, mid-thread, or draft only. Write the level in plain words, not a score.
5. **Write the answer.** Lead with the answer, then the detail, then sources. Do not list raw results.
6. **Mark gaps.** Say what you could not find, which apps were not searched, and where a person should confirm.

## Output format

```
**Answer** (2 to 4 sentences, with confidence: high / moderate / low and why)

**Detail** (grouped by theme; each claim ends with its source in brackets)

**Where sources disagree** (only if they do; each side with app, item and date)

**Sources**
- App: document or thread title, author, date
- ...

**Searched:** apps used
**Not connected or failed:** apps
**Not found:** what is still missing
```

For 1 to 5 results show each with its context. For 5 to 15, group by theme and name the top sources. For more than 15, give the three to five findings with how many sources back each, and offer to dig into one.

## Rules

- Every fact cites where it came from: the app, the document or thread, and the date. Add the author when it matters.
- Never invent a source, quote, title or date. Quote only text you read.
- Do not fill gaps from general knowledge without saying so. If you add something that is not from the user's apps, label it "General knowledge, not from your apps".
- When sources disagree, show both sides with dates. Say which looks newer or more authoritative, but do not delete the other.
- Use only what the user's connections can read. Do not say what a private document probably says.
- Keep private messages (direct messages, private channels, personal email) out of summaries meant for sharing unless the user says to include them. Say that you left them out.
- Flag anything older than a month as possibly out of date.
- Do not present a stale or informal source as a decision.

## Check before sending

Each claim has a source. Each source has a date. Conflicts are shown. Gaps are named. The first line answers the question.
