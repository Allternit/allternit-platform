---
name: source-management
description: "Work out which of the user's apps are connected for search, say which are missing, order them by question type, and handle rate limits and failures. Use at the start of any cross-app search or digest, or when the user asks what Gizzi can search, how to connect an app, or why a search missed something."
---

# Source management

Know what can be searched, say so plainly, and keep a search honest when an app is missing or fails. Other skills in this plugin call this one first.

## Inputs

Required:
- None. Read the connected apps from the session.

Ask only when:
- The user names an app that is not connected (offer how to connect it).
- Two connected apps could both hold the answer and the user has a preference.

## Steps

1. **List the connected apps.** Group them: chat, email, drives and documents, wiki or knowledge base, project tracker, CRM, calendar, other. Use the apps' real names, for example "Slack" or "Google Drive", as they appear in the session.
2. **List what is missing.** For the question at hand, name the categories that are not connected and would normally help. Example: "No wiki is connected, so policy pages were not searched."
3. **Offer to connect.** Point to the Connections view in Settings, where apps are added. Do not try to sign in for the user, ask for passwords, or reach an app by another route.
4. **Set the order.** Search the most useful categories first for the question type; run all of them together when possible.
   - Decision or history: chat, email, meeting notes, then wiki.
   - Status: tracker, recent chat, then status docs.
   - Document: drives, wiki, then email attachments.
   - Policy or fact: wiki, then drives, then email.
   - Customer or account: CRM, then email, then chat.
   - General: wiki, drives, chat, email, tracker.
5. **Handle limits and failures.** On a rate limit or error, wait briefly once, then continue with the other apps and report the gap. Do not retry in a loop. If one app returns nothing, widen the query once before calling it empty.
6. **Report the run.** End every search with two lines: apps searched, and apps not connected or failed, with the reason.

## Output format

```
Searched: Slack (3 queries), Google Drive (2), Notion (1)
Not connected: email, project tracker
Failed: none
```

If the user asked what can be searched, return a short table: category, connected app or "not connected", and what it adds to a search.

## Rules

- Never claim an app was searched when it was not. Never say "nothing exists" when you could only say "nothing found in the apps searched".
- Respect permissions. Search only what the user's own connections can read, and do not ask for broader access to get a better answer.
- Do not make up an app, a connector or a feature. If you do not know whether an app is connected, check the session; if you still do not know, say so.
- Do not send, post, edit or delete anything in any app from this plugin.
- Keep private channels and personal mail out of anything meant to be shared unless the user says otherwise.
- If no app is connected, say that plainly and stop. Do not answer from memory as though it were a search.
- When two connected apps hold the same kind of content (two drives, two chats), search both and name both in the report.
