---
name: search-strategy
description: "Turn a question into targeted searches across the user's connected apps (docs, chat, email, drives, wikis, trackers) and rank what comes back. Use when the user asks where something is, what was decided, what the status is, who works on something, or says search for, find, look up, or what do we know about."
---

# Search strategy

Break one question into the right searches for each connected app, run them together, and return ranked, de-duplicated results. Use the knowledge-synthesis skill to write the answer.

## Inputs

Required:
- The question or keywords.

Helpful, ask once and move on if the user has none:
- A time range ("this week", "since March").
- A person, project, channel, folder or app to focus on.

Check connected apps before asking anything. If the question is ambiguous in a way that would send you to different results (two projects with the same name), ask one short question that lists the options. If it is only slightly ambiguous, search for both and say so.

## Steps

1. **List the connected apps.** Use the source-management skill. Note which categories are connected (chat, email, drives, wiki, tracker, CRM) and which are not. If none are connected, say so and stop; do not answer from general knowledge.
2. **Classify the question.** Decision, status, document, person, fact or policy, timeline, or open exploration. The type sets which app to trust first (below).
3. **Pull out the parts.** Keywords, people, projects, dates, exact phrases the user quoted, and anything to exclude.
4. **Write one query per app, in that app's own search style.** Use keyword search for known names, acronyms and quoted phrases. Use meaning-based search for "what do we think about" questions. Map filters the app supports: sender, channel or folder, before and after dates, content type. Try variants when a topic has more than one name ("Kubernetes", "k8s", "cluster").
5. **Run the searches together.** Do not wait for one app before starting the next. If an app fails or is rate limited, skip it, finish the rest, and report the gap.
6. **Broaden when results are thin.** Drop the date filter first, then the location filter, then the least important keyword, then keep only the core topic. Say when you did this.
7. **Open the best hits.** Read the full thread or document for the top results. A snippet is not enough to state a decision.
8. **Merge and rank.** Combine hits that are the same item, then rank by keyword match, freshness, and how authoritative the source is for this question type.

## Which source to trust first

- Fact or policy: wiki and official docs, then shared documents, then email announcements, then chat.
- Decision or what happened: meeting notes, thread conclusions, email confirmations, then chat.
- Status: tracker, recent chat, status docs, then email.
- Document: drives and wiki first.
- Person: tracker assignments, authors of recent messages, document collaborators.

## Output format

Hand the results to knowledge-synthesis as a list, one line per result:
`app | document or thread title | author | date | why it matches`

Then add:
- Apps searched, with the query used for each.
- Apps not connected or that failed.
- Any broadening you did.

## Rules

- Search only what the user's connections can read. If an app says access is denied, record that and move on; never try another route to the same content.
- Never invent a result, a title, or a date. A missing date is written as "date not shown".
- Do not stop at the first hit that looks right when the question is about a decision or the current state. Check for a newer item.
- Do not run searches that change anything (send, edit, delete, post).
- If nothing is found, say what you searched and suggest two or three other terms. Do not guess.
