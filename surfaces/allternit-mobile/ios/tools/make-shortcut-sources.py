#!/usr/bin/env python3
"""Writes the unsigned Shortcut sources into Resources/Shortcuts/*.shortcut.plist.
Run, then tools/sign-shortcuts.sh. Action identifiers marked UNVERIFIED must be
confirmed on a device (a wrong id shows as an empty action, not a crash)."""
import plistlib, uuid, pathlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "Resources" / "Shortcuts"
BUNDLE = "com.allternit.mobile"
TEAM = "MQ85968PQP"

def u(): return str(uuid.uuid4()).upper()

def app_intent(name, params, out_uuid=None):
    p = dict(params)
    p["AppIntentDescriptor"] = {"AppIntentIdentifier": name, "BundleIdentifier": BUNDLE,
                                "Name": "Allternit", "TeamIdentifier": TEAM}
    p["UUID"] = out_uuid or u()
    return {"WFWorkflowActionIdentifier": f"{BUNDLE}.{name}", "WFWorkflowActionParameters": p}

def var(uuid_, name, agg=None):
    v = {"Value": {"OutputUUID": uuid_, "OutputName": name, "Type": "ActionOutput"},
         "WFSerializationType": "WFTextTokenAttachment"}
    return v

def tokenstr(uuid_, name):
    return {"Value": {"string": "￼", "attachmentsByRange": {"{0, 1}": {
        "OutputUUID": uuid_, "OutputName": name, "Type": "ActionOutput"}}},
        "WFSerializationType": "WFTextTokenString"}

def wf(actions, icon=4282601983):
    return {"WFWorkflowClientVersion": "2900", "WFWorkflowMinimumClientVersion": 900,
            "WFWorkflowMinimumClientVersionString": "900", "WFWorkflowTypes": [],
            "WFWorkflowIcon": {"WFWorkflowIconStartColor": icon, "WFWorkflowIconGlyphNumber": 59511},
            "WFWorkflowInputContentItemClasses": [], "WFWorkflowImportQuestions": [],
            "WFWorkflowActions": actions}

# 1. Allternit Messages Import
find = u()
find_action = {"WFWorkflowActionIdentifier": "is.workflow.actions.searchmessages",  # UNVERIFIED id
               "WFWorkflowActionParameters": {"UUID": find, "WFContentItemSortProperty": "Date",
               "WFContentItemSortOrder": "Latest First", "WFContentItemLimitEnabled": False}}
imp = app_intent("ImportMessagesIntent", {"text": tokenstr(find, "Messages")})
import_wf = wf([find_action, imp])

# 2. Allternit Send Texts
g, d, items_loop = u(), u(), u()
get = app_intent("GetPendingSendsIntent", {}, g)
dic = {"WFWorkflowActionIdentifier": "is.workflow.actions.detect.dictionary",
       "WFWorkflowActionParameters": {"UUID": d, "WFInput": var(g, "Texts to Send")}}
grp = u()
rep_start = {"WFWorkflowActionIdentifier": "is.workflow.actions.repeat.each",
             "WFWorkflowActionParameters": {"GroupingIdentifier": grp, "WFControlFlowMode": 0,
                                            "WFInput": var(d, "Dictionary")}}
def getkey(key, uid):
    return {"WFWorkflowActionIdentifier": "is.workflow.actions.getvalueforkey",
            "WFWorkflowActionParameters": {"UUID": uid, "WFDictionaryKey": key,
                "WFInput": {"Value": {"Type": "Variable", "VariableName": "Repeat Item"},
                            "WFSerializationType": "WFTextTokenAttachment"}}}
rid, rrec, rbody = u(), u(), u()
send = {"WFWorkflowActionIdentifier": "is.workflow.actions.sendmessage",
        "WFWorkflowActionParameters": {"ShowWhenRun": False,
            "WFSendMessageContent": tokenstr(rbody, "Dictionary Value"),
            "WFSendMessageActionRecipients": {"Value": {"Type": "ActionOutput", "OutputUUID": rrec,
                "OutputName": "Dictionary Value"}, "WFSerializationType": "WFTextTokenAttachment"}}}
done = app_intent("CompleteSendIntent", {"textId": tokenstr(rid, "Dictionary Value"), "outcome": "sent"})
rep_end = {"WFWorkflowActionIdentifier": "is.workflow.actions.repeat.each",
           "WFWorkflowActionParameters": {"GroupingIdentifier": grp, "WFControlFlowMode": 2}}
send_wf = wf([get, dic, rep_start, getkey("id", rid), getkey("recipient", rrec),
              getkey("body", rbody), send, done, rep_end])

OUT.mkdir(parents=True, exist_ok=True)
for name, w in [("Allternit Messages Import", import_wf), ("Allternit Send Texts", send_wf)]:
    with open(OUT / f"{name}.shortcut.plist", "wb") as f:
        plistlib.dump(w, f, fmt=plistlib.FMT_XML)
    print("wrote", name)
