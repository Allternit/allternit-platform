"""Run once per minute under the operator's scheduler. No tenant HTTP requests."""
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None

def request(url, headers, method="GET", payload=None):
    body = None if payload is None else json.dumps(payload).encode()
    req = urllib.request.Request(url, body, headers, method=method)
    with urllib.request.build_opener(NoRedirect).open(req, timeout=6) as res:
        return json.loads(res.read(65536))

def verified(host, proof):
    name = "_allternit." + host
    data = request("https://cloudflare-dns.com/dns-query?" +
                   urllib.parse.urlencode({"name": name, "type": "TXT"}),
                   {"Accept": "application/dns-json"})
    if data.get("Status") not in (0, 3) or data.get("TC"):
        raise ValueError("indeterminate DNS")
    # No delegated CNAME, substring matches, or conflicting account proofs.
    values = {r.get("data") for r in data.get("Answer", [])
              if r.get("type") == 16 and r.get("name","").lower().rstrip(".") == name
              and str(r.get("data","")).startswith('"allternit=')}
    return data["Status"] == 0 and values == {'"allternit=' + str(proof) + '"'}

def provider(method, key=None, body=None):
    zone = os.environ["SITE_SAAS_ZONE"]
    if not re.fullmatch("[0-9a-f]{32}", zone) or (key and not re.fullmatch("[0-9a-f-]{32,36}", key)):
        raise ValueError("invalid provider identifier")
    url = "https://api.cloudflare.com/client/v4/zones/" + zone + "/custom_hostnames"
    data = request(url + ("/" + key if key else ""), {
        "Authorization": "Bearer " + os.environ["SITE_SAAS_TOKEN"],
        "Content-Type": "application/json"}, method, body)
    if data.get("success") is not True:
        raise ValueError("provider failure")
    return data.get("result")

def state(record, host):
    if record.get("hostname") != host or not record.get("id"):
        raise ValueError("wrong provider binding")
    if record.get("status") == "active" and (record.get("ssl") or {}).get("status") == "active":
        return "active"
    return "error" if record.get("status") in ("blocked","deleted","moved") else "certificate"

def update(db, row):
    key, host, proof, claimed, cert = row
    if not verified(host, proof):
        # Revoke immediately on definitive DNS loss. Never reassign a certificate.
        if cert:
            db.execute("INSERT INTO hosted_domain_cleanup VALUES (%s) ON CONFLICT DO NOTHING", (cert,))
        db.execute("""UPDATE hosted_site_domains SET claimed=false, provider_id=NULL,
          phase='dns',checked_at=now(),valid_until=NULL WHERE id=%s""", (key,))
        return
    if not claimed:
        exists = db.execute("SELECT 1 FROM hosted_site_domains WHERE hostname=%s AND claimed", (host,)).fetchone()
        if exists:
            db.execute("UPDATE hosted_site_domains SET phase='conflict', checked_at=now() WHERE id=%s", (key,))
            return
        db.execute("UPDATE hosted_site_domains SET claimed=true WHERE id=%s", (key,))
    if not cert:
        # Single advisory-locked issuer. Retiring certificates still count.
        limit = int(os.environ.get("SITE_SAAS_MAX_HOSTS", "0"))
        allocated = db.execute("""SELECT
            (SELECT count(*) FROM hosted_site_domains WHERE provider_id IS NOT NULL) +
            (SELECT count(*) FROM hosted_domain_cleanup)""").fetchone()[0]
        if allocated >= limit:
            raise ValueError("operator enrollment limit")
    record = provider("GET", cert) if cert else provider("POST", body={
        "hostname":host, "ssl":{"method":"http","type":"dv","settings":{"min_tls_version":"1.2"}}})
    phase = state(record, host)
    if cert and cert != record["id"]:
        raise ValueError("provider id changed")
    db.execute("""UPDATE hosted_site_domains SET phase=%s,provider_id=%s,checked_at=now(),
       valid_until=CASE WHEN %s='active' THEN now()+interval '15 minutes' END WHERE id=%s""",
       (phase, record["id"], phase, key))

def main():
    # The timer runs every minute; a disabled checker is not a failure.
    if os.getenv("SITE_SAAS_ENABLED") != "1":
        return
    import psycopg
    errors = 0
    with psycopg.connect(os.environ["SITE_DATABASE_URL"], autocommit=True) as db:
        if not db.execute("SELECT pg_try_advisory_lock(832158102)").fetchone()[0]:
            return
        for (cert,) in db.execute("SELECT provider_id FROM hosted_domain_cleanup LIMIT 200").fetchall():
            try:
                try:
                    provider("DELETE", cert)
                except urllib.error.HTTPError as e:
                    if e.code != 404:
                        raise
                db.execute("DELETE FROM hosted_domain_cleanup WHERE provider_id=%s", (cert,))
            except Exception:
                errors += 1
        # Owner requests newer than the last check skip the wait and go first.
        keys = db.execute("""SELECT id FROM hosted_site_domains WHERE checked_at IS NULL OR
            check_requested_at > checked_at OR
            checked_at < now() - CASE WHEN phase='error' THEN interval '10 minutes' ELSE interval '2 minutes' END
            ORDER BY (check_requested_at IS NOT NULL AND
                      (checked_at IS NULL OR check_requested_at > checked_at)) DESC,
                     checked_at NULLS FIRST LIMIT 250""").fetchall()
        for (key,) in keys:
            try:
                with db.transaction():
                    row = db.execute("""SELECT id,hostname,proof,claimed,provider_id
                        FROM hosted_site_domains WHERE id=%s FOR UPDATE SKIP LOCKED""", (key,)).fetchone()
                    if row:
                        update(db, row)
            except Exception:
                # No lease renewal on errors. A transient outage must not extend access.
                errors += 1
                db.execute("""UPDATE hosted_site_domains SET checked_at=now(),
                    phase=CASE WHEN phase='active' AND valid_until>now() THEN phase ELSE 'error' END
                    WHERE id=%s""", (key,))
    if errors:
        print("Domain checks requiring attention:", errors, file=sys.stderr)
        raise SystemExit(1)

if __name__ == "__main__":
    main()
