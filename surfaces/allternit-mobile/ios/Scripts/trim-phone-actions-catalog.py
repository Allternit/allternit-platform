"""Trim the phone-actions research to what the iOS app and its shortcuts need (contract 7.2).

Usage: python3 Scripts/trim-phone-actions-catalog.py <research folder>
Source: archive/handoffs/2026-11/phone-use-2026-11-16 (phone-actions-catalog.json and
from-apps/*.json, read from the App Store packages).

Writes two files:
- Core/Device/phone-actions-catalog.json: what the app shows and what a bot may ask for.
  Plain names, internal actions left out. Every action listed has a branch in its shortcut.
- Resources/Shortcuts/app-facts.plist: bundle ids, Team IDs, inputs and links that
  tools/make-shortcut-sources.py builds the shortcuts from. Not shipped in the app.

Nothing here is guessed: intent ids and input names come from the packages. A Team ID or
input that is not known stays out (see TEAMS).
"""
import json, pathlib, plistlib, re, sys

IOS = pathlib.Path(__file__).resolve().parent.parent

RULES = [
    ("send", r"^(send|reply|post|message|call)\b"),
    ("create", r"^(create|add|new|log)\b"),
    ("open", r"^open\b"),
    ("search", r"^(find|search)\b"),
    ("read", r"^(get|show|read)\b"),
    ("control", r"^(play|pause|toggle|set|start|stop)\b"),
]

def kind_of(title):
    t = title.strip().lower()
    return next((k for k, rx in RULES if re.search(rx, t)), "other")

# Built-in Apple actions the "Allternit Actions" shortcut dispatches on (JSON `action`).
ACTIONS = [
    ("messages.send", "Send a message", "send", ["to", "text"]),
    ("mail.send", "Send an email", "send", ["to", "subject", "body"]),
    ("phone.call", "Call a number", "send", ["to"]),
    ("facetime.call", "FaceTime someone", "send", ["to"]),
    ("notes.create", "Create a note", "create", ["title", "body"]),
    ("reminders.create", "Add a reminder", "create", ["title", "due"]),
    ("calendar.create", "Add a calendar event", "create", ["title", "start", "end"]),
    ("maps.directions", "Get directions", "open", ["to", "mode"]),
    ("music.play", "Play music", "control", ["query"]),
    ("music.pause", "Pause music", "control", []),
    ("photos.latest", "Get latest photos", "read", ["count"]),
    ("files.save", "Save a file", "create", ["name", "text"]),
    ("safari.open", "Open a web page", "open", ["url"]),
    ("translate.text", "Translate text", "other", ["text", "to"]),
    ("clipboard.get", "Get the clipboard", "read", []),
    ("clipboard.set", "Set the clipboard", "control", ["text"]),
    ("focus.set", "Set a Focus", "control", ["focus", "on"]),
    ("wifi.set", "Turn Wi-Fi on or off", "control", ["on"]),
    ("bluetooth.set", "Turn Bluetooth on or off", "control", ["on"]),
    ("low_power.set", "Turn Low Power Mode on or off", "control", ["on"]),
    ("brightness.set", "Set screen brightness", "control", ["level"]),
    ("volume.set", "Set volume", "control", ["level"]),
    ("flashlight.set", "Turn the flashlight on or off", "control", ["on"]),
    ("dnd.set", "Turn Do Not Disturb on or off", "control", ["on"]),
    ("alarm.create", "Set an alarm", "create", ["time", "label"]),
    ("timer.start", "Start a timer", "control", ["seconds"]),
    ("health.log", "Log a health sample", "create", ["type", "value"]),
    ("weather.get", "Get the weather", "read", ["place"]),
    ("wallet.open", "Open Wallet", "open", ["pass"]),
]

