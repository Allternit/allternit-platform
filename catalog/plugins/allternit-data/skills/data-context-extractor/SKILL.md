---
name: data-context-extractor
description: "Capture how a company's data really works (tables, entities, metric definitions, filters, gotchas) and write it into a reusable data guide for Gizzi. Use when the user wants to set up data analysis for their warehouse, document their tables and metrics, or add a new domain to a guide that already exists."
---

# Data context extractor

Turn what the analysts know but never wrote down into a skill folder that Gizzi can load later. It works in two modes: create a new guide, or add to one that exists. The guide is only as good as the answers, so this skill asks short questions and writes down exactly what it hears.

## Inputs

Required:
- Which warehouse or database they use (BigQuery, Snowflake, PostgreSQL or Redshift, Databricks, other).
- For iteration: the existing guide (folder or zip) and the domain to extend.

Helpful, ask once and move on if they do not know:
- The 3 to 5 tables analysts query most.
- The people or team who own the data.
- Queries that recently returned wrong results.

If a warehouse is connected, list its schemas and read the key tables' columns yourself before asking anything. Check connected apps before asking the user to describe the schema.

## Steps: create a new guide

1. **Discover the schema.** Identify the warehouse, list datasets or schemas, ask which 3 to 5 tables matter most, then read their columns and types. Sample queries for the first look:

   ```sql
   -- BigQuery
   SELECT schema_name FROM INFORMATION_SCHEMA.SCHEMATA;
   SELECT table_name FROM `project.dataset.INFORMATION_SCHEMA.TABLES`;
   -- Snowflake
   SHOW SCHEMAS IN DATABASE my_database;
   SHOW TABLES IN SCHEMA my_schema;
   ```

2. **Ask the core questions, one or two at a time**, in conversation:
   - **Entities.** "When people here say user or customer, what exactly do they mean? Are there types? How do they relate (1:1, 1:many)? Which IDs link them?"
   - **Identifiers.** "What is the main identifier for a customer? Are there several IDs for one entity, or legacy IDs?"
   - **Metrics.** "What are the 2 or 3 numbers people ask about most? What is the exact formula, source table and period convention?"
   - **Hygiene.** "What must always be filtered out? Test data, internal users, fraud, deleted rows. Which flag columns or values?"
   - **Gotchas.** "What mistakes do new analysts make here? Timezones, null quirks, current-state vs history tables, confusing column names."
3. **Write the guide** in this layout:

   ```
   [company]-data-analyst/
   ├── SKILL.md              (overview, entity disambiguation, terminology, standard filters, navigation)
   └── references/
       ├── entities.md
       ├── metrics.md
       └── tables/[domain].md
   ```

   Use `references/skill-template.md` for the main file, `references/domain-template.md` for domain files, `references/sql-dialects.md` for the dialect notes, and `references/example-output.md` as a finished example. `scripts/package_data_skill.py` zips the folder.
4. **Check it** against the checklist below, then package it and show the user a summary of what was captured and what is still blank.

## Steps: improve an existing guide

1. Read its SKILL.md and references to see what is already covered.
2. Ask which domain is missing, or which queries fail or give wrong results.
3. Explore the relevant tables, then ask domain questions: which tables, which metrics, which special filters.
4. Write `references/[domain].md` from the domain template, add it to the navigation section of SKILL.md, and repackage.

## What each reference file holds

- **Table:** full path, what it contains and when to use it, primary key, refresh frequency, key columns (name, type, meaning, notes), joins, 2 or 3 sample queries.
- **Metric:** name, plain-English definition, exact formula with columns, source tables, caveats and exclusions.
- **Entity:** name, business meaning, primary table, ID fields, relationships, standard filters.

## Quality checks

- Frontmatter has a name and a description that says when to use the guide.
- Entity disambiguation is clear and the terminology is defined.
- Standard filters and exclusions are written down.
- Each domain has at least 2 or 3 sample queries, run against the warehouse or marked as untested.
- SQL uses the right dialect.
- Every statement came from the schema or from an answer. Open questions are listed, not guessed.

## Output format

```
Guide: [name], mode: new / updated
Warehouse: [type]
Captured: [entities, metrics, tables, filters, gotchas, with counts]
Still unknown: [questions nobody answered]
Files: [folder or zip path]
```

## Rules

- Never invent table names, column names, formulas or definitions. If an answer is missing, write "unknown, ask [owner]" in the guide.
- Quote the user's definitions exactly and state which sample queries you ran.
- Never run write or DDL statements against the user's database without asking. Schema and sample reads only.
- Ask before running expensive queries on a production warehouse. Row counts and 10-row samples are enough for documentation.
- Do not copy credentials, connection strings or personal data into the guide.
- The guide records what people said and what the schema shows. It does not certify that the definitions are correct. Say so in its header.
- Package and hand over the guide. Do not install or publish it anywhere without being asked.
