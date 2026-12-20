"""Coordinated WAL writer; journal deliberately contains no shipment payload."""
import hashlib
import json
import os
import sqlite3
import threading
from datetime import UTC, datetime, timedelta
from pathlib import Path

from .contracts import ImportBatch, SourcePolicy


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def digest(value):
    return hashlib.sha256(canonical(value).encode()).hexdigest()


class Cache:
    def __init__(self, path: Path, policies: list[SourcePolicy], clock=None):
        self.clock = clock or (lambda: datetime.now(UTC))
        self.policies = {p.source: p.model_copy(deep=True) for p in policies}
        if len(self.policies) != len(policies):
            raise ValueError("duplicate source policies")
        path = Path(path)
        path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        self._mutex = threading.RLock()
        self._lease = open(str(path) + ".lockfile", "a+b")
        try:
            if os.name == "nt":
                import msvcrt
                self._lease.seek(0)
                self._lease.write(b"0")
                self._lease.flush()
                self._lease.seek(0)
                msvcrt.locking(self._lease.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(self._lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            self._lease.close()
            raise RuntimeError("freight database already has a writer") from None
        try:
            self.db = sqlite3.connect(path, check_same_thread=False, isolation_level=None)
            self.db.row_factory = sqlite3.Row
            schema_version = self.db.execute("PRAGMA user_version").fetchone()[0]
            if schema_version not in (0, 1, 2):
                raise RuntimeError("database schema is newer than this application")
            self.db.execute("PRAGMA journal_mode=WAL")
            self.db.execute("PRAGMA synchronous=FULL")
            self.db.execute("PRAGMA secure_delete=ON")
            self.db.executescript("""
                CREATE TABLE IF NOT EXISTS observations (
                    id TEXT PRIMARY KEY, source TEXT NOT NULL, external_id TEXT NOT NULL,
                    observed_at TEXT NOT NULL, expires_at TEXT NOT NULL,
                    content_hash TEXT NOT NULL, availability TEXT NOT NULL,
                    body TEXT NOT NULL, access_method TEXT NOT NULL, UNIQUE(source, external_id)
                );
                CREATE INDEX IF NOT EXISTS observation_expiry ON observations(expires_at);
                CREATE TABLE IF NOT EXISTS journal (
                    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                    at TEXT NOT NULL, kind TEXT NOT NULL, record_id TEXT,
                    metadata TEXT NOT NULL
                );
                CREATE TRIGGER IF NOT EXISTS journal_no_update BEFORE UPDATE ON journal
                  BEGIN SELECT RAISE(ABORT, 'append-only journal'); END;
                CREATE TRIGGER IF NOT EXISTS journal_no_delete BEFORE DELETE ON journal
                  BEGIN SELECT RAISE(ABORT, 'append-only journal'); END;
            """)
            if schema_version < 2:
                migration = Path(__file__).parent / "migrations/002_planning_state.sql"
                self.db.executescript(migration.read_text())
            if os.name != "nt":
                os.chmod(path, 0o600)
                os.chmod(str(path) + ".lockfile", 0o600)
            # Policy revocation/shorter retention also applies to persisted rows.
            self.candidates()
        except Exception:
            if hasattr(self, "db"):
                self.db.close()
            self._lease.close()
            raise

    def close(self):
        if hasattr(self, "_retention_stop"):
            self._retention_stop.set()
            self._retention_thread.join(timeout=3)
        with self._mutex:
            self.db.close()
            self._lease.close()

    def start_retention(self):
        if hasattr(self, "_retention_stop"):
            return
        self._retention_stop = threading.Event()
        def maintain():
            while not self._retention_stop.wait(1):
                self.candidates()
        self._retention_thread = threading.Thread(target=maintain, name="freight-retention", daemon=True)
        self._retention_thread.start()

    def _event(self, kind, record_id=None, **metadata):
        self.db.execute("INSERT INTO journal(at,kind,record_id,metadata) VALUES(?,?,?,?)",
                        (self.clock().isoformat(), kind, record_id, canonical(metadata)))

    def _purge(self, now):
        for state in self.db.execute("SELECT kind,id FROM freight_state WHERE expires_at IS NOT NULL AND expires_at<=?",
                                     (now.isoformat(),)).fetchall():
            self.db.execute("DELETE FROM freight_state WHERE kind=? AND id=?", (state["kind"], state["id"]))
            self._event("artifact.expired", state["id"], artifact_kind=state["kind"])
        for row in self.db.execute("SELECT id,source,observed_at,expires_at,access_method FROM observations").fetchall():
            policy = self.policies.get(row["source"])
            expiry = datetime.fromisoformat(row["expires_at"])
            if policy:
                expiry = min(expiry, datetime.fromisoformat(row["observed_at"]) +
                             timedelta(seconds=policy.retention_seconds))
            if not policy or row["access_method"] not in policy.methods or expiry <= now:
                self.db.execute("DELETE FROM observations WHERE id=?", (row["id"],))
                self._event("freight.expired", row["id"])
            elif expiry.isoformat() != row["expires_at"]:
                self.db.execute("UPDATE observations SET expires_at=? WHERE id=?",
                                (expiry.isoformat(), row["id"]))
        # Derived artifacts cannot bypass provider retention, changed quotes or revoked
        # access. Delete source-derived snapshots rather than retain historical bodies.
        current = {r["id"]: r for r in self.db.execute("SELECT id,content_hash,expires_at FROM observations")}
        for row in self.db.execute("SELECT id,body FROM freight_state WHERE kind='plan'").fetchall():
            body = json.loads(row["body"])
            versions = body.get("source_versions", {})
            invalid = any(sid not in current or current[sid]["content_hash"] != h for sid, h in versions.items())
            if invalid:
                self.db.execute("DELETE FROM freight_state WHERE kind='plan' AND id=?", (row["id"],))
                self._event("plan.invalidated", row["id"])
            elif versions:
                expiry = min(current[sid]["expires_at"] for sid in versions)
                if body.get("expires_at") and expiry < body["expires_at"]:
                    body["expires_at"] = expiry
                    self.db.execute("UPDATE freight_state SET body=?,expires_at=? WHERE kind='plan' AND id=?",
                                    (canonical(body), expiry, row["id"]))
        plans = {r[0] for r in self.db.execute("SELECT id FROM freight_state WHERE kind='plan'")}
        for row in self.db.execute("SELECT kind,id,body FROM freight_state WHERE kind IN ('booking','driver')").fetchall():
            body = json.loads(row["body"])
            if body["plan_id"] not in plans:
                self.db.execute("DELETE FROM freight_state WHERE kind=? AND id=?", (row["kind"], row["id"]))
                self._event(row["kind"] + ".artifact_invalidated", row["id"])

    def _finish(self):
        self.db.execute("COMMIT")
        # Truncate expired/overwritten payloads out of the WAL after each operation.
        self.db.execute("PRAGMA wal_checkpoint(TRUNCATE)")

    def ingest(self, batch: ImportBatch, *, for_model=False):
        now = self.clock()
        prepared = []
        # Validate the whole batch before any mutation. Policy comes from operator config.
        for observation in batch.observations:
            policy = self.policies.get(observation.source)
            if not policy or batch.method not in policy.methods:
                raise PermissionError("source or access method is not authorized")
            if for_model and not policy.model_processing_permitted:
                raise PermissionError("source is not authorized for model processing")
            if observation.observed_at > now:
                raise ValueError("observation is in the future")
            expiry = min(observation.permitted_expiry,
                         observation.observed_at + timedelta(seconds=policy.retention_seconds))
            prepared.append((observation, expiry))
        counts = dict(inserted=0, updated=0, refreshed=0, duplicates=0, expired=0, older=0)
        with self._mutex:
            self.db.execute("BEGIN IMMEDIATE")
            try:
                self._purge(now)
                for obs, expiry in prepared:
                    if expiry <= now:
                        counts["expired"] += 1
                        continue
                    record_id = digest([obs.source, obs.external_id])
                    body = obs.model_dump(mode="json")
                    # Expiry is the effective source cap, not the caller's larger request.
                    body["permitted_expiry"] = expiry.isoformat()
                    content_hash = digest({"payload": body["payload"], "availability": obs.availability})
                    body["content_hash"] = content_hash
                    row = self.db.execute("SELECT * FROM observations WHERE id=?", (record_id,)).fetchone()
                    if row and obs.observed_at < datetime.fromisoformat(row["observed_at"]):
                        counts["older"] += 1
                        continue
                    if row and obs.observed_at == datetime.fromisoformat(row["observed_at"]):
                        if content_hash != row["content_hash"]:
                            raise ValueError("conflicting facts at the same observation timestamp")
                        counts["duplicates"] += 1
                        continue
                    kind = "inserted" if not row else ("refreshed" if row["content_hash"] == content_hash else "updated")
                    self.db.execute("""INSERT INTO observations VALUES(?,?,?,?,?,?,?,?,?)
                        ON CONFLICT(id) DO UPDATE SET observed_at=excluded.observed_at,
                        expires_at=excluded.expires_at,content_hash=excluded.content_hash,
                        availability=excluded.availability,body=excluded.body,
                        access_method=excluded.access_method""",
                        (record_id, obs.source, obs.external_id, obs.observed_at.isoformat(),
                         expiry.isoformat(), content_hash, obs.availability, canonical(body), batch.method))
                    counts[kind] += 1
                    self._event("freight.observed" if kind == "inserted" else "freight.updated",
                                record_id, change=kind)
                self._event("search.completed", completeness=batch.completeness, counts=counts)
                self._finish()
            except Exception:
                if self.db.in_transaction:
                    self.db.execute("ROLLBACK")
                raise
        return counts

    def candidates(self, *, for_model=False):
        now = self.clock()
        with self._mutex:
            self.db.execute("BEGIN IMMEDIATE")
            try:
                self._purge(now)
                output = []
                for row in self.db.execute("SELECT * FROM observations ORDER BY id"):
                    if for_model and not self.policies[row["source"]].model_processing_permitted:
                        continue
                    if row["availability"] in ("booked", "unavailable"):
                        continue
                    body = json.loads(row["body"])
                    age = (now - datetime.fromisoformat(row["observed_at"])).total_seconds()
                    if age > 21600:
                        continue
                    # Stored expiry can shorten after a policy change.
                    body["permitted_expiry"] = row["expires_at"]
                    output.append(dict(id=row["id"], observation=body,
                                       freshness="recent" if age <= 300 else "unconfirmed" if age <= 900
                                       else "stale" if age <= 3600 else "not_actionable",
                                       executable=False))
                self._finish()
                return output
            except Exception:
                if self.db.in_transaction:
                    self.db.execute("ROLLBACK")
                raise

    def journal(self):
        with self._mutex:
            return [dict(r) for r in self.db.execute("SELECT * FROM journal ORDER BY sequence")]

    def state_list(self, kind):
        with self._mutex:
            self.db.execute("BEGIN IMMEDIATE")
            try:
                self._purge(self.clock())
                rows = [json.loads(row[0]) for row in self.db.execute("SELECT body FROM freight_state WHERE kind=? ORDER BY id", (kind,))]
                self._finish()
                return rows
            except Exception:
                if self.db.in_transaction:
                    self.db.execute("ROLLBACK")
                raise

    def state_get(self, kind, identifier):
        return next((s for s in self.state_list(kind) if s["id"] == identifier), None)

    def state_put(self, kind, identifier, body, expected_version, expires_at=None, event=None):
        """CAS and journal entry commit together under the sole writer lease."""
        with self._mutex:
            self.db.execute("BEGIN IMMEDIATE")
            try:
                self._purge(self.clock())
                previous = self.db.execute("SELECT version FROM freight_state WHERE kind=? AND id=?", (kind, identifier)).fetchone()
                version = previous[0] if previous else 0
                if version != expected_version:
                    raise ValueError("version conflict; reload the current record")
                value = dict(body, id=identifier, version=version + 1)
                self.db.execute("""INSERT INTO freight_state VALUES(?,?,?,?,?) ON CONFLICT(kind,id)
                    DO UPDATE SET version=excluded.version,body=excluded.body,expires_at=excluded.expires_at""",
                    (kind, identifier, version + 1, canonical(value), expires_at))
                self._event(event or kind + ".updated", identifier, version=version + 1)
                self._finish()
                return value
            except Exception:
                if self.db.in_transaction:
                    self.db.execute("ROLLBACK")
                raise
