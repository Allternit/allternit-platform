# Freight integration acceptance record — 2026-12-11

Tracking: `dag:dag_906489`. Publication authorized by Eoj; deployment and store
release are not authorized by that source-publication approval.

## Surface Matrix

| Surface | Work | Evidence and remaining gate |
|---|---|---|
| Desktop | BUILD: common MCP resource, local DOM adapter, OAuth connector | REST/streamable MCP/resource checks pass; installed-host connection unverified |
| ai.allternit.com + phone | BUILD: responsive resource through authenticated MCP | Wide/phone Chrome resource checks pass; actual production host unverified |
| PWA | BUILD: responsive resource and offline manifest | Cold offline HTML checked; actual PWA host unverified |
| iOS | BUILD: native operator-consented in-app DAT login/capture | Native source added and Swift syntax parsed; Simulator/device build and account test outstanding |
| Android | BUILD: common resource through existing MCP host | Resource/protocol/size accommodated; native DAT browser capability and actual native run not implemented/verified |
| Gizzi | BUILD: typed STDIO MCP tools | Actual subprocess/transport acceptance passes; installed session connector unverified |
| Backend | BUILD: OAuth PKCE, source-restricted DOM intake and planning | 53 acceptance tests pass; carrier HTTPS host, live DAT schema and roads unverified |
| Docs | BUILD: installation, contracts, central guide/nav and dependency map | 29 contract outputs checked; central docs links 0 problems; map validates with current sibling UI checkout |

## Implemented changes

The runtime is now included under `services/freight` so a native change can refer
to real, reviewable backend source in the same PR. It is not a bundled sidecar or
a provisioned carrier service. OAuth uses the official MCP SDK, owner consent,
PKCE, single-use codes, hashed tokens, encrypted client secrets, refresh rotation
and revocation. Explicit HTTPS issuer configuration leaves the listener local;
it does not bypass Allternit's private-address protections or deploy anything.

The iPhone host adds an experimental capability for the Freight dispatcher
resource, with a native confirmation before opening DAT and before capture. The
fixed script runs in an isolated WebKit world. It drops unrelated columns before
transport and sends neither input values, cookies, HTML nor screenshots. The
retained Browser view can be captured after returning to Freight, without
exposing a generic script evaluation RPC. Existing active/stopped browser tasks
remain respected.

The backend validates the entire bounded snapshot before any observation is
committed. Unsupported/ambiguous grids, missing stable load IDs, challenges,
sign-out and malformed rows stop intake. Results are always partial; rates per
mile never become total revenue. Source policy blocks model processing and
export unless explicitly allowed. Current observations expire within five
minutes. No model parsing, automatic searching, booking or broker contact occurs.

## Release gates still open

This is integration code for review, not a customer-ready demo. No DAT account
was available. Eoj attested written automation approval; Edward will sign in
himself. DAT's actual mobile grid has not been inspected under that login. The
semantic-grid-v1 adapter is conservative, not certified against a live page.
DAT's published browser requirements list Safari on iOS tablets; they do not
establish support for this exact embedded iPhone flow.

The source-only checkout lacks Mesh/libgit2/Sherpa/llama iOS frameworks and a
local Secrets.xcconfig. No full native build or TestFlight upload is claimed.
The native build owner must supply the normal build prerequisites and compile
this exact PR. A carrier-controlled HTTPS endpoint and owner-scoped connector
must be provisioned and exercised. No endpoint has been chosen or deployed.
Actual vehicle/cargo measurements, a real road matrix, complete operating-rule
coverage, live commitment reconciliation and pilot evidence remain necessary
for operations. All plans remain non-executable; bookings remain simulated.
