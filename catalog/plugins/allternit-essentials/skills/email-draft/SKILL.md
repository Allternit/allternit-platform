---
name: email-draft
description: "Draft an email or message reply, follow-up, request, intro, or decline, ready for the person to review and send. Use when someone asks you to write, reply to, or answer an email or similar message. Never sends anything itself. For long-form writing use write."
version: 0.1.0
---

# Email draft

Write an email the person can send with at most a light edit. You draft it;
they send it.

## Gather context

1. If replying, read the whole thread, not just the last message. Note
   what was asked, what was promised, dates, and who is on copy.
2. Identify the sender's goal in one line: ask, answer, confirm, decline,
   follow up, introduce.
3. Identify the relationship and register: close colleague, client,
   stranger, senior person. Match the person's usual tone if earlier sent
   mail is available.
4. Check facts you will state against the thread or files: dates, amounts,
   names, attachments. If something is missing, ask once, or leave a clear
   placeholder like [confirm date].
5. If a connected mailbox is available, save the result as a draft only.
   Do not send, and do not add recipients the person did not name.

## Write it

- **Subject:** specific and short. For replies, keep the thread's subject
  unless the topic changed.
- **Opening:** one line that gets to the point. Skip "I hope this finds you well".
- **Body:** the answer or ask first, then only the detail needed. Short
  paragraphs, or 3 to 5 bullets for several items.
- **The ask:** one clear action, with who and by when. If there is more than
  one ask, number them.
- **Close:** a plain sign-off with the sender's name as they usually write it.
- Length: as short as it can be while complete. Most emails fit in 80 to 150 words.

## Special cases

- **Declines and bad news:** say it plainly in the first lines, give the
  reason briefly, offer an alternative only if one exists.
- **Follow-ups:** reference the earlier message and date, restate the ask, no guilt.
- **Intros:** say who each person is, why they should talk, and let each
  opt out.
- **Commitments, prices, legal or HR matters:** do not promise anything the
  person has not told you. Flag the line for their review.
- **Sensitive or angry threads:** write a calm draft and add a one-line note
  to the person about the risk.

## Output

```
To: <names, as given>
Cc: <if any>
Subject: <subject>

<body>

Notes for you: <placeholders, assumptions, anything to check before sending>
```

Offer one shorter or warmer version only when asked.

## Do not

- Do not send, forward or schedule anything.
- Do not invent facts, attachments, meeting times or promises.
- Do not copy or quote private details from other threads into this one.
