"""Policy-only discovery decisions. This module never opens a provider or sends a query."""
from datetime import datetime, timedelta
from .cache import digest

INTERVALS = {"AVAILABLE_TOMORROW": 14400, "AVAILABLE_WITHIN_6H": 3600, "AVAILABLE_WITHIN_2H": 600,
             "EMPTY_SEEKING": 180, "PARTIAL_SEEKING": 900, "FULL_IN_TRANSIT": 3600, "NEAR_FINAL_DROP": 300}


def decide(service, request):
    with service._operations:
        return _decide(service, request)


def _decide(service, request):
    cache = service.cache
    now = cache.clock()
    intent = request.intent
    policy = cache.policies.get(intent.source)
    key = "pulse-" + digest([intent.source, intent.region.strip().casefold(), intent.equipment,
                             sorted(intent.vehicle_ids), intent.permission_profile])[:32]
    prior = cache.state_get("pulse", key)
    status, due = "dry_run_ready", None
    if not policy:
        status = "denied"
    elif request.vehicle_state == "OFF_DUTY":
        status = "off_duty"
    elif intent.deadline <= now or intent.horizon_end <= now:
        status = "expired"
    elif request.resume_after_review and not (request.review_evidence or "").strip():
        raise ValueError("operator review evidence is required to resume a paused source")
    elif request.source_error == "auth_challenge" or (prior and prior.get("paused") and not request.resume_after_review):
        status = "human_intervention_required"
    elif request.trigger == "timer" and not policy.polling_permitted:
        status = "polling_denied"
    elif policy.query_budget_per_hour == 0:
        status = "quota_denied"
    else:
        source_rows = [p for p in cache.state_list("pulse") if p["source"] == intent.source]
        recent = [datetime.fromisoformat(t) for p in source_rows for t in p.get("simulated_queries", [])
                  if datetime.fromisoformat(t) > now - timedelta(hours=1)]
        due_at = datetime.fromisoformat(prior["next_due_at"]) if prior and prior.get("next_due_at") else None
        if len(recent) >= policy.query_budget_per_hour:
            status = "quota_denied"
        elif request.source_error == "transient":
            status = "backoff"
            due = now + timedelta(seconds=min(3600, 30 * 2 ** min(7, prior.get("failures", 0) if prior else 0)))
        elif due_at and due_at > now and request.trigger == "timer":
            status = "coalesced"
            due = due_at
        else:
            due = now + timedelta(seconds=INTERVALS[request.vehicle_state])
    queries = [t for t in (prior or {}).get("simulated_queries", []) if datetime.fromisoformat(t) > now - timedelta(hours=1)]
    if status == "dry_run_ready":
        queries.append(now.isoformat())
    data = dict(source=intent.source, source_names=[intent.source] if policy else [], region=intent.region,
                vehicle_ids=intent.vehicle_ids, status=status, dry_run=True, queries_executed=0,
                simulated_queries=queries, next_due_at=due.isoformat() if due else None,
                paused=status == "human_intervention_required", failures=(prior or {}).get("failures", 0) + 1 if status == "backoff" else 0,
                requested_at=now.isoformat(), intent_keys=sorted(set((prior or {}).get("intent_keys", []) + [intent.dedupe_key])))
    return cache.state_put("pulse", key, data, prior["version"] if prior else 0,
                           (now + timedelta(hours=6)).isoformat(), "pulse.dry_run_" + status)
