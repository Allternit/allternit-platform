---
name: user-research-synthesis
description: "Synthesize interview notes, survey results, support tickets and feedback into themes, insights and opportunities. Use when the user says synthesize this research, what did users say, find patterns in these interviews, analyze survey responses, or build a persona."
---

# User research synthesis

Turn raw research into findings a team can act on, with every finding traceable to evidence.

## Inputs

Required:
- The research material: interview notes or transcripts, survey data, tickets, reviews, or feedback exports.
- The question the research was meant to answer.

Helpful, ask once and move on if they have none:
- Who was studied (segments, roles, how they were recruited) and how many.
- Earlier research on the same topic.
- The decision this feeds.

Check connected apps (docs, transcripts, support, feedback tools) for material before asking the user to paste it.

## Steps

1. **Inventory the sources.** List each source, its type and its sample size. Note bias: who is missing, how people were chosen, leading questions.
2. **Extract observations.** Pull what people did, said and struggled with, one observation per line, each tagged with its source. Keep verbatim quotes only when they appear in the material.
3. **Group into themes.** Cluster observations. Name each theme as a finding ("Admins cannot tell which reports are stale"), not a topic ("Reports").
4. **Count honestly.** For each theme give how many sources support it out of how many. For qualitative samples, give counts, not percentages.
5. **Triangulate.** Check themes against other sources (interviews vs tickets vs usage data). Where sources disagree, report the disagreement and do not average it away.
6. **Find opportunities.** For each strong theme, state the unmet need and what it would be worth solving. Rank by evidence strength and likely impact; say what the ranking rests on.
7. **Build personas only if asked.** Base every trait on observed evidence and mark the evidence. Do not add invented demographics or names beyond a label.
8. **List open questions.** What the research cannot answer and what to run next.

## Output format

```
# Research synthesis: [topic]
## Overview (question, sources, sample, method, limits)
## Key findings (per theme: statement / support n of N / evidence / quotes)
## Segments or personas (only if evidence supports them)
## Opportunity areas (ranked, with rationale)
## Recommendations
## Open questions and gaps
```

## Rules

- Never invent or polish quotes. Quote exactly or paraphrase and say it is a paraphrase.
- Never invent counts, percentages or participants. Mark anything unconfirmed.
- Keep participant identities out of the output unless the user says it is fine. Use role labels.
- A theme from one person is an anecdote; label it so.
- Do not post findings to a tracker or send them to anyone. They are a draft for the user.
