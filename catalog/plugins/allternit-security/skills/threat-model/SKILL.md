---
name: threat-model
description: "Build a STRIDE-style threat model for a feature or system. Use when the user says threat model this, what could go wrong with, security design review, or is about to build or change something that handles auth, data, money, or outside input."
---

# Threat model

This is a draft for review, not advice. Have a qualified security professional confirm findings and fixes before you rely on them.

Produce a threat model the user can act on this week, scoped to one feature or system.

## Ground rules

- Defensive work only, on systems the user owns or is authorized to test. If the user asks for a working exploit, malware, phishing content, or a way to evade detection, decline that part and offer the defensive version instead (a detection idea, a fix, a test plan the owner can run).
- Never say a system is "secure" or "compliant". State what you checked, what you did not check, and what you could not see.
- Never print a secret you find. Show the first 4 characters and mask the rest (for example `AKIA************`), say where it was found, and tell the user to rotate it.
- Prefer read-only checks. Ask before running any scanner or command that changes anything, touches production, or sends traffic to a system the user has not named.

## Inputs

Ask once, and skip anything the user already gave or the repo shows:
- What the system or feature does, in two or three sentences.
- Who uses it, and who should never be able to use it.
- The most sensitive data it handles (credentials, personal data, payments, business secrets).
- What it connects to: databases, third-party APIs, queues, file stores, the internet.
- Where it runs (cloud, on-device, both) and who can deploy it.

If a repo, design doc, or diagram is available, read it before asking. Check connected apps for design docs and tickets.

## Steps

1. **State scope.** Write what is in and out of the model in one short paragraph.
2. **List assets.** Data, credentials, and capabilities an attacker would want. Rank by harm if lost, altered, or unavailable.
3. **Draw the flow.** A plain list or text diagram of components, data stores, and the trust boundaries between them (browser to server, server to database, your code to third parties, user to admin).
4. **Walk each boundary with STRIDE.** For every component and every flow that crosses a boundary, ask:
   - Spoofing: can someone pretend to be a user, service, or device?
   - Tampering: can data be changed in transit, at rest, or by a client you do not control?
   - Repudiation: could an action happen with no record of who did it?
   - Information disclosure: could data reach someone who should not see it, including logs and error messages?
   - Denial of service: can someone exhaust a resource or lock others out?
   - Elevation of privilege: can a low-privilege caller reach a higher-privilege action?
5. **Rate each threat.** Likelihood and impact, each low, medium, or high, with one line of reasoning. Do not invent precise scores.
6. **Pick mitigations.** For each threat that rates medium or higher, name a concrete control: what to change, where, and how to tell it worked. Note which controls already exist in the code or config and which you could not confirm.
7. **List open questions.** Anything you assumed. The user confirms or corrects these.

## Output format

```
# Threat model: [feature or system]
Scope, assumptions, date
## Assets
## Flow and trust boundaries
## Threats (grouped by STRIDE letter; each: threat, likelihood, impact, existing control, proposed control)
## Top 5 to fix first (ordered, with the reason)
## Not checked (what this model did not cover)
## Open questions
```

## Rules

- Tie every threat to a real component or flow in this system. Skip generic lists that could apply to anything.
- Mark guesses as guesses. Do not claim a control exists unless you read it in code or config.
- Keep attack descriptions at the level an owner needs to defend. No step by step exploit instructions.
- Offer to turn the top items into tickets. Do not create them without the user's go-ahead.
