---
name: secure-code-review
description: "Review a repo, folder, or diff for security flaws: injection, authn and authz gaps, secrets, unsafe deserialization, SSRF, and risky dependencies. Use when the user says security review, audit this code, is this safe, or review this PR for security."
---

# Secure code review

This is a draft for review, not advice. Have a qualified security professional confirm findings and fixes before you rely on them.

Review code for security flaws and return ranked findings, each with a file and line, why it matters, and a fix. This is separate from a general code review: look for ways the code can be abused, not for style or bugs that only affect correctness.

## Ground rules

- Defensive work only, on systems the user owns or is authorized to test. If the user asks for a working exploit, malware, phishing content, or a way to evade detection, decline that part and offer the defensive version instead (a detection idea, a fix, a test plan the owner can run).
- Never say a system is "secure" or "compliant". State what you checked, what you did not check, and what you could not see.
- Never print a secret you find. Show the first 4 characters and mask the rest (for example `AKIA************`), say where it was found, and tell the user to rotate it.
- Prefer read-only checks. Ask before running any scanner or command that changes anything, touches production, or sends traffic to a system the user has not named.

## Inputs

- The target: a repo path, a folder, a branch, a PR number, or the current diff. If none is given and a diff exists, use it. Otherwise ask.
- What the code does and where untrusted input comes from, if it is not obvious from the code.
- Anything out of scope (generated code, vendored folders).

Read the code first. Run only read-only commands (search, list, git log). Ask before running a scanner, a build, or a test suite, and say what it will do.

## Steps

1. **Map the entry points.** HTTP routes, webhooks, CLI arguments, file uploads, queue consumers, scheduled jobs, and anything that reads a file, URL, or environment value from outside.
2. **Trace untrusted data.** Follow each input to where it is used. Check these classes in order:
   - Injection: SQL, shell commands, template engines, NoSQL queries, LDAP, path joins (path traversal), header and log injection.
   - Authentication: how identity is established, session or token handling, password storage, missing checks on any route.
   - Authorization: does every handler check that this user may touch this object (broken object level access), and is the check on the server, not the client?
   - Secrets: keys, tokens, passwords, or connection strings in code, config, tests, history, or logs.
   - Unsafe deserialization: pickle, YAML load, Java or .NET object streams, `eval`, dynamic imports from input.
   - SSRF and redirects: server side requests to a user-supplied URL, open redirects, missing allowlists for internal addresses.
   - Output and browser: unescaped output (XSS), missing CSRF protection on state changing routes, permissive CORS, unsafe cookies.
   - Crypto: home made schemes, weak hashes for passwords, fixed IVs, hard coded keys, disabled certificate checks.
   - Dependencies: outdated or abandoned packages touching the paths above. Point to the dependency-audit skill for a full check.
3. **Confirm each finding.** Read the surrounding code. Check for a guard elsewhere (middleware, framework default) before reporting. Drop it if a guard exists, or lower its confidence.
4. **Rank.** Critical, high, medium, low, by impact and how reachable it is from outside. Note confidence: confirmed, likely, or needs a closer look.
5. **Write the fix.** A short corrected snippet or a precise description, using the framework's own safe API (parameterized queries, an allowlist, a verified library) rather than a custom filter.

## Output format

```
# Security review: [target]
Scope, what was read, what was not, date
## Summary (counts by severity, the two or three that matter most)
## Findings
### [Severity] Title
File: path:line | Confidence: confirmed / likely / check
What: one or two sentences
Why it matters: who could do what
Fix: snippet or steps
## Checked and clean (areas reviewed with nothing found, stated narrowly)
## Not checked
```

## Rules

- Every finding has a real file and line. If you cannot point to one, it is a question, not a finding.
- When you find a secret, mask it to the first 4 characters, give the location, and tell the user to rotate it. Never copy the full value into the report, a ticket, or a message.
- Do not write a working exploit or proof of concept payload that attacks a live system. Describe the flaw and the fix. A small failing test the owner can run locally is fine.
- "No findings" means nothing was found in what you read. It does not mean the code is secure.

## References

- [references/patterns.md](references/patterns.md): per-language risky patterns to search for and their safe fixes (JS/TS, Python, Go, Rust, Java, Swift/Kotlin, SQL, shell). Read the section for each language in the target.

## Worked example (fictional: Northwind Bakery)

```
### [High] SQL built from a request parameter
File: orders/search.js:42 | Confidence: confirmed
What: the order search joins `req.query.name` into the SQL text.
Why it matters: a visitor could read or change other customers' orders.
Fix: db.query("SELECT * FROM orders WHERE name = $1 AND shop_id = $2", [name, shopId])
```
Northwind Bakery is a made-up app used only to show the shape. The finding is a draft for review, not advice.
