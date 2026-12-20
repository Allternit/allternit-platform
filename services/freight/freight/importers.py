"""No live access. Email accepts an explicit structured JSON attachment only."""
import csv
import io
import json
from email import policy
from email.parser import BytesParser

from .contracts import ImportBatch

MAX_BYTES = 8 * 1024 * 1024


def parse_import(data: bytes, method: str) -> ImportBatch:
    if len(data) > MAX_BYTES:
        raise ValueError("import exceeds 8 MiB")
    if method in ("fixture", "manual_json"):
        batch = ImportBatch.model_validate_json(data)
        if batch.method != method:
            raise ValueError("batch method differs from selected adapter")
        return batch
    if method == "manual_csv":
        rows = list(csv.DictReader(io.StringIO(data.decode("utf-8-sig"))))
        required = {"source", "external_id", "observed_at", "permitted_expiry", "reference", "query_scope", "payload_json"}
        if not rows or not required.issubset(rows[0]):
            raise ValueError("CSV requires the documented observation columns")
        observations = []
        for row in rows:
            payload = json.loads(row.pop("payload_json"))
            availability = row.pop("availability", "unknown") or "unknown"
            observations.append(dict(**row, availability=availability, payload=payload))
        return ImportBatch(method=method, completeness="unknown", observations=observations)
    if method == "manual_email":
        message = BytesParser(policy=policy.default).parsebytes(data)
        attachments = [p for p in message.iter_attachments() if p.get_content_type() == "application/json"]
        if len(attachments) != 1:
            raise ValueError("email must contain exactly one application/json attachment")
        batch = ImportBatch.model_validate_json(attachments[0].get_payload(decode=True))
        if batch.method != "manual_email":
            raise ValueError("email attachment must declare manual_email")
        return batch
    raise PermissionError("live or unknown adapter is disabled")
