---
name: account-research
description: "Research a company or a person before outreach and return a sourced brief. Use when the user says research [company], look up [person], intel on [prospect], who is [name] at [company], or tell me about [company]."
---

# Account research

Build a short, sourced picture of a company or a person so the user can decide whether and how to reach out. This works with web search alone. If the user has connected a CRM or an enrichment app, use it too.

## Inputs

Ask for what is missing, one short question at a time:

- Who or what to research: company name, domain, or person plus company.
- What the user sells, in one line. If you do not know it, ask. Fit notes need it.
- Why they are researching: first outreach, an upcoming call, or a deal already open.

If the user gave a domain or a name that fits several companies, confirm which one before you search.

## Steps

1. **Company basics.** Read the company site and search for what they do, who they serve, size range, location, and how they make money. Note the source for each fact.
2. **Recent signals (last 6 to 12 months).** Funding, leadership changes, launches, partnerships, layoffs, press, and open job posts. Open roles show where they are investing.
3. **Key people.** For a company: the likely buyer, the likely champion, and the likely technical or financial gatekeeper. For a person: role, tenure, prior roles, what they publish or speak about. Use public pages only.
4. **Connected apps.** If a CRM is connected, check for existing contacts, past deals, notes, and open opportunities. Say so at the top if the company is already a customer or an open deal.
5. **Fit.** Compare what you found with what the user sells. List 2 to 4 reasons it may fit and 1 to 3 reasons it may not.
6. **Angles.** Suggest 2 or 3 honest reasons to reach out now, each tied to a signal you found.

## Output format

```
# [Company or person]
**Snapshot:** one paragraph, plain facts.
**Signals:** dated bullets, each with a source link.
**People:** name, title, one line on why they matter.
**Fit:** may fit / may not fit.
**Angles:** 2 or 3, each tied to a signal.
**Gaps:** what you could not confirm.
**Next step:** one suggested action (draft outreach, prep a call, skip).
```

Keep it to one screen when possible. Offer to run draft-outreach or call-prep next.

## Rules

- Every claim carries a source or is marked "not confirmed". Never fill a gap with a guess.
- Use public information only. Do not guess personal emails, phone numbers, or home details, and do not scrape private profiles.
- Do not present revenue, headcount, or tech stack as fact unless a source states it. Give ranges and say where they come from.
- Do not send anything. This skill produces a brief, nothing else.
- Do not promise that a prospect will buy or reply.

## Check before you answer

- Is the company the right one (domain, location, line of business)?
- Are the dates on signals real and recent?
- Does each angle trace to something you found?
- Did you list what you could not find?
