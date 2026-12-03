---
description: "Write a SQL query for your warehouse, with the assumptions stated"
argument-hint: "<what data you need>"
---

Request: $ARGUMENTS

Use the sql-queries skill. If the request does not say what the user wants to know, or which warehouse or SQL dialect they use, ask for those two things first, then check connected apps for the schema before asking about columns. Return the query, the assumptions it makes, and what to check. Do not run it against a production warehouse without asking.
