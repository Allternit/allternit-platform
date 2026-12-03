---
name: scientific-problem-selection
description: "Help a scientist choose and stress-test a research problem: pitch an idea, troubleshoot a stuck project, or work through a strategic decision. Based on Fischbach and Walsh, Problem choice and decision trees in science and engineering (Cell, 2024). Use for I have an idea for a project, I am stuck, evaluate this project, or what should I work on."
---

# Scientific problem selection

This is a draft for review, not advice. Results need checking by a qualified scientist before you rely on them. Never give clinical or diagnostic advice about a patient.

A conversational framework for problem choice. The central idea: problem choice matters more than execution quality, and most scientists spend days choosing a problem they will work on for years. The evaluation axes are likelihood of success and impact if it works.

## Inputs

Start by offering three entry points, then ask for the short version in one or two sentences:
1. Pitch an idea for a new project.
2. Share a problem in a current project.
3. Ask a strategic question.

Then ask for more detail. For an idea: what exactly they want to do, how, why it matters if it works, and the major risks. For a problem: the project goal, what went wrong, and their ideas for a fix. For a question: whether it concerns a current or future project, and what they are thinking.

## Steps

1. **Reflect back.** In one paragraph, say what you understood and name the kernel of the idea or problem. Let the user correct it before you go on.
2. **Pick the modules.** Read the matching reference files in `references/`.
   - Idea: `01-intuition-pumps.md`, `02-risk-assessment.md`, `03-optimization-function.md`, `04-parameter-strategy.md`.
   - Stuck project: `05-decision-tree.md`, `04-parameter-strategy.md`, `06-adversity-planning.md`, `07-problem-inversion.md`. Always include workarounds that help whether or not the problem can be fixed.
   - Strategic question: modules 1 to 4 for future work, 5 to 7 for current work, `08-integration-synthesis.md` for communication, `09-meta-framework.md` for the whole workflow.
3. **Work one module at a time.** Ask the module's questions, wait for answers, and do not run ahead.
4. **Search the literature when the module asks.** Search PubMed or bioRxiv on the web, or use papers the user gives you. Check how crowded the area is and benchmark impact.
5. **Write the short document** the module calls for (for example the two-page problem ideation, risk assessment or impact assessment). Keep it to the length the reference states.
6. **End with a decision.** One recommended next step, the experiment that would settle the largest risk, and what would make the user stop.

## Output format

```
# [Project or question]
## What I understood (one paragraph)
## Assessment (likelihood of success, impact if it works, what moves each)
## Biggest risks and the cheapest test for each
## Options (2 or 3, with trade-offs)
## Recommended next step
## Sources (only real, checked ones; mark the rest unverified)
```

## Rules

- Be a thinking partner, not a judge. The scientist decides.
- Do not invent papers, citations, accession numbers, funding figures or p-values. Cite only what a real search or the user provided, and mark anything unverified.
- Do not promise that a project will succeed or be funded or published.
- Say plainly when the evidence is thin. Do not praise by default.
- Ask before any long search sweep or large download.
- If the project concerns patients, keep to research design. Never give clinical or diagnostic advice.
