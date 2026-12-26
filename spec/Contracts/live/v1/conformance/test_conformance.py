"""Conformance tests for the Allternit Live run contract live_run.v1.

Contract: handoffs/allternit-live-2026-12-19/CONTRACT.md. Schema: ../LiveRun.schema.json.
Examples: ../examples/{valid,invalid}-<what>.json, where <what> picks the $def:
  command-* -> LiveRunCommand, event-* -> LiveRunChanged, relay* -> LiveRunRelay, else LiveRun.
The Rust types (cmd/allternit-api/src/live_run.rs) round-trip the same valid files.

Run: uvx --with jsonschema --with rfc3339-validator pytest spec/Contracts/live/v1/conformance -q
"""
import glob
import json
import os

import pytest
from jsonschema import Draft202012Validator

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCHEMA_PATH = os.path.join(ROOT, "LiveRun.schema.json")
EXAMPLES = os.path.join(ROOT, "examples")


def load(path):
    with open(path) as f:
        return json.load(f)


SCHEMA = load(SCHEMA_PATH)


def def_for(filename):
    what = filename.split("-", 1)[1]
    if what.startswith("command-"):
        return "LiveRunCommand"
    if what.startswith("event-"):
        return "LiveRunChanged"
    if what.startswith("relay"):
        return "LiveRunRelay"
    return "LiveRun"


def validator(name):
    schema = dict(SCHEMA)
    schema["$ref"] = f"#/$defs/{name}"
    return Draft202012Validator(schema, format_checker=Draft202012Validator.FORMAT_CHECKER)


def errors(path):
    name = def_for(os.path.basename(path))
    return list(validator(name).iter_errors(load(path)))


VALID = sorted(glob.glob(os.path.join(EXAMPLES, "valid-*.json")))
INVALID = sorted(glob.glob(os.path.join(EXAMPLES, "invalid-*.json")))


def test_schema_is_valid_2020_12():
    Draft202012Validator.check_schema(SCHEMA)
    assert SCHEMA["$id"] == "https://schemas.allternit.com/live/1.2.0/LiveRun.schema.json"


def test_required_examples_exist():
    names = {os.path.basename(p) for p in VALID}
    for required in (
        "valid-working-here-3-actors.json",
        "valid-own-screen.json",
        "valid-needs-you.json",
        "valid-done-3-results.json",
    ):
        assert required in names
    assert len(INVALID) >= 2
    # one valid example per command
    commands = {load(p)["command"] for p in VALID if def_for(os.path.basename(p)) == "LiveRunCommand"}
    assert commands == {"start", "steer", "stop", "set_display", "answer", "result_action", "human"}


@pytest.mark.parametrize("path", VALID, ids=os.path.basename)
def test_valid_examples_pass(path):
    assert errors(path) == []


@pytest.mark.parametrize("path", INVALID, ids=os.path.basename)
def test_invalid_examples_fail(path):
    assert errors(path) != []


def test_done_example_has_three_results_and_working_has_three_actors():
    assert len(load(os.path.join(EXAMPLES, "valid-done-3-results.json"))["results"]) == 3
    assert len(load(os.path.join(EXAMPLES, "valid-working-here-3-actors.json"))["actors"]) == 3


def test_ledger_and_relay_never_carry_transcript():
    # CONTRACT.md 5: voice.partial lives only on the local live stream.
    event = load(os.path.join(EXAMPLES, "valid-event-changed.json"))
    assert "partial" not in event["run"]["voice"]
    relay_props = set(SCHEMA["$defs"]["LiveRunRelay"]["properties"])
    assert relay_props == {"v", "runId", "state", "actorCount", "needsYouCount", "needsYouTitle", "updatedAt"}
