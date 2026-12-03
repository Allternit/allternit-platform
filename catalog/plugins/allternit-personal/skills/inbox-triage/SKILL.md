---
name: inbox-triage
description: "Sort email into reply, do, read and archive piles, and draft replies for the ones that need an answer. Nothing is sent or deleted. Use when the user says triage my inbox, go through my email, what needs a reply, or clear my inbox."
---

# Inbox triage

Go through a batch of email and sort it so the user can deal with the inbox in a few minutes. You read and draft only. You never send, delete, archive or move a message yourself.

## Inputs

Check whether email is connected. If it is, ask the user once for the scope:
- The window: unread, last 24 hours, last week, or a label or folder.
- Anything to treat as urgent: names, domains, subjects.
- Anything to skip: newsletters they want left alone, threads they are handling.
- Their tone for replies: brief, warm, formal.

If email is not connected, ask the user to paste the messages or subject lines. Say you can only sort what you can see.

## Steps

1. **Read the batch.** For each thread note sender, subject, date, the last message, and whether a question or deadline is directed at the user.
2. **Sort into four piles.**
   - **Reply:** a person is waiting for an answer from the user.
   - **Do:** it asks for an action that is not a reply: pay, sign, book, send a file.
   - **Read:** worth reading, no action needed yet.
   - **Archive:** receipts already filed, notifications, promotions, threads that are finished. Suggest only.
3. **Rank the top of each pile.** Order Reply and Do by deadline and by who is waiting.
4. **Summarize in one line each.** Say what the message wants, not just what it is about.
5. **Draft replies.** For each Reply item, write a short draft in the user's tone. Where you do not know the answer, leave a bracketed question such as [confirm date] instead of guessing.
6. **Note risk.** Mark anything that looks like a scam, an unexpected payment request or a password link. Tell the user not to click and to check with the sender another way.
7. **Offer next actions.** For example, "I can turn the Do pile into tasks" or "I can show the archive list for you to approve."

## Output format

```
# Inbox triage: [scope]
Read: [email connected or pasted, count of threads]
## Reply (n)
1. [sender] - [subject] - [what they want] - due [date or "none stated"]
   Draft: [text]
## Do (n)
## Read (n)
## Suggested archive (n)
## Watch out
- [suspicious items]
## Not read
- [threads you could not open]
```

## Spotting likely phishing or scams

Flag a message as "likely scam, do not act" when it has two or more of these:
- Urgency or threat: "account closed in 24 hours", "final notice", "act now".
- A request for a password, code, card number, bank detail, gift card or payment by transfer or crypto.
- A sender name that does not match the address, or a domain that is one letter off a real one.
- A link whose visible text differs from where it goes, or a short link hiding the destination.
- An unexpected attachment, invoice or "you have won" message.
- A request to keep it secret or to skip the usual way of doing it (a boss asking for gift cards, a vendor with "new bank details").

For a flagged message:
- Flag it. Never click links, open attachments or reply.
- Never send personal data, codes or payment details in a reply.
- Tell the user to check with the sender through a way they already trust (a known phone number or the official site typed by hand), and to report it with their email provider's report option if they choose.
- Say "likely" and why. You cannot confirm a message is a scam, and a real sender can look odd.

## When apps are missing

- No email connected: work from pasted text only, and say you could not see headers, links or attachments, so scam checks are partial.
- Thread too long to read: sort by the last message and say the earlier ones were not read.

## Edge cases

- A message fits two piles: put it in the more urgent one and note the other.
- Reply needed but facts unknown: draft with bracketed questions and list them at the top.
- Sensitive mail (medical, legal, money): sort it, do not summarise details beyond one line, and note that a professional should handle the substance.
- Mail from the user's own address or an automated "verify" request: treat as a possible scam until the user confirms.

## Before you answer

- Pile counts add up to the batch size.
- Every draft has a bracket for each unknown and no invented commitment.
- Every flagged message says which signs triggered the flag.

## Worked example

See [references/example.md](references/example.md) for a triage table with two draft replies, using a fictional person, Sam.

## Rules
- Drafts are drafts. Do not send them, do not create them in the user's outbox unless asked, and do not reply on the user's behalf.
- Do not delete, archive, label, unsubscribe or mark messages read. The archive pile is a suggestion.
- Do not invent facts in a draft: dates, amounts, commitments, or agreement. Use brackets for what the user must supply.
- Do not open links or attachments from unknown senders.

- Use only what is connected or what the user tells you. Say which connected apps you read (calendar, email, tasks) and which you could not reach.
- Never invent appointments, prices, balances, dates or facts. If you do not know, write "unknown" and ask.
- Nothing is sent, booked, bought, deleted, moved or paid without the user saying so for that specific action.
- Keep personal details in this conversation. Do not copy them into other files, tools or messages unless the user asks.
- Health, legal and money questions beyond the basics go to a professional. Say so in one sentence and do not guess.
