---
name: dependency-audit
description: "Audit a project's dependencies for known vulnerabilities and risk by reading lockfiles, checking advisories on the web, and proposing upgrades. Use when the user says audit dependencies, are we vulnerable, check for CVEs, or what should we upgrade."
---

# Dependency audit

This is a draft for review, not advice. Have a qualified security professional confirm findings and fixes before you rely on them.

Find known vulnerable, outdated, or risky packages in a project and propose upgrades in a safe order.

## Ground rules

- Defensive work only, on systems the user owns or is authorized to test. If the user asks for a working exploit, malware, phishing content, or a way to evade detection, decline that part and offer the defensive version instead (a detection idea, a fix, a test plan the owner can run).
- Never say a system is "secure" or "compliant". State what you checked, what you did not check, and what you could not see.
- Never print a secret you find. Show the first 4 characters and mask the rest (for example `AKIA************`), say where it was found, and tell the user to rotate it.
- Prefer read-only checks. Ask before running any scanner or command that changes anything, touches production, or sends traffic to a system the user has not named.

## Inputs

- The project path. Find manifests and lockfiles: `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `requirements.txt`, `poetry.lock`, `Cargo.lock`, `go.sum`, `Gemfile.lock`, `composer.lock`, container base images, and CI action versions.
- Whether the project ships to production, and which dependencies are runtime versus dev only. Ask once if unclear.
- Whether the user wants the upgrades applied or only proposed. Default to proposed.

## Steps

1. **Inventory.** Read the lockfiles. List direct dependencies with their locked versions, and count the transitive ones. Note any package pinned to a git URL, a local path, or a very old version.
2. **Check advisories.** Search the web for each important package and version against official sources: the package registry, the GitHub advisory database, the vendor's security page, and the NVD. Prefer the vendor advisory over a blog. Record the advisory ID, the affected range, and the fixed version. If the user has a scanner installed (such as `npm audit`, `pip-audit`, `cargo audit`), ask before running it. Say that it may contact a registry, and run only the read-only mode.
3. **Judge reachability.** For each hit, say whether the vulnerable feature is used by this project, using a code search. Label it: used, not used, or unknown. Do not drop a hit only because you could not confirm use.
4. **Look beyond CVEs.** Flag packages that are unmaintained, archived, renamed, or have a recent ownership change, packages with install scripts, and near duplicate names that may be typosquats of a package the project meant to use.
5. **Plan the upgrades.** Group by risk: patch or minor bumps first, then majors with breaking changes. For each, name the target version, read the changelog for breaking changes, and note what to test. Suggest one upgrade at a time with the test suite run by the user.
6. **Apply only on request.** If asked, make the edits in a branch, and let the user run the install and tests. Do not publish, push, or deploy.

## Output format

```
# Dependency audit: [project]
Date, lockfiles read, sources checked
## Summary (counts: vulnerable, outdated, risky; the top 3 to fix first)
## Vulnerable packages
Package, locked version, advisory ID and link, severity as published, fixed version, used here? (yes/no/unknown)
## Other risk (unmaintained, typosquat suspects, install scripts)
## Upgrade plan (ordered; each with target version, breaking changes, what to test)
## Not checked (private registries, packages you could not find advisories for, date of last search)
```

## Rules

- Cite a source link for every advisory. Do not state a CVE number from memory. If you cannot find it, say so.
- Advisory data changes. Put the date of the search in the report and tell the user to re-run it before a release.
- Report severity as the source published it. Add your own reachability note separately.
- Never claim the project has no vulnerable dependencies. Say that no advisories were found for the versions you checked, in the sources you checked.
- Do not run install, update, or scan commands that change the lockfile or send code to a service without the user's go-ahead.

## References

- [references/ecosystems.md](references/ecosystems.md): lockfiles, advisory sources and read-only commands per ecosystem, plus how to judge reachability and upgrade risk.

## Worked example (fictional: Northwind Bakery)

```
## Vulnerable packages
- minimist 1.2.5 (via mkdirp, transitive), advisory: prototype pollution, fixed in 1.2.6.
  Reachability: not used (only the build script calls it, with fixed arguments). Priority: low.
  Upgrade: patch bump through the parent; run the build and the order tests.
## Not checked: private registry packages; last search 2026-12-03
```
Northwind Bakery is a made-up app. Treat this as a draft for review, not advice.
