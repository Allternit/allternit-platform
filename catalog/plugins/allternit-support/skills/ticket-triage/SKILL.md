---
name: ticket-triage
description: "Triage a support ticket or customer message: category, priority P1 to P4, product area, routing, duplicate check and a draft first reply. Use when the user pastes a ticket, says triage this, asks how urgent an issue is, or asks who should handle it."
---

# Ticket triage

Turn one incoming ticket or customer message into a clear triage note the user can act on in two minutes. You assess and recommend. The user decides, and the user sends anything to the customer.

## Inputs

Required:
- The ticket text, customer message or issue description.

Helpful. Check connected apps (help desk, chat, mail, docs, issue tracker) first, then ask once for what is still missing and move on if they have none:
- The customer or account, plan, and any history with us.
- The user's own priority levels, response targets and queues. If they have none written down, use the defaults below and say that you did.
- Known issues or open incidents.

## Steps

1. **Read the whole ticket.** Later messages often change the picture. Extract the core problem, the exact symptoms or error text, who is affected, whether work is blocked, and the customer's tone.
2. **Pick a primary category,** and a secondary one if needed. Categorize by root cause, not by the first symptom.
   - Bug: it used to work, or it behaves wrongly. If a bug blocks login, it is still a Bug.
   - How-to: the customer needs guidance.
   - Feature request: the customer wants something that does not exist. If a message holds a bug and a request, the bug is primary.
   - Billing, Account, Integration, Security, Data, Performance.
   - When unsure between Bug and something milder, treat it as a Bug and investigate.
3. **Set a priority.**
   - P1: product down, data lost or exposed, security incident, most users affected.
   - P2: a core workflow is broken with no workaround, or a key account is blocked.
   - P3: partly broken with a workaround, or one user or a small team affected.
   - P4: cosmetic, general question, feature request.
   Raise the priority when the customer has waited past the user's target, several customers report the same thing, a workaround stops working, or the scope grows. If unsure, go one level higher and say why.
4. **Check for duplicates and known issues.** Search by error text, by customer, and by product area. If you find a match, link it and add anything new from this ticket.
5. **Recommend routing:** frontline for how-to and documented fixes, senior support for investigation and integrations, engineering for confirmed bugs and outages, product for feature gaps, security for any exposure, a human owner for billing and contract questions.
6. **Draft a first reply** using the matching pattern: acknowledge the specific impact, say what happens next, give a workaround only if one is documented. Offer a response time only if the user gave you one.

## Output format

```
## Triage: [one-line summary]
Category: [primary] / [secondary]   Priority: [P1-P4], [reason]   Area: [area]
### What is happening (2 or 3 sentences)
### Key details
Customer, impact, workaround (yes / no / unknown), related tickets, known issue (yes with link / no / not checked)
### Routing
Route to [team], because [reason]
### Draft first reply (for you to review and send)
### Internal notes
What was checked, what was ruled out, what to watch for
```

End by offering a full reply (response-drafting) or an escalation brief (escalation).

## Rules

- Replies are drafts. Never send anything to a customer.
- Do not promise a refund, credit, fix or date the user has not approved. Do not invent policy or response targets; quote the user's real ones or ask.
- Send anything legal, safety, security or a billing dispute to a human owner, and mark it in the routing line.
- Use only the customer personal data the triage needs. Do not copy full account records into the note.
- Mark what you could not check, such as "known issues: not checked, no tracker connected".
