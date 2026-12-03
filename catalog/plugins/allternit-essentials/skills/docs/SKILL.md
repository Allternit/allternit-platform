---
name: docs
description: "Write a structured working document: a spec, SOP, runbook, policy, proposal, how-to guide, README, brief or report with a defined layout. Use when the document has sections, steps or requirements that others will follow or sign off. For a free-form first draft use write; for feedback use review."
version: 0.1.0
---

# Docs

Produce a structured document that a reader can follow without asking the
author questions.

## Pick the type and get the facts

Identify the document type, then ask for what is missing in one message.

| Type | Needs |
|---|---|
| Spec | Problem, users, requirements, out of scope, open questions |
| SOP / runbook | Trigger, who does it, tools, ordered steps, what to check, who to call |
| Policy | Purpose, scope, rules, exceptions, owner, review date |
| Proposal | Situation, options, recommendation, cost, risks, next steps |
| How-to / README | Audience, prerequisites, steps, expected result, troubleshooting |
| Report | Question, method, findings, conclusion, appendix |

Also confirm: who reads it, who approves it, where it will live, and any
existing template or style to follow. If a template exists, use it.

## Structure

1. Title, owner, version and date at the top.
2. A short summary: what this document is for and the one-line outcome.
3. Sections in the order the reader needs them, with numbered headings for
   anything people will refer to.
4. Steps are numbered, one action each, starting with a verb. State the
   expected result of a step when a person could get it wrong.
5. Requirements are written so they can be tested: "must", "should", and a
   measurable condition.
6. Define terms the first time. Link to related documents instead of copying them.
7. End with open questions, owners and a review date.

## Writing rules

- Plain words, short sentences, present tense, same name for the same thing.
- Use tables for comparisons and lists for sequences. Avoid long paragraphs
  in procedures.
- Include real values (paths, limits, names, URLs). Where you do not know
  one, write [confirm: ...] and list it under open questions.
- Never invent policies, limits, approvals or contact details.

## Regulated content

If the document covers legal, financial, HR, security or safety matters,
add: "Draft for review. This is not legal, financial, HR or security advice,"
and list which statements need expert or owner sign-off.

## Quality checks

- Could a new person follow the steps unaided and get the stated result?
- Does every requirement have a way to verify it?
- Are the owner, version and date present?
- Are all [confirm] items listed in one place?

## File types and tools

- Makes: .docx, .md, .html and PDF. Reads: .docx, .md, .txt, PDF and connected docs the person shares.
- Use the connected file tools to create or edit the file in place and save it. Keep the person's template and styles when one is supplied.
- If no tool can write .docx in this session, deliver Markdown or HTML and say so. Do not claim a Word file exists when it does not.

## Edge cases

- No audience named: ask who will use the document and what they will do with it.
- A source document conflicts with the request: follow the request, and list the conflict.
- An existing document to update: keep structure and numbering, change only what was asked, and list the changes.
- Missing facts (owners, dates, prices): leave [confirm owner] markers and collect them in a list at the end.
- A procedure or SOP: have the steps numbered, one action each, with who does it and what done looks like.
- Very long document: give an outline first and get a go-ahead before you write all sections.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not add sections for the sake of a template if they would be empty.
- Do not mix instructions with background; keep background in its own section.
- Do not mark a document final. The owner approves it.