# Apple Team IDs, from each publisher's own apple-app-site-association file (2026-12-25),
# which lists <App ID prefix>.<bundle id>. Where a file lists several prefixes or an old
# one, the value used by the same publisher's other store apps or by Apple's own Shortcuts
# data was taken; the reason for each is in the internal status file. NetSuite publishes
# none, so it has no entry and its shortcut carries no Team ID.
GOOGLE, MICROSOFT, ZOHO = "EQHXZ8M8AV", "SGGM6D27TK", "TZ824L8Y37"
TEAMS = {
    "chatgpt": "2DC432GLL2", "claude": "Q6L2SF6YDW", "gemini": GOOGLE, "grok": "N66CZ3Y3BX",
    "kimi": "2J9472RW75", "copilot": MICROSOFT, "perplexity": "7S8W4W365S", "slack": "BQR82RBBHL",
    "discord": "53Q6R32WPB", "microsoftteams": MICROSOFT, "whatsapp": "57T9237FN3",
    "webex": "DE8Y96K9QP", "dialpad": "9V29MQSZ9M", "instagram": "MH9GU9K5PX",
    "facebook": "V9WTTPBFK9", "linkedin": "8AXPVS6C36", "tiktok": "MJ797D8U6F",
    "snapchat": "3MY7A92V5W", "gmail": GOOGLE, "outlook": MICROSOFT, "zohomail": ZOHO,
    "notion": "LBQJ96FQ8D", "excel": MICROSOFT, "airtable": "E22RZMX62E", "google_drive": GOOGLE,
    "onedrive": MICROSOFT, "egnyte": "V24NUWK9QX", "asana": "A679L395M8", "clickup": "5RJWFAUGXQ",
    "jira": "UPXU4CQZ5P", "linear": "7VZ2S3V9RV", "monday": "XWKDRVV69Q", "trello": "E398N47F4R",
    "wrike": "BD3YL53XT4", "todoist": "S3DD273774", "ticktick": "75TY9UT8AY", "zoom": "BJ4HAAB9B3",
    "hubspot": "8GM8MSGSK8", "salesforce": "62J96EUJ9N", "pipedrive": "TCHK5AU8YK", "zoho": ZOHO,
    "quickbooks": "G4SSPX3CBL", "ynab": "GJY99FW4E6", "ramp": "74D5D3RXX2", "stripe": "Y28TH9SHX7",
    "shopify": "A7XGC83MZE", "gusto": "3MFQR4WT9F", "bamboohr": "FR6B89YK77",
    "pagerduty": "CFE964FU5F", "datadog": "JKFCB4CN7C", "servicenow": "AS2BZHDV7Q",
    "bitwarden": "LTZ2PFU5D6", "spotify": "2FNC3A47ZF", "googlephotos": GOOGLE,
    "googlemaps": GOOGLE, "strava": "5Y955GXQC4", "harvest": "68MH8658M5",
}

# Internal, debug and widget actions that slipped through isDiscoverable, by cleaned title.
HIDE = re.compile(
    r"background|simulate|responsive view|tap display|widget|configuration|affinity|warmup|^GYL|live activity"
    r"|send feedback|upgrade plan|voice toggle|^select transaction|^disconnect$|switch tabs|destination|user id"
    r"|^refresh$|^get meeting setting|user-created|system end|^send email|send message|no keyboard|^message ", re.I)
FIX = {
    "Conv mode with Gemini": "Start a conversation with Gemini",
    "Get Linked In feed updates": "Get LinkedIn feed updates",
    "Ask intuit AI": "Ask Intuit AI",
    "Slackbot voice": "Talk to Slackbot",
    "CheckIn habit": "Check in a habit",
    "Todays meetings": "Today's meetings",
    "View plan my day": "Plan my day",
    "Create meeting note shortcut": "Create meeting note",
    "Ask copilot": "Ask Copilot",
    "Start agent conversation": "Start an agent conversation",
    "Create page without open": "Create page",
    "Open": "Open Facebook",
    "Open codex": "Open Codex",
    "Open agentforce": "Open Agentforce",
    "Open agentforce transcribing": "Talk to Agentforce",
    "Open sidekick": "Open Sidekick",
    "Start breeze voice chat": "Start Breeze voice chat",
    "Logout all accounts": "Log out all accounts",
    "Check on call status": "Check on-call status",
    "Get meeting url": "Get meeting URL",
    "Set co host": "Set co-host",
    "Revoke co host": "Revoke co-host",
    "View todays meetings": "View today's meetings",
}
# Inputs only the app itself fills in (analytics, widget state).
INTERNAL_INPUTS = {"source", "referrerValue", "showError", "playbackAttributes", "warmupAudioQueueResult",
                   "suggestedMemo", "widgetKind", "family", "splitSubCategoryIntentEntities"}
