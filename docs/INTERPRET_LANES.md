# Interpret implementation ownership

Factory DAG dag_594708. All source changes remain uncommitted under Eoj’s standing instruction. No builds/tests/paid calls/deploys authorized in executor tasks. Root may use the existing Simulator-only Debug exception after native code is ready. Do not claim a local UI check validates configured provider or physical duplex behavior.

| Surface | Executor | Tree | Exclusive source ownership | State |
|---|---|---|---|---|
| Backend | core@interpret-contract | allternit-interpret-core | cmd/allternit-cloud-api; migrations_pg | Implementing |
| iOS | ios@interpret-ios | allternit-interpret-ios | surfaces/allternit-mobile/ios | Implementing |
| Android | android@interpret-android | allternit-interpret-android | surfaces/allternit-mobile/android | Implementing |
| Desktop/web/phone/PWA | web@interpret-web | allternit-ai-interpret | allternit-ai/src | Implementing |
| Gizzi | gizzi@interpret-gizzi | allternit-interpret-support | cmd/gizzi-code | Implementing |
| Console | console@interpret-console | allternit-interpret-support | surfaces/platform.allternit.com | Implementing |
| Docs | docs@interpret-docs | allternit-interpret-support | surfaces/docs; docs/dependency-map | Implementing |
| Desktop startup | root | allternit-interpret-core | surfaces/allternit-desktop/src/main/voice-manager* | Source patch; train tests pending |

Core tree is the intended integration tree. The web tree is separate because it is a separate repository. Root will apply reviewed native/support edits into core without committing, preserving the executors’ source until a complete recoverable snapshot exists. Factory-generated AGENTS blocks and internal context packs must not be included in product patches. No target/node_modules copied between trees.
