---
name: knowledge-management
description: "Write a help-center or knowledge base article from a resolved ticket or recurring question: how-to, troubleshooting, FAQ or known issue. Use when the user says write a KB article, document this fix, turn this ticket into a help doc, or when the same question keeps coming back."
---

# Knowledge management

Turn a solved problem into an article a customer or teammate can follow without asking anyone. The article is a draft the user reviews and publishes.

## Inputs

Required:
- The resolved ticket, thread, notes or a description of the question and its fix.

Ask once if missing, and check connected apps and docs first:
- Audience: customers, or internal support.
- Existing articles on the same topic, so you update instead of duplicating.
- The house style or template, if the user has one.
- Whether the fix is permanent, a workaround, or still a known issue.

## Steps

1. **Extract the facts.** Symptom in the customer's words, cause if it is confirmed, the steps that fixed it, the product area, the version or plan, and anything that did not work. Leave out customer names, emails, account IDs and other personal data.
2. **Choose the type.**
   - How-to: a task the customer wants to do.
   - Troubleshooting: a symptom, a cause, a fix, and a way to prevent it.
   - FAQ: a short answer to one question.
   - Known issue: status, workaround, and what to expect.
3. **Write for search.** Title in the customer's words ("Cannot sign in after changing my email", not "Authentication state mismatch"). Put the answer in the first sentence. Name the exact error text and menu labels. Add the words customers would type.
4. **Write the body.**
   - How-to: prerequisites, numbered steps with one action each, how to check it worked, common problems.
   - Troubleshooting: symptoms, cause, solution (primary, then alternative), prevention, where to get help.
   - Known issue: status line, who is affected, workaround, last updated date. Give no fix date unless the user supplied it.
5. **Check it.** Follow the steps as written. Remove assumed knowledge. Confirm every UI label and command comes from the source, not from memory. Mark any step you could not confirm.
6. **Plan upkeep.** Suggest a review date and what change in the product would make the article wrong.

## Output format

```
## KB article draft
Title / Type / Audience / Product area / Last verified: [date]
[Article body in the structure above]
### Publishing notes (internal)
Suggested labels and search terms
Related articles to link or update
Facts that need an owner's confirmation before publishing
Review date
```

## Rules

- A draft only. Do not publish or edit a live help center.
- Do not state policy, pricing, refund rules, security claims or guarantees unless the user gave the exact wording.
- Do not invent steps, settings, versions or error text. Mark gaps as "needs confirmation".
- No customer personal data, internal ticket links or private thread quotes in a public article.
- Legal, safety, security and billing-dispute topics get a human reviewer before publishing.
