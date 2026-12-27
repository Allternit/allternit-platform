#!/usr/bin/env python3
"""Checks the bundled shortcuts against the catalog. Fails when an action in the catalog has
no branch, when any way through a shortcut ends without returning a result, when a step reads
a value that is not set at that point, when anything but request_id is taken from the
shortcut's input, or when a signed file is missing or older than its source. It cannot tell whether an iPhone knows an action: that needs the iPhone."""
import hashlib, json, pathlib, plistlib, sys

IOS = pathlib.Path(__file__).resolve().parent.parent
DIR = IOS / "Resources" / "Shortcuts"
CONDITIONAL, REPEAT, EXIT = (f"is.workflow.actions.{x}" for x in ("conditional", "repeat.each", "exit"))
RETURN = "com.allternit.mobile.ReturnShortcutResultIntent"
FETCH = "com.allternit.mobile.GetShortcutRequestIntent"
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

def reads_input(v):
    if isinstance(v, dict):
        return v.get("Type") == "ExtensionInput" or any(map(reads_input, v.values()))
    return isinstance(v, list) and any(map(reads_input, v))

def check_request(name, root):
    """Anyone can run a shortcut with an input of their own. So: read request_id, fetch the
    request from the app, stop when it is empty; no other step may read the input. Returns
    the block that stops."""
    assert len(root) > 5 and [isinstance(x, tuple) for x in root[:5]] == [False] * 4 + [True], f"{name}: does not start with the fetch"
    read, get, fetch, test = root[:4]
    stop_if, stop = root[4]
    p = lambda a: a["WFWorkflowActionParameters"]
    ids = [a["WFWorkflowActionIdentifier"] for a in (read, get, fetch, test)]
    assert ids == ["is.workflow.actions.detect.dictionary", "is.workflow.actions.getvalueforkey", FETCH,
                   "is.workflow.actions.text.match"], f"{name}: does not start with the fetch"
    assert p(get)["WFDictionaryKey"] == "request_id" and list(outputs(p(get))) == [p(read)["UUID"]], f"{name}: reads something other than request_id"
    assert p(fetch)["shortcut"] == name and list(outputs(p(fetch))) == [p(get)["UUID"]], f"{name}: fetches with the wrong name or id"
    assert p(test)["WFMatchTextPattern"] == r"\S" and list(outputs(p(test))) == [p(fetch)["UUID"]], f"{name}: does not test the fetched request"
    assert (p(stop_if)["WFCondition"] == 101 and list(outputs(p(stop_if))) == [p(test)["UUID"]]
            and [x["WFWorkflowActionIdentifier"] for x in stop] == [EXIT] and "WFResult" not in p(stop[0])), \
        f"{name}: does not stop on an empty request"
    return stop

def check_input(name, actions):
    """The input reaches the first step, request_id reaches the fetch and Return's request
    field, and nothing else."""
    read, get = (a["WFWorkflowActionParameters"]["UUID"] for a in actions[:2])
    for i, a in enumerate(actions):
        id, p = a["WFWorkflowActionIdentifier"], a["WFWorkflowActionParameters"]
        assert i == 0 or not reads_input(p), f"{name}: step {i + 1}, {id}, reads the shortcut input"
        assert i == 1 or read not in outputs(p), f"{name}: step {i + 1}, {id}, reads the shortcut input"
        rest = {k: v for k, v in p.items() if not (id in (FETCH, RETURN) and k == "requestId")}
        assert get not in outputs(rest), f"{name}: step {i + 1}, {id}, uses request_id"

def walk(block, known, where, returns, stop=None):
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
            walk(inner, known, f"{where} > {p.get('WFConditionalActionString', 'if')}", returns and inner is not stop)
    if returns:
        ids = [x["WFWorkflowActionIdentifier"] if isinstance(x, dict) else None for x in block[-2:]]
        assert ids == [RETURN, EXIT], f"{where}: ends without returning a result"
        done = block[-2]["WFWorkflowActionParameters"]
        assert done["result"]["Value"]["string"] and list(outputs(done["requestId"])), f"{where}: empty result or no request id"

def check(name, workflow, action_ids):
    root = tree(workflow["WFWorkflowActions"])
    uuids = [a["WFWorkflowActionParameters"]["UUID"] for a in workflow["WFWorkflowActions"]]
    assert len(uuids) == len(set(uuids)), f"{name}: an id is used twice"
    stop = None
    if action_ids is None:
        assert not reads_input(workflow["WFWorkflowActions"]), f"{name}: reads the shortcut input"
    else:
        stop = check_request(name, root)
        check_input(name, workflow["WFWorkflowActions"])
    walk(root, (), name, action_ids is not None, stop)
    if action_ids is not None:
        branches = [x[0]["WFWorkflowActionParameters"].get("WFConditionalActionString") for x in root if isinstance(x, tuple) and x[1] is not stop]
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
