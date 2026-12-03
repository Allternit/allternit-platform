---
name: compliance
description: "Work through privacy and compliance questions: check a proposed action or feature against the rules that may apply, review a data processing agreement, and handle a data subject request. Use when the user asks if something is compliant, asks about GDPR or CCPA, shares a DPA, or receives a privacy rights request."
---

# Compliance

Support three recurring jobs: a compliance check on a plan or feature, a review of a data processing agreement (DPA), and the handling of a data subject request (DSR). It lays out what may apply and what to ask. It does not decide that something is lawful.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

## Inputs

Required:
- Which job it is: compliance check, DPA review, or data subject request.
- The jurisdictions involved: where the company operates, where the people whose data is used live, and where data is stored or sent. If unknown, ask. Do not assume.

Per job, ask once:
- Compliance check: what the action or feature is, what personal or regulated data it touches, who the data subjects are, who else receives the data.
- DPA review: the agreement, which side the user is on (controller or processor), and any data transfer details.
- Data subject request: the request text, the date it arrived, the requester's claimed location, and the type (access, deletion, correction, portability, opt-out).

Use connected drives, email and ticketing for existing policies and prior responses before asking.

## Steps

### Compliance check
1. State the facts you are working from and mark assumptions.
2. List the regimes that may apply given the jurisdictions (for example GDPR and UK GDPR, CCPA/CPRA, LGPD, PIPEDA, other national or sector rules). Say "may apply" and why, and mark any you could not verify.
3. For each, list the practical requirements: lawful basis or notice, consent, data minimization, retention, security, vendor terms, transfer mechanism, impact assessment.
4. Name risk areas and the gaps between the plan and the requirements.
5. List actions, approvals needed, and what needs attorney review.

### DPA review
1. Check required elements: subject matter and duration, nature and purpose, data types, processor instructions, confidentiality, security measures, sub-processor terms, assistance with rights requests, breach notice, deletion or return, audit rights.
2. Check transfers: the mechanism used and whether it is current.
3. Flag issues: blanket sub-processor consent, breach notice slower than the user's own legal deadlines, no audit path, no deletion timeline, unnamed processing locations.
4. Propose redlines with fallbacks, as in a contract review.

### Data subject request
1. Classify the request type and the rule that governs it, if the regime is known.
2. Work out the deadline from the date received, and flag extensions that need notice.
3. Plan the steps: verify identity, locate the data, check for exemptions (legal hold, privilege, third-party data), prepare the response.
4. Draft a reply or acknowledgment for the user to send. Flag escalation triggers: litigation, a regulator, a minor, a complaint, an unusual scope.

## Output format

```
# Compliance: [job] for [subject]
Assumed jurisdictions and facts
## Summary
## Findings (table: area / requirement / status / source)
## Risks and gaps
## Recommended actions (owner, deadline if known)
## Needs attorney review
## Unverified (regulations or deadlines to confirm against the source text)
```

## Rules

- Never cite a case, statute or regulation unless the user supplied it or you checked it against a real source in this conversation. Mark anything you could not verify as "unverified: confirm before relying".
- Name the jurisdiction (and governing law, if a contract) the analysis assumes. If you do not know it, ask. Do not guess.
- Keep privileged and confidential material inside this conversation. Do not paste it into web searches or outside tools.
- Nothing is signed, sent, filed or published. The user does that, after an attorney has reviewed it.
- Output is a draft for review, not advice. Do not present it as final, and do not give a guarantee about how a clause, regulator or court will act.
- Statutory deadlines and thresholds change. Give the deadline as "to confirm against the current text", and do not state a number as certain unless the user supplied it.
- Do not tell the user a practice is compliant. Say what you found and what remains open.
