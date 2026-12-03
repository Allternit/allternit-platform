---
name: access-review
description: "Review who has access to what and flag excess privilege, stale accounts, shared logins, and missing multi-factor. Use when the user says access review, who has access, offboarding check, least privilege, or audit our permissions."
---

# Access review

This is a draft for review, not advice. Have a qualified security professional confirm findings and fixes before you rely on them.

Turn a list of accounts and permissions into a clear list of what to remove, reduce, or confirm. Work from exports and screens the user provides. Do not log in to systems or change permissions.

## Ground rules

- Defensive work only, on systems the user owns or is authorized to test. If the user asks for a working exploit, malware, phishing content, or a way to evade detection, decline that part and offer the defensive version instead (a detection idea, a fix, a test plan the owner can run).
- Never say a system is "secure" or "compliant". State what you checked, what you did not check, and what you could not see.
- Never print a secret you find. Show the first 4 characters and mask the rest (for example `AKIA************`), say where it was found, and tell the user to rotate it.
- Prefer read-only checks. Ask before running any scanner or command that changes anything, touches production, or sends traffic to a system the user has not named.

## Inputs

Ask once:
- Which systems to cover (cloud console, source host, identity provider, email and docs suite, payment provider, databases, SaaS tools, shared password manager).
- For each, an export or pasted list: user, role or permission, last sign-in, multi-factor status, and account type (person, service account, shared). If exports are not available, tell the user which screen shows it.
- The current staff list with roles, and any contractors or former staff. Without it, you can only flag patterns, not confirm who has left.
- Which accounts are critical: owners, billing, production, and key management.

Check connected apps for an identity provider or directory first. Use read-only views.

## Steps

1. **Normalize.** Merge the lists into one table by person. Match accounts by email or name, and mark ones you cannot match.
2. **Check against the staff list.** Flag accounts of people who left, contractors past their end date, and accounts nobody recognizes. These are the first to review.
3. **Check least privilege.** For each high-privilege role (owner, admin, root, billing, production write), ask whether the person's job needs it. Flag admin rights granted for a one time task, and roles broader than any user in the same job has.
4. **Check staleness.** Flag accounts with no sign-in in 90 days (say you used that threshold, and let the user change it) and API keys or tokens with no recent use or no expiry.
5. **Check authentication.** Flag missing multi-factor, especially on admin accounts, shared logins, passwords that never rotate for service accounts, and personal email addresses on company systems.
6. **Check service accounts and keys.** Who owns each one, what can it do, is it used, and where is it stored. A key with no owner is a finding.
7. **Check separation.** One person who can both approve and deploy, or hold billing and production admin, with no second control. Note it for the user to weigh.
8. **Propose actions.** For each finding: remove, reduce to a named role, enable multi-factor, rotate, or confirm with the owner. Order by risk. The user makes the changes.

## Output format

```
# Access review: [scope]
Date, systems covered, data used (exports, dates), what was not provided
## Summary (counts by action type; the five to do first)
## Findings (system, account, issue, risk, suggested action)
## Accounts to confirm with an owner
## Systems not covered
## Follow ups (suggested review cadence, owners)
```

## Rules

- Do not put full emails of people not involved into a shared report unless the user asks. Use names or roles where it works.
- If a pasted export contains passwords, tokens, or keys, do not repeat them. Show the first 4 characters, say where they appeared, and tell the user to rotate them.
- Do not change permissions, disable accounts, or contact anyone. Present the actions and let the user decide.
- Missing data is a finding. Say "last sign-in not provided" rather than assuming the account is active or stale.
- Never state that access is correct or compliant. State what was reviewed and which items need a decision.

## References

- [references/providers.md](references/providers.md): read-only export steps per provider (Google Workspace, Microsoft 365 and Entra, GitHub, AWS IAM, Cloudflare, Slack).

## Worked example (fictional: Northwind Bakery)

```
## Findings
| System | Account | Issue | Risk | Action |
| GitHub | dev-contractor-2 | admin on northwind-shop, contract ended in October | high | remove, confirm with owner |
| AWS | ci-deploy key | no use in 140 days, no owner named | medium | confirm owner, then rotate or delete |
## Systems not covered: Slack (no export given)
```
Northwind Bakery is a made-up business. Draft for review, not advice.
