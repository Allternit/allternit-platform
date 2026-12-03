---
name: response-drafting
description: "Draft a customer-facing reply for a ticket, complaint, bug report, outage, feature request, billing question or follow-up, matched to the customer's situation and tone. Use when the user says draft a reply, respond to this customer, write back to them, or needs wording for a hard message."
---

# Response drafting

Write a reply the user can review, edit and send. It must be accurate, plain and specific to this customer. You never send it.

## Inputs

Required:
- What the customer wrote, or the situation to respond to.

Check connected apps first (help desk, mail, chat, docs, notes), then ask once:
- Who the customer is and how long they have been one, and any earlier thread.
- What is true now: confirmed facts, workaround, status.
- What the user has approved to say: refund, credit, fix, date. If nothing, the reply promises none.
- The user's real policy for this case, pasted or linked. If you cannot find it, ask. Do not guess.
- Channel and tone: email, chat, public post.

## Steps

1. **Read the customer's message twice.** Note the literal ask, the feeling behind it, and anything they said we already did wrong.
2. **Check the facts.** Search the conversation history, docs and tracker. Separate confirmed facts from guesses; only confirmed facts go in the reply.
3. **Choose the structure.**
   - Acknowledge the specific problem in one sentence (not "we apologize for any inconvenience").
   - Give the answer or the status.
   - State the next step and who does it. Name a time only if the user gave you one.
   - Close with one clear invitation to reply.
4. **Set the tone.**
   - New customer: a bit more explanation, no jargon.
   - Established customer: direct and brief.
   - Frustrated customer: own the real failure first, no defensiveness, no template phrases, short paragraphs.
   - Outage: what happened, who is affected, current status, when the next update comes.
   - Feature you will not build: say no kindly, give the reason if the user shares it, offer a real alternative.
5. **Check the draft.** Does it answer the question asked? Is every claim confirmed? Is anything promised that was not approved? Is it free of hype and of blame on the customer? Cut anything that reads as filler.

## Output format

```
## Draft reply (for you to review and send)
Subject (if email)
[body]

### Notes for you (internal, do not send)
Facts used and where they came from
What I assumed or could not confirm
Decisions you need to make before sending (refund, credit, date)
Follow-up: when to check back, who owns it
```

Offer a shorter, warmer, or firmer version.

## Rules

- A draft only. Nothing is sent to a customer from here.
- Never promise a refund, credit, fix or timeline that the user has not approved. Say "I am checking and will update you" instead.
- Never invent or paraphrase policy. Quote the user's policy or ask for it.
- Legal threats, safety concerns, security reports and billing disputes go to a human first. Draft only a short holding reply and flag it.
- Do not include other customers' details or more personal data than the reply needs.
- Do not blame the customer, speculate about causes, or promise that it will not happen again.
