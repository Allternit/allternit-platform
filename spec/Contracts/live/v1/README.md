# Allternit Live run contract `live_run.v1` (1.2.0)

One envelope per Live run, read by every surface (Desktop Island and cursors, web, phone layout, PWA, iOS, Android, Gizzi). The human contract, with field sources and privacy rules, is `handoffs/allternit-live-2026-12-19/CONTRACT.md`.

```
LiveRun.schema.json       JSON Schema 2020-12. Root = LiveRun; $defs also hold LiveRunChanged (event),
                          LiveRunCommand (start, steer, stop, set_display, answer, result_action, human) and LiveRunRelay (phone push)
examples/valid-*.json     command-* = LiveRunCommand, event-* = LiveRunChanged, relay* = LiveRunRelay, else LiveRun
examples/invalid-*.json   same naming; each must fail
conformance/              pytest suite over the examples
```

Mirrors: Rust `cmd/allternit-api/src/live_run.rs` (serde round-trips every valid example), TypeScript `allternit-ai/src/lib/live/live-run.ts`.

Checks (the build train runs them):

```
uvx --with jsonschema --with rfc3339-validator pytest spec/Contracts/live/v1/conformance -q
cargo test -p allternit-api live_run
```

Rules: wire is camelCase, enum values snake_case. Writers match the schema exactly (`additionalProperties: false`). Readers ignore unknown fields. A new optional field or enum value is a minor bump (1.x.0) and lands in all three mirrors in the same change; a rename or removal is `v: 2`.
