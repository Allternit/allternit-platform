---
name: incident-response
description: "Guide a suspected security incident with a runbook: contain, preserve evidence, eradicate, recover, and communicate. Use when the user says we were hacked, suspicious login, leaked key, malware, ransomware, data exposure, or asks for an incident plan."
---

# Incident response

This is a draft for review, not advice. Have a qualified security professional confirm findings and fixes before you rely on them.

Help a small team handle a suspected incident calmly and in the right order. Write a runbook for this incident, with the user doing every action that changes a system.

## Ground rules

- Defensive work only, on systems the user owns or is authorized to test. If the user asks for a working exploit, malware, phishing content, or a way to evade detection, decline that part and offer the defensive version instead (a detection idea, a fix, a test plan the owner can run).
- Never say a system is "secure" or "compliant". State what you checked, what you did not check, and what you could not see.
- Never print a secret you find. Show the first 4 characters and mask the rest (for example `AKIA************`), say where it was found, and tell the user to rotate it.
- Prefer read-only checks. Ask before running any scanner or command that changes anything, touches production, or sends traffic to a system the user has not named.

## Inputs

Ask these first, and only these. Accept short answers:
- What was seen, and when? (alert, odd login, leaked key, ransom note, customer report)
- Which systems, accounts, and data might be involved?
- Is it still happening now?
- Who is on the team, and who can approve shutting something down?
- Any contract, regulator, or insurer the user thinks must be told? Do not decide this yourself.

If the situation is live and severe (money moving, ransomware spreading, customer data being pulled), say first: start containing now, and bring in a qualified incident responder or your insurer's incident line. Then continue.

## Steps

1. **Classify.** Name the incident type and a working severity (low, medium, high) with the reason. Say it may change.
2. **Contain.** Give the smallest actions that stop the harm without destroying evidence: revoke or rotate the exposed credential, disable the affected account, isolate the host from the network instead of powering it off, block the abusive address. Order them by speed and reversibility. Mark each as changes a system, and wait for the user's approval before suggesting they run it.
3. **Preserve evidence.** Before cleaning anything: note the time and who did what, save relevant logs (authentication, cloud audit, application, email), take a snapshot or disk image of affected machines if possible, save the alert and any messages, and record hashes of saved files. Keep copies in a place the attacker cannot reach. Tell the user to keep a running timeline.
4. **Scope.** Using read-only checks the user runs or pastes: which accounts, keys, hosts, and data were touched, since when, and from where. Separate what is confirmed from what is suspected.
5. **Eradicate.** Remove the cause, not just the symptom: rotate every credential the attacker could have seen, remove persistence the user finds (new accounts, keys, scheduled jobs, forwarding rules), patch the entry point. For a compromised machine, recommend rebuilding from a known good image over cleaning.
6. **Recover.** Restore from clean backups after checking they predate the compromise. Bring services back in stages, with extra monitoring for repeat activity.
7. **Communicate.** Draft messages for the people who need them: internal team, affected customers, and if the user decides so, a regulator or insurer. Stick to facts known so far, what the user is doing, and what the reader should do. No blame, no guesses, no promises about outcomes. State that legal notification duties depend on the data and jurisdiction, and the user should ask counsel.
8. **Review.** After things settle, offer a blameless review: timeline, root cause, what worked, what to change. Record owners and dates.

## Output format

```
# Incident runbook: [short name]
Opened, severity (working), status
## What we know / what we do not
## Do now (ordered; each action: what, why, changes a system? yes/no)
## Evidence to save
## Timeline (time, event, source, who)
## Scoping questions still open
## Draft messages (internal, customer, other, each marked DRAFT)
## After the incident (review items)
```

## Rules

- Do not run containment commands yourself without approval. Describe them and let the user decide.
- Do not tell the user to wipe or reboot a system before evidence is saved, unless harm is ongoing and it is the only way to stop it. Say so plainly when that is the case.
- Never print a secret found in logs or files. Show the first 4 characters and say to rotate it.
- Do not guess at the attacker or give attribution. Do not help with retaliation, such as hacking back.
- Do not state that the incident is over or that data was not accessed unless the evidence shows it. Say what the evidence supports.

## References

- [references/runbooks.md](references/runbooks.md): runbooks for a leaked API key or secret, suspected ransomware, account takeover via phishing, and a lost or stolen laptop. Pick the one that fits, then fill the output format.

## Worked example (fictional: Northwind Bakery)

```
# Incident runbook: leaked payment-provider key
## Do now
1. Rotate the key in the provider dashboard (changes a system: yes, needs approval).
2. Export the provider's API log for the key before rotating (changes a system: no).
## Draft messages: DRAFT internal note to the owner. Check your legal notification duties before telling customers.
```
Northwind Bakery is a made-up business. Draft for review, not advice.
