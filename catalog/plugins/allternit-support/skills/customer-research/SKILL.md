---
name: customer-research
description: "Research a customer question across connected apps, docs, past tickets and the web, then answer with sources and a confidence level. Use when the user asks what we know about X, how a feature works, whether we support something, or needs a verified answer before replying."
---

# Customer research

Find a reliable answer to a question that came from a customer, show where it came from, and say how sure you are.

## Inputs

Required:
- The question, and the customer or account it relates to if any.

Helpful, ask once and move on if unknown:
- Product, plan or version the customer uses.
- Where to look first: a docs site, a help center, a tracker, a folder.
- Whether the answer will be shown to the customer, which raises the bar for confidence.

## Steps

1. **Restate the question** in one line, including what would count as an answer. Split it if it is really two questions.
2. **Plan the search.** List the places you can reach: connected help desk, docs and notes, chat history, mail, issue tracker, shared files, then the public web. Use the user's own sources before the web.
3. **Search in order of trust.**
   - First: official docs, policies, release notes, the product itself.
   - Then: past tickets and resolved threads, internal docs, notes.
   - Then: chat and mail threads (treat as hints, not facts).
   - Then: public web, such as vendor docs and standards.
   - Last: inference. Label it as inference.
4. **Compare sources.** If they disagree, prefer the newer and more official one, and show the conflict instead of hiding it.
5. **Rate confidence.**
   - High: an official source, current, directly on point.
   - Medium: a good source that is old, indirect, or only one source.
   - Low: inference, or sources that conflict.
   - Unable to determine: say so and name who could answer.
6. **Decide who verifies.** Anything about security, legal terms, pricing, contracts, data handling or a committed date needs a human owner to confirm before it goes to a customer.

## Output format

```
## Research: [question]
Answer: [direct answer first, one or two sentences]
Confidence: [High / Medium / Low / Unable to determine]
### Evidence
Each point with its source (title or link) and date
### Caveats and conflicts
### Gaps
What I could not find or access
### Suggested next step
Who to ask, what to verify, or offer a reply draft (response-drafting)
```

## Rules

- Quote and cite. Do not present a guess as a fact, and do not invent a source, quote, version or date.
- If a source needs a sign-in that is not connected, say so and name what you could not read.
- Do not state company policy unless a real source shows it. Ask for it.
- Do not copy customer personal data into the answer beyond what the question needs.
- Anything for a customer is a draft the user sends. Legal, safety, security and billing-dispute questions go to a human to verify.
- If the same answer keeps coming up, offer to turn it into an article with knowledge-management.
