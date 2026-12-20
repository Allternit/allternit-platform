# Allternit Freight runtime — development integration

This is the carrier-controlled runtime for the Freight MCP app and iPhone DAT
bridge. It is source for review and testing, not a deployed service or certified
DAT adapter. Booking is simulated and plans are non-executable.

Requires Python 3.12+ and uv. Install the locked environment:

```sh
uv sync --frozen --extra solvers --extra browser
uv run python -m unittest discover -s tests
uv run python scripts/export_contracts.py --check
```

For an iPhone-only workflow, install on a carrier-controlled runtime with an
explicit HTTPS origin, TLS reverse proxy and persistent private storage. The
service still binds only to loopback. `--issuer-url` sets OAuth discovery and
resource URLs; it does not provision a host, certificate or endpoint. Do not
turn on Allternit's development setting for private-address connectors.

```sh
uv run freight --db /private/freight/freight.sqlite \
  --policy /private/freight/source-policies.json serve \
  --token-file /private/freight/operator.token --port 8768 \
  --issuer-url https://freight.carrier.example
```

`freight.carrier.example` is a placeholder, not an existing deployment. Proxy
that origin to `127.0.0.1:8768` without logging credentials, OAuth query strings
or request bodies. Keep the token file owner-readable only (0600). Backups of
source-derived data must follow the carrier's retention policy; none are created
by this package.

DAT source policy example (replace the approval reference with the applicable
on-file approval; this is not itself authorization):

```json
[{
  "source": "dat_one",
  "methods": ["dat_browser"],
  "retention_seconds": 300,
  "authorization_reference": "REPLACE WITH CARRIER WRITTEN APPROVAL REFERENCE",
  "export_permitted": false,
  "model_processing_permitted": false,
  "polling_permitted": false,
  "query_budget_per_hour": 0
}]
```

Add `https://<actual-carrier-origin>/mcp/` to that carrier's Allternit MCP
connectors and complete owner consent using the private operator token. No
registration or discovery grants access. PKCE codes are single-use; refresh
rotates/revokes previous grants. The owner token is not a DAT credential. Keep
it outside chats and source control. Owner-initiated consent and account-scoped
connector installation still need end-to-end testing with the actual runtime.

The updated native iPhone app advertises `allternit.freightDat.version = 1`.
It opens DAT in Allternit's own browser, asks before capture, and sends a bounded
semantic grid to `freight_dat_ingest_snapshot`. Native sign-in/MFA stays on the
phone. Unsupported layouts, missing stable IDs, ambiguous columns and challenges
stop capture. Only recognized fields cross the native boundary; no cookies,
passwords, screenshots or HTML. Every result set is partial, source availability
is unknown, total-rate parsing rejects rate-per-mile text, and unknown operational
facts remain null. There is no model extraction fallback or automatic search.

For desktop-local development only, omit `--issuer-url` and add
`--dat-profile /private/freight/dat-profile` to enable a dedicated installed Chrome
session. That loopback endpoint is not an installable production Allternit
connector under the default runtime security policy. Do not relax that policy.

The base fixture policy is synthetic only; it does not authorize DAT. The browser
extra needs installed Google Chrome only for the optional desktop adapter and
headless checks, not for the native iPhone bridge.

See the central guide at `surfaces/docs/guides/freight-dat.mdx`. Actual phone
execution, carrier runtime provisioning, connector installation, authorized DAT
layout validation, measured vehicle/cargo facts and real road-matrix coverage
remain release gates. Do not send this source package as a finished iPhone app.

Edward needs a new private runtime. `deploy/` contains a Linux unit and HTTPS proxy preview for review; owner/provider/hostname/cost approval and provisioning are still outstanding.