# A picture or file cannot travel in the JSON input. A needed picture is picked on the
# iPhone (PICK); an optional file is left out.
FILE_INPUTS = {"image", "photo", "attachments", "receipt"}
# Inputs the package marks as not optional but that carry a default in the app (switches,
# modes, lists). They are passed when given and never demanded.
HAS_DEFAULT = {"newChat", "continuous", "useSearchGPT", "temporaryChat", "startDictation", "createTask", "modelMode",
               "launchMode", "isPinned", "isFavorite", "operation", "state", "audioOff", "videoOff", "passcode",
               "endMeeting", "webinarAttendeesOnly", "raiseMode", "role", "mode", "allowToTalk", "inflowOrOutflow",
               "labels", "priority", "taskType", "duration", "workspace", "user", "database", "organization",
               "viewMode", "type", "filter", "surface", "editAction"}

def link(id, title, url=None, need=(), extra=()):
    """An action through a link the app's own site or research documents; no url = just open the app."""
    f = {"how": "link" if url else "open", "need": list(need), "extra": list(extra)}
    if url:
        f["url"] = url
    return (id, title, f)

def siri(cls, title, need=(), extra=(), issue=False):
    """A SiriKit custom intent the package marks as configurable in Shortcuts.
    issue: Jira wants an issue, so its key goes through Get Issue first."""
    f = {"how": "siri", "need": list(need), "extra": list(extra)}
    if issue:
        f["issue"] = True
    return (cls, title, f)

# The apps with no App Intent. Links: paths the app claims in its apple-app-site-association,
# or a scheme from the research. `link.*` ids are ours, not Apple intent ids.
# INAddTasksIntent and the workout intents answer Siri only and are not Shortcuts actions.
NO_INTENT = {
    "gmail": [link("link.compose", "Open an email draft", "googlegmail:///co?to={to}&subject={subject}&body={body}", extra=["to", "subject", "body"])],
    "google_drive": [
        link("link.search", "Search in Drive", "https://drive.google.com/drive/search?q={query}", ["query"]),
        link("link.recent", "Open recent files", "https://drive.google.com/drive/recent"),
        link("link.shared", "Open files shared with me", "https://drive.google.com/drive/shared-with-me"),
        link("link.starred", "Open starred files", "https://drive.google.com/drive/starred")],
    "onedrive": [],
    "asana": [
        siri("CreateTaskViaShortcutsIntent", "Create a task", ["taskName"], ["dueDate"]),
        link("link.my_tasks", "Open my tasks", "https://app.asana.com/-/my_tasks"),
        link("link.inbox", "Open the inbox", "https://app.asana.com/-/inbox")],
    "clickup": [],
    "jira": [
        siri("CreateIssueIntent", "Create an issue", ["project", "issueType", "summary"], ["account", "site"]),
        siri("GetIssueIntent", "Get an issue", ["issueKey"], ["account", "site"]),
        siri("OpenIssueIntent", "Open an issue", ["issueKey"], issue=True),
        siri("PostCommentIntent", "Post a comment", ["issueKey", "comment"], issue=True),
        siri("LogWorkIntent", "Log work", ["issueKey", "timeSpent"], ["startedAt", "comment"], issue=True),
        siri("GetIssueFieldIntent", "Get an issue field", ["issueKey", "fieldName"], issue=True),
        siri("RunJQLIntent", "Search with JQL", ["jqlQuery"], ["account", "site"])],
    "trello": [
        link("link.board", "Open a board", "https://trello.com/b/{board}", ["board"]),
        link("link.card", "Open a card", "https://trello.com/c/{card}", ["card"])],
    "wrike": [siri(f"WRKOpen{n}Intent", f"Open {t}") for n, t in [
        ("MyTodo", "my to-do list"), ("Inbox", "the inbox"), ("Dashboards", "dashboards"), ("Browse", "browse"),
        ("Requests", "requests"), ("Timesheet", "the timesheet"), ("Reports", "reports"),
        ("Starred", "starred items"), ("Highlights", "highlights")]],
    "datadog": [
        link("link.dashboards", "Open dashboards", "https://app.datadoghq.com/dashboard/lists"),
        link("link.monitors", "Open monitors", "https://app.datadoghq.com/monitors/manage"),
        link("link.incidents", "Open incidents", "https://app.datadoghq.com/incidents"),
        link("link.on_call", "Open on-call", "https://app.datadoghq.com/on-call")],
    "strava": [
        link("link.record", "Open the record screen", "strava://record"),
        link("link.feed", "Open the feed", "https://www.strava.com/dashboard")],
    "harvest": [],
}

def spaced(t):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])", " ", t)

