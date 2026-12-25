#!/usr/bin/env python3
"""Checks the bundled shortcuts against the catalog. Fails when an action in the catalog has
no branch, when any way through a shortcut ends without returning a result, when a step reads
a value that is not set at that point, or when a signed file is missing or older than its
source. It cannot tell whether an iPhone knows an action: that needs the iPhone."""
import hashlib, json, pathlib, plistlib, sys

IOS = pathlib.Path(__file__).resolve().parent.parent
DIR = IOS / "Resources" / "Shortcuts"
CONDITIONAL, REPEAT, EXIT = (f"is.workflow.actions.{x}" for x in ("conditional", "repeat.each", "exit"))
RETURN = "com.allternit.mobile.ReturnShortcutResultIntent"
MESSAGES = ("Allternit Messages Import", "Allternit Send Texts")

def tree(actions):
    """Nested blocks: a block is a list of steps and (opening action, block) pairs."""
    root, stack = [], []
    here = root
    for a in actions:
        p = a["WFWorkflowActionParameters"]
        if a["WFWorkflowActionIdentifier"] in (CONDITIONAL, REPEAT):
            if p["WFControlFlowMode"] == 0:
                block = []
                here.append((a, block)); stack.append((p["GroupingIdentifier"], here)); here = block
            else:
                group, here = stack.pop()
                assert group == p["GroupingIdentifier"], "blocks are not nested correctly"
        else:
            here.append(a)
    assert not stack, "a block is not closed"
    return root

def outputs(v):
    """Every action output a value reads."""
    if isinstance(v, dict):
        if v.get("Type") == "ActionOutput":
            yield v["OutputUUID"]
        for x in v.values():
            yield from outputs(x)
    elif isinstance(v, list):
        for x in v:
            yield from outputs(x)

def walk(block, known, where, returns):
    """returns: every way through this block, and through each If in it, must end with a result."""
    known = set(known)
    for i, item in enumerate(block):
        a, inner = item if isinstance(item, tuple) else (item, None)
        p = a["WFWorkflowActionParameters"]
        missing = set(outputs(p)) - known
        assert not missing, f"{where}: {a['WFWorkflowActionIdentifier']} reads a value that is not set"
        if inner is None:
            known.add(p["UUID"])
            assert a["WFWorkflowActionIdentifier"] != EXIT or i == len(block) - 1, f"{where}: steps after the end"
        else:
            walk(inner, known, f"{where} > {p.get('WFConditionalActionString', 'if')}", returns)
    if returns:
        ids = [x["WFWorkflowActionIdentifier"] if isinstance(x, dict) else None for x in block[-2:]]
        assert ids == [RETURN, EXIT], f"{where}: ends without returning a result"
        done = block[-2]["WFWorkflowActionParameters"]
        assert done["result"]["Value"]["string"] and list(outputs(done["requestId"])), f"{where}: empty result or no request id"

def check(name, workflow, action_ids):
    root = tree(workflow["WFWorkflowActions"])
    uuids = [a["WFWorkflowActionParameters"]["UUID"] for a in workflow["WFWorkflowActions"]]
    assert len(uuids) == len(set(uuids)), f"{name}: an id is used twice"
    walk(root, (), name, returns=action_ids is not None)
    if action_ids is not None:
        branches = [x[0]["WFWorkflowActionParameters"].get("WFConditionalActionString") for x in root if isinstance(x, tuple)]
        assert branches == action_ids, f"{name}: branches and catalog differ: {set(branches) ^ set(action_ids)}"

def main():
    catalog = json.loads((IOS / "Core/Device/phone-actions-catalog.json").read_text())
    want = {catalog["actions"]["name"]: [a["id"] for a in catalog["actions"]["actions"]]}
    want |= {a["shortcut"]: [i["id"] for i in a["intents"]] for a in catalog["apps"]}
    want |= {m: None for m in MESSAGES}
    manifest = DIR / "signed-sources.plist"
    signed = plistlib.loads(manifest.read_bytes()) if manifest.exists() else {}
    failed = 0
    for name, ids in want.items():
        try:
            source = (DIR / f"{name}.shortcut.plist").read_bytes()
            check(name, plistlib.loads(source), ids)
            assert (DIR / f"{name}.shortcut").read_bytes()[:4] == b"AEA1", f"{name}: not a signed shortcut"
            assert signed.get(name) == hashlib.sha256(source).hexdigest(), f"{name}: signed from an older source"
        except (AssertionError, OSError) as e:
            failed += 1
            print("FAIL", e)
    extra = {f.name.removesuffix(".shortcut") for f in DIR.glob("*.shortcut")} - set(want)
    if extra:
        failed += 1
        print("FAIL files with no catalog entry:", sorted(extra))
    print(f"{len(want)} shortcuts, {sum(len(i or []) for i in want.values())} actions, {failed} failed")
    return failed

if __name__ == "__main__":
    sys.exit(1 if main() else 0)
