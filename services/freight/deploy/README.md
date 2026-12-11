# Private runtime deployment preview

Eoj said Edward needs a new private runtime for the iPhone workflow. This folder
prepares an isolated Linux service and HTTPS proxy for review. It does not rent,
create, install or enable anything. The cloud provider, account owner, actual
hostname and recurring cost have not been selected or approved.

One runtime serves one carrier. Its database, operator credential, source policy
and any browser profile must never be reused for another carrier. Source data is
not pooled and is not sent to inference services. No unattended bookings exist.

Before deployment approval, show the exact host/account, source commit, DNS name,
provider price, instance/storage limits and these configuration files. The
current `.example` hostname is deliberately unusable for deployment. No cost or
capacity claim is made by this preview. A paid instance must not be ordered from
this document alone.

On the approved Linux host, install the locked Python 3.12+ environment and solver
extras under `/opt/allternit-freight`, owned by the dedicated non-root `freight`
service user. The iPhone path does not require a desktop Chrome installation.
Supply `/etc/allternit-freight/source-policies.json` using the carrier's actual
written DAT approval reference (see the parent README), and populate
`runtime.env` with the approved HTTPS origin. Keep configuration owner-readable,
state mode 0700, and the generated operator token mode 0600. Never paste the
operator token or DAT credentials into chat, logs, a PR or this source tree.

The unit writes only its private state directory and binds to 127.0.0.1:8768.
The approved HTTPS proxy terminates TLS; the OAuth issuer must match that origin.
Use the approved Caddy installation's environment for FREIGHT_DOMAIN; the service
unit's environment does not automatically configure Caddy. Do not change other
sites or Allternit's private-address connector protection. No source-derived
backups or request-body/access logging are configured.

Acceptance on that host: authenticated owner consent/PKCE, native iPhone app
connection, explicit DAT sign-in/MFA, real visible-grid validation, denied model
access, expiry, service restart and wrong-account/unauthorized requests. Then
inspect real carrier vehicle/cargo facts and road routing before operational
planning. These checks are gates, not claimed results. No service is marked
production-ready by a successful process start or synthetic solver run.
