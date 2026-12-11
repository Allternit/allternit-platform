# Third-party audit and adoption decisions

Checked 2026-12-11. `docs/oss-evidence.json` records repository HEAD commit, maintenance timestamp, actual license text, source URL and license hash. These are audit snapshots, not adopted dependency pins. `uv.lock` pins the local Python artifacts and their distribution hashes. `docs/python-dependencies.json` records all 43 installed distributions' license metadata. `docs/vulnerability-evidence.json` records an OSV query of those exact versions: no advisories returned at the recorded time. This is not a security certification; native libraries, solver transitive dependencies, distribution notices and future advisories require separate checks before shipping.

| Candidate | Inspected license | Decision / evidence limit |
|---|---|---|
| google/or-tools | Apache-2.0 | 9.15.6755 optional pinned sandbox dependency; route integration and acceptance fixtures exercised; production native release audit still required |
| fontanf/packingsolver | MIT | 0.1.1422 optional pinned sandbox dependency; bounded subprocess plus independent Python validation exercised; native provenance/binding release gates remain |
| valhalla/valhalla | MIT-style permission in COPYING, with separate dependency notices | Road matrix candidate; LICENSE is a pointer to COPYING, not a complete licensing determination. No build or map data tested |
| microsoft/playwright | Apache-2.0 | Reuse existing Allternit browser adapter; no live provider use |
| PyVRP/PyVRP | MIT | Benchmark candidate; paired-shipment semantics not tested here; not adopted |
| VROOM-Project/vroom | BSD-2-Clause | Benchmark candidate; not run or adopted |
| HansBug/stowly | MIT | UI patterns only; no copied application source or working integration claim |
| HansBug/packingsolver3d | MIT | Unofficial wrapper not needed for the upstream-wheel spike; not adopted |
| wearewarp/warp-tools | MIT | Administrative pattern reference only; not run or adopted |
| shafeehhecker/HaulSync-TMS-Dispatch | License endpoint unavailable, no license identified in recovered audit | Do not adopt or copy; owner/license clarification required |
| suxrobGM/logistics-app | PolyForm Noncommercial 1.0.0; commercial license separately required | Excluded from commercial code reuse; no source copied |
| artalis-io/otto | AGPL-3.0 / commercial dual license | Excluded absent owner's explicit licensing decision; no source copied |
| uber/h3 | Apache-2.0 | Corrects unavailable h3/h3 link; not adopted |
| duckdb/duckdb | MIT | Optional authorized analytics candidate; no historical provider archive or runtime dependency |
| pola-rs/polars | MIT | Filtering candidate; unnecessary for P1 cache size; not adopted |
| mrdoob/three.js | MIT | Existing UI library inspected; standalone resource uses prebuilt Three.js, not a React build chain |
| pmndrs/react-three-fiber | MIT | Existing UI library inspected; standalone resource uses prebuilt Three.js, not a React build chain |
| maplibre/maplibre-gl-js | BSD-3-Clause text, GitHub NOASSERTION metadata | Map UI candidate; no tiles/geocoder provisioned or bulk public-service use |
| Genymobile/scrcpy | Apache-2.0 | Android capability candidate; no iOS capability implied |
| appium/appium | Apache-2.0 | Device-adapter candidate; actual platform drivers/permissions unverified |

The local service directly uses Pydantic, FastAPI and the official Python MCP SDK; their installed license metadata and transitive wheels are recorded. Local SQLite is Python's bundled library. No TMS source is incorporated. No company-hosted client compute, OSM extract, commercial freight API or paid service was provisioned.

## Recovered runnable evidence

`scripts/solver_spike.py` preserves the previous session's synthetic spike with explicit assertions. Its isolated environment already existed under `/private/tmp/claude-501/s/734950007929/scratchpad/fvenv`. Running it is solver execution, not a solver source build. Requirements are isolated from P1 in `scripts/solver-spike-requirements.txt`.

The OR-Tools example rejects both ends of the low-revenue shipment and keeps accepted pickups before their deliveries. Its objective is deliberately illustrative, not a production contribution-profit ledger. The PackingSolver example places seven floor-only pieces with a defect and unloading groups. Solver-reported feasibility is not independent cargo-van validation. Native binding leak diagnostics, if emitted, must be resolved before embedding into a long-lived production process.

## Remaining adoption gates

Before operational release: pin source/release provenance and native transitive artifacts, record reproducible installs/builds on every supported runtime OS/architecture, audit advisories and notices for native dependencies, run the brief's named physical and route fixtures, and validate against measured vehicle limits. OSM ODbL obligations are separate from engine licensing. No library's marketing claim counts as a passed acceptance test.

## Build-out assets and dependency evidence

Three.js 0.184.0 prebuilt CommonJS comes from the existing Allternit UI installation. Its unmodified 2,076,302-byte distribution and MIT license are in `freight/ui/vendor/`. HTML assembly gzip-encodes that existing distribution for inline inflation, without a CDN, eval, source build or module network request. The resulting app resource remains under 2 MiB and has been exercised under inline-only CSP.

`uv.lock` now includes pinned optional OR-Tools/PackingSolver wheels and Playwright for headless developer checks. The exact 43 installed distributions and refreshed OSV response are recorded in the existing JSON evidence files. No advisories were returned at the recorded time; native transitive notices, supported-OS reproducibility and production packaging remain release gates. No restricted TMS source was adopted.

## Native DAT integration note (2026-12-11)

The original inventory above is historical evidence from the standalone spike, not release certification. This runtime also directly declares cryptography for owner-consented OAuth token storage and optional Playwright for desktop DOM capture. The native iPhone adapter uses WebKit already provided by Allternit. No DAT SDK, proprietary DAT application code or carrier data is included. The native account and deployment gates remain open.
