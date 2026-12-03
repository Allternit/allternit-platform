---
name: data-exploration
description: "Profile a dataset or table to learn its shape, quality and patterns before analysis. Use when the user shares a new file or table, asks what is in it, wants null, outlier or duplicate checks, or needs to pick which columns and segments are worth analyzing."
---

# Data exploration

Learn what the data is before anyone draws a conclusion from it. The output is a short profile the user can trust and a list of things to check, not a pile of statistics.

## Inputs

Required:
- The data: an uploaded file (CSV, Excel, JSON, Parquet), a pasted sample, or a table in a connected warehouse.

Helpful, ask once and move on if they have none:
- What the data is meant to represent and where it came from.
- The question they hope to answer with it.
- Columns or tables they already know are messy.

If a warehouse is connected, list the tables and read the schema before asking. For a file, read it first and ask only what the file cannot tell you.

## Steps

1. **Understand the structure.**
   - Row and column counts, the grain (one row per what), the key and whether it is unique.
   - How far back the data goes and when it was last updated.
   - Classify each column: identifier, dimension, metric, temporal, text, boolean, structural (JSON or arrays).
2. **Profile each column.**
   - All columns: null count and rate, distinct count, cardinality ratio, top 5 to 10 values with counts, a few of the rarest values.
   - Numeric: min, max, mean, median, standard deviation, p1, p5, p25, p75, p95, p99, zero count, negative count where unexpected.
   - Text: length range, empty strings, format patterns, case mix, stray whitespace.
   - Dates: min and max, nulls, future dates, volume by month or week, gaps.
   - Boolean: true, false and null counts.
3. **Look for relationships.** Join-key candidates, natural hierarchies (country, state, city), numeric columns that move together, derived columns, and redundant columns.
4. **Rate quality.**
   - Completeness per column: complete (over 99% filled), mostly (95 to 99%), incomplete (80 to 95%), sparse (under 80%).
   - Consistency: the same value written several ways ("US", "USA", "United States"), numbers stored as text, mixed date formats, orphaned foreign keys, rule violations (negative quantities, end before start, percentages over 100), status and timestamp that disagree.
   - Accuracy red flags: placeholder values (0, -1, 999999, "N/A", "test"), one default value with a suspicious share, impossible values, round-number bias.
   - Timeliness: last update, expected refresh, gaps in the series.
5. **Find patterns.**
   - Distribution shape: normal, right-skewed, left-skewed, bimodal, power law, uniform.
   - Over time: trend, seasonality, weekday effects, holidays, change points, one-off anomalies.
   - Segments: columns with 3 to 20 distinct values where the metric behaves differently.
   - Correlation: flag pairs with |r| above 0.7 and say plainly that correlation is not cause.
6. **Recommend next steps.** Which columns are safe to use, which need cleaning first, which questions the data can answer, and which it cannot.

For a large table, profile a sample or use aggregate queries, and say which. Do not pull a full table into memory without asking.

## Output format

```
# Data profile: [name]
Source, rows, columns, grain, date range, as-of date

## Summary (3 to 5 lines: what this data is, how trustworthy it looks)
## Columns (table: name, type class, null %, distinct, notes)
## Quality issues (ranked by impact; each with count and example)
## Patterns found (distributions, time, segments, correlations)
## Suggested checks (what to confirm with the data owner)
## Good next questions (3 to 5 the data can answer)
```

When the user wants it documented for a team, add a table card: description, grain, key, row count and date, update frequency, key columns with example values, joins, known issues.

Useful schema queries (PostgreSQL; adapt for other warehouses):

```sql
SELECT table_name, table_type FROM information_schema.tables WHERE table_schema = 'public' ORDER BY table_name;
SELECT column_name, data_type, is_nullable FROM information_schema.columns WHERE table_name = 'my_table' ORDER BY ordinal_position;
```

In an unfamiliar warehouse, start with the tables that dashboards read and trace upstream through staging to raw, noting where data is filtered, enriched or aggregated.

## Rules

- Never invent values, distributions or counts. Every number comes from the data you read or the query you ran, and you say which.
- State the assumptions and the queries or code you used, and whether you profiled all rows or a sample.
- Flag small samples, and any column too sparse to support a conclusion.
- Say that a correlation is not evidence of cause.
- Do not delete, edit or "fix" the user's data. Propose cleaning steps and wait for approval. Never run write or DDL statements against a database without asking.
- Ask before running heavy scans on a production warehouse. Sample or add a date filter first.
- Treat personal data with care: do not print full rows of names, emails or IDs when counts and masked examples will do.
- Mark anything you could not confirm.
