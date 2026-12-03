# Ecosystems: lockfiles, advisory sources, read-only commands

Read the lockfile, not the manifest: it holds the versions that actually ship. Ask before running any command; each below only reads, but most contact a registry.

| Ecosystem | Lockfile | Advisory source | Read-only check |
|---|---|---|---|
| npm | `package-lock.json` | GitHub Advisory Database, npm registry | `npm audit --omit=dev` |
| pnpm | `pnpm-lock.yaml` | same | `pnpm audit --prod` |
| Yarn | `yarn.lock` | same | `yarn npm audit` (Berry) or `yarn audit` |
| pip | `requirements.txt` with hashes, `pip freeze` output | PyPI advisories, OSV, PyPA advisory DB | `pip-audit -r requirements.txt` |
| uv | `uv.lock` | OSV, PyPA | `uv export \| pip-audit -r /dev/stdin` |
| Poetry | `poetry.lock` | OSV, PyPA | `poetry export \| pip-audit -r /dev/stdin` |
| Cargo | `Cargo.lock` | RustSec advisory DB | `cargo audit` |
| Go | `go.sum`, `go.mod` | Go vulnerability DB (vuln.go.dev) | `govulncheck ./...` (it also checks reachability) |
| Maven | `pom.xml` (no lockfile by default; use the resolved tree) | OSS Index, GitHub Advisory DB, NVD | `mvn dependency:tree`, then check names |
| Gradle | `gradle.lockfile` if dependency locking is on | same | `gradle dependencies --write-locks` only on request |
| SwiftPM | `Package.resolved` | GitHub Advisory DB (SwiftURL ecosystem), vendor pages | read versions; search each package |
| CocoaPods | `Podfile.lock` | GitHub Advisory DB, CocoaPods trunk, vendor pages | read versions; search each pod |

OSV (osv.dev) covers most of these in one place and is a good second source. Prefer the vendor advisory over a blog; record the advisory ID, affected range, and fixed version.

## No lockfile
Say so as a finding: builds are not repeatable, and you can only report on version ranges. Recommend committing a lockfile.

## Judging reachability
Label each hit used, not used, or unknown.
1. Find the vulnerable function or feature in the advisory text.
2. Search the code for imports of that package and calls to that function. Check transitive use: does a direct dependency call it?
3. Dev-only, test-only, and build-only packages do not ship; mark them lower, not gone (they run on developer machines and CI).
4. Is the input to that function ever attacker-controlled? A parser fed only trusted files ranks below one fed uploads.
5. If you cannot tell, label unknown and keep it in the report.

## Judging upgrade risk
| Change | Risk | Check |
|---|---|---|
| Patch (1.2.3 to 1.2.4) | low | changelog, run the tests |
| Minor | low to medium | deprecations, new defaults |
| Major | high | migration guide, removed APIs, peer dependencies |
| Transitive only | medium | use `overrides` / `resolutions` / `replace`, or upgrade the parent; note it is a workaround |
| No fixed version exists | n/a | mitigation in code, a replacement package, or accept with an owner and date |

Upgrade one group at a time, and let the user run the tests. Watch for packages with install scripts, recent maintainer changes, and names one letter from a popular package.
