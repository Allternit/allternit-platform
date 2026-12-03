# Finding and running the existing test setup

Always use the framework the repository already uses. Never add a new test
framework, runner or plugin without asking the user first.

## Find the setup
1. Look at the manifest: `package.json` (`scripts.test`, dev dependencies),
   `pyproject.toml` / `pytest.ini` / `tox.ini`, `go.mod`, `Cargo.toml`,
   `Package.swift` or `*.xcodeproj`, `pom.xml` / `build.gradle`.
2. Look for a README or CONTRIBUTING section on tests, and the CI config
   (`.github/workflows/`). CI shows the exact command that counts.
3. Open two or three existing test files near the code you are testing.

## Per ecosystem
| Ecosystem | Signs | Run all | Run one |
| --- | --- | --- | --- |
| vitest | `vitest` in devDependencies, `vitest.config.*` | `npx vitest run` | `npx vitest run path -t "name"` |
| jest | `jest` key or `jest.config.*` | `npx jest` | `npx jest path -t "name"` |
| pytest | `pytest` in config, `tests/`, `conftest.py` | `pytest` | `pytest path::test_name` |
| go test | `*_test.go` beside the code | `go test ./...` | `go test ./pkg -run TestName` |
| cargo test | `#[cfg(test)]`, `tests/` | `cargo test` | `cargo test name` |
| XCTest | `*Tests` target, `XCTestCase` | `swift test` or `xcodebuild test` | `swift test --filter Class/name` |
| JUnit | `src/test/java`, `@Test` | `mvn test` or `./gradlew test` | `mvn -Dtest=Class#name test` |

Use the repo's own script (`pnpm test`, `make test`) when one exists; it may
set environment or flags the bare command does not. If the setup needs a
service (database, emulator), say what is missing instead of mocking it away.

## Match the project's style
- File location and name: beside the code (`foo.test.ts`, `foo_test.go`) or in
  a `tests/` folder; copy whichever the repo does.
- Structure: `describe`/`it`, flat `test_` functions, table-driven tests (Go),
  `#[test]` modules (Rust). Copy the nearest file.
- Helpers: reuse existing fixtures, factories and builders. Do not write a
  second set.
- Naming, assertion style, import order and quote style: copy them.
- If the repo has no tests at all, ask the user which framework to use before
  adding anything.
