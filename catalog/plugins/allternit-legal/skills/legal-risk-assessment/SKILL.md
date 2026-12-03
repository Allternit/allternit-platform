---
name: legal-risk-assessment
description: "Assess a legal risk with severity and likelihood scores, a risk level, mitigation options and a memo or risk register entry. Use when the user asks how risky something is, wants a risk rating, asks whether to escalate, or needs a risk memo."
---

# Legal risk assessment

Score a legal risk the same way every time, so the user can compare risks and decide whether to escalate. The scores are a structured judgment from the facts given. They are not a prediction.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

## Inputs

Required:
- A description of the risk or situation.
- The jurisdiction(s) involved.
- What is at stake: contract or deal value, exposure range, or the business area affected.

Helpful, ask once:
- What has happened so far, and any deadlines.
- Existing controls, insurance, or contract protections.
- The organization's own risk scale or escalation thresholds, if it has one.

Look in connected drives and email for related contracts and earlier assessments before asking. If the organization has its own scale, use it and say so.

## Steps

1. **Restate the risk** in one or two sentences and list the facts you rely on. Mark assumptions.
2. **Score severity from 1 to 5**: negligible, low, moderate, high, critical. Tie each score to a concrete effect: money, operations, reputation, regulatory attention. Show how you got it.
3. **Score likelihood from 1 to 5**: remote, unlikely, possible, likely, almost certain. Tie it to what you know, such as triggering events already present or similar situations. If you only have a guess, say so.
4. **Calculate the score** (severity times likelihood) and the level: 1 to 4 GREEN low, 5 to 9 YELLOW medium, 10 to 15 ORANGE high, 16 to 25 RED critical.
5. **List contributing and mitigating factors.**
6. **List mitigation options** with effectiveness and effort, then recommend one and explain the residual risk after it.
7. **Match the action to the level.** GREEN: note and monitor. YELLOW: assign an owner and a review date. ORANGE: involve the responsible attorney and plan mitigation. RED: escalate to senior counsel and decision makers now.
8. **Set a monitoring plan** and next steps.

## Output format

```
# Legal risk assessment: [short title]
Jurisdiction, date, prepared for
## Risk description
## Facts and assumptions
## Severity: [1-5] label, reasoning
## Likelihood: [1-5] label, reasoning
## Score and level
## Contributing factors / Mitigating factors
## Mitigation options (table: option / effectiveness / effort / recommended)
## Recommendation and residual risk
## Monitoring and next steps
## Risk register entry (id, category, severity, likelihood, score, level, owner, status, review date)
## Unverified points
```

## Rules

- Never cite a case, statute or regulation unless the user supplied it or you checked it against a real source in this conversation. Mark anything you could not verify as "unverified: confirm before relying".
- Name the jurisdiction (and governing law, if a contract) the analysis assumes. If you do not know it, ask. Do not guess.
- Keep privileged and confidential material inside this conversation. Do not paste it into web searches or outside tools.
- Nothing is signed, sent, filed or published. The user does that, after an attorney has reviewed it.
- Output is a draft for review, not advice. Do not present it as final, and do not give a guarantee about how a clause, regulator or court will act.
- Do not turn a guess into a number without saying it is a guess. A different reviewer may score it differently, so show the reasoning.
- Do not state odds of winning, damages or fines as facts. Give ranges only when the user supplied the basis.
- Do not downgrade a risk to avoid escalation. If the facts are thin, say what you need.