def plain_title(intent, app):
    """The person-facing name. Untranslated string keys fall back to the intent id."""
    t = intent["title"] or ""
    if not t or t[0] == "{" or not re.search(r"\s", t) and (
            re.search(r"[_.$%@{]|[a-z][A-Z]", t) or not re.search("[aeiouy]", t.split()[0].lower()[1:])):
        t = spaced(re.sub(r"(App)?Intent(V?\d+)?$", "", intent["id"].split(".")[-1]).replace("_", " "))
    words = re.sub(r"\s*\(.*?\)", "", t).strip().split()
    if not words:
        return app
    keep = lambda w: w.lower() in app.lower() or w.isupper() or not w[1:].islower()
    t = " ".join([words[0][0].upper() + words[0][1:]] + [w if keep(w) else w.lower() for w in words[1:]])
    t = re.sub(r"^(ZM|TT|FG) ", "", t)
    t = FIX.get(t, t)
    return t[0].upper() + t[1:]

def intent_facts(raw):
    f = {"how": "intent", "need": [], "extra": []}
    for p in raw["params"]:
        n = p["name"]
        if n in INTERNAL_INPUTS:
            continue
        if n in FILE_INPUTS:
            if p["optional"] is False and n in ("image", "photo"):
                f["pick"] = n
            continue
        f["need" if p["optional"] is False and n not in HAS_DEFAULT else "extra"].append(n)
    return f

def main(src):
    research = json.load(open(src / "phone-actions-catalog.json"))
    apps, facts, hidden = [], {}, []
    for a in research["apps"]:
        ios = a.get("ios", {})
        usable = [i for i in ios.get("appIntents", []) if i.get("isDiscoverable") is not False]
        if not usable and a["id"] not in NO_INTENT:
            continue
        name, by_title = a["name"], {}
        package = next(p for p in json.load(open(src / "from-apps" / f"{a['id']}.json"))["packages"] if "error" not in p)
        # The package's own spelling: the catalog has com.ticktick.task for com.TickTick.task.
        bundle = next(b["bundleId"] for b in package["bundles"] if b["path"] == "Info.plist")
        raw = {}
        for i in package["appIntents"]:
            if i["id"] not in raw or len(i["params"]) > len(raw[i["id"]]["params"]):
                raw[i["id"]] = i
        for i in usable:
            title = plain_title(i, name)
            if HIDE.search(title):
                hidden.append(f"{name}: {title}")
                continue
            # A Control Center twin has the same name as the full action: keep the fuller one.
            if title in by_title and len(raw[by_title[title][0]]["params"]) >= len(raw[i["id"]]["params"]):
                continue
            by_title[title] = (i["id"], intent_facts(raw[i["id"]]), bool(i.get("opensApp")))
        rows = [(id, t, f, o) for t, (id, f, o) in by_title.items()]
        if not rows:
            rows = [(id, t, f, f["how"] != "siri" or t.startswith("Open")) for id, t, f in
                    NO_INTENT.get(a["id"], []) + [link("link.open", f"Open {name}")]]
        apps.append({
            "id": a["id"], "name": name, "category": a.get("category", ""),
            "shortcut": f"Allternit {name}", "link": None,
            "intents": [{"id": id, "title": t, "kind": kind_of(t), "params": f["need"] + f["extra"], "opensApp": o}
                        for id, t, f, o in rows],
            "web": [],
        })
        facts[a["id"]] = {"name": name, "bundleId": bundle, "actions": {id: f for id, _, f, _ in rows}}
        if a["id"] in TEAMS:
            facts[a["id"]]["teamId"] = TEAMS[a["id"]]
    out = {
        "built": research["built"],
        "note": "Generated by Scripts/trim-phone-actions-catalog.py from the 2026-11-16 Phone Use research. Every action here has a branch in its bundled shortcut. `link` is an optional iCloud link; without one the app offers the bundled file.",
        "actions": {"name": "Allternit Actions", "link": None,
                    "actions": [{"id": i, "title": t, "kind": k, "params": p} for i, t, k, p in ACTIONS]},
        "apps": apps,
    }
    (IOS / "Core/Device/phone-actions-catalog.json").write_text(json.dumps(out, indent=1, ensure_ascii=False) + "\n")
    with open(IOS / "Resources/Shortcuts/app-facts.plist", "wb") as f:
        plistlib.dump(facts, f)
    print(f"apps={len(apps)} actions={sum(len(x['intents']) for x in apps)} hidden={len(hidden)}")
    return hidden

if __name__ == "__main__":
    main(pathlib.Path(sys.argv[1]))
