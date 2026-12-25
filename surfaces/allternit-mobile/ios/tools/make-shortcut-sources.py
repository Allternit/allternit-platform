#!/usr/bin/env python3
"""Writes the unsigned Shortcut sources into Resources/Shortcuts/*.shortcut.plist:
Allternit Actions, one shortcut per catalog app, and the two Messages shortcuts.
Run, then tools/sign-shortcuts.sh, then tools/check-shortcuts.py. The output is
deterministic: ids are derived from names, so a second run changes nothing.

Inputs: Core/Device/phone-actions-catalog.json (names and actions) and
Resources/Shortcuts/app-facts.plist (bundle ids, Team IDs, inputs, links), both written
by Scripts/trim-phone-actions-catalog.py.

Built-in action ids and input keys were checked against the Shortcuts action list of
macOS 27.2 (~/Library/Shortcuts/ToolKit), except those marked UNVERIFIED. A wrong id
shows as an empty action, not a crash, so open each shortcut once on an iPhone."""
import json, pathlib, plistlib, re, uuid

IOS = pathlib.Path(__file__).resolve().parent.parent
OUT = IOS / "Resources" / "Shortcuts"
BUNDLE = "com.allternit.mobile"
TEAM = "MQ85968PQP"
APPLE = "0000000000"  # Team ID Shortcuts writes for Apple's own apps
OBJ = "\ufffc"        # placeholder a variable replaces inside text
A = "is.workflow.actions."

# MARK: - Values

def ref(uid, name="Value"):
    return {"OutputUUID": uid, "OutputName": name, "Type": "ActionOutput"}

INPUT = {"Type": "ExtensionInput"}

def attach(r):
    return {"Value": r, "WFSerializationType": "WFTextTokenAttachment"}

def text(*parts):
    """Text made of strings and refs. Ranges count UTF-16 units, as Shortcuts does."""
    s, at = "", {}
    for p in parts:
        if isinstance(p, dict):
            at["{%d, 1}" % (len(s.encode("utf-16-le")) // 2)] = p
            s += OBJ
        else:
            s += p
    return {"Value": {"string": s, "attachmentsByRange": at}, "WFSerializationType": "WFTextTokenString"}

# MARK: - Builder

class Shortcut:
    """Collects actions. Ids come from the shortcut name, the branch and a counter, so
    adding a branch does not change the others."""

    def __init__(self, name):
        self.name, self.actions, self.scope, self.n = name, [], "start", 0

    def uid(self):
        self.n += 1
        return str(uuid.uuid5(uuid.NAMESPACE_URL, f"allternit-shortcut:{self.name}|{self.scope}|{self.n}")).upper()

    def add(self, action, out="Value", **params):
        """Adds an action and returns a ref to its output."""
        uid = self.uid()
        self.actions.append({"WFWorkflowActionIdentifier": action, "WFWorkflowActionParameters": {**params, "UUID": uid}})
        return ref(uid, out)

    def app_intent(self, intent, bundle, name, team, params, action=None):
        d = {"AppIntentIdentifier": intent, "BundleIdentifier": bundle, "Name": name}
        if team:
            d["TeamIdentifier"] = team
        return self.add(action or f"{bundle}.{intent}", AppIntentDescriptor=d, **params)

    def when(self, r, condition, value=None):
        """Opens an If. Use as `with s.when(...):`."""
        return _If(self, r, condition, value)

    # Dispatch

    def start(self):
        """Any web page or app can run a shortcut with an input of its own. So the only thing
        taken from the input is request_id, and what to do comes from the app, which answers
        once and only for a run it started. No answer: stop, with no result."""
        self.request = self.get(self.add(A + "detect.dictionary", "Dictionary", WFInput=attach(INPUT)), "request_id")
        self.input = self.app_intent("GetShortcutRequestIntent", BUNDLE, "Allternit", TEAM,
                                     {"requestId": text(self.request), "shortcut": self.name})
        # A match, because an empty text may still count as a value.
        with self.when(self.match(r"\S", self.input), EMPTY):
            self.add(A + "exit")
        d = self.add(A + "detect.dictionary", "Dictionary", WFInput=attach(self.input))
        # Through a Text action, so the comparisons below are always text against text.
        self.action = self.add(A + "gettext", "Text", WFTextActionText=text(self.get(d, "action")))
        self.params = self.get(d, "params")

    def get(self, dictionary, key):
        return self.add(A + "getvalueforkey", "Dictionary Value", WFDictionaryKey=key, WFInput=attach(dictionary))

    def param(self, key):
        return self.get(self.params, key)

    def branch(self, action):
        self.scope, self.n = action, 0
        self.current = action
        return self.when(self.action, IS, action)

    # Answers. Each one ends the run.

    def answer(self, result):
        self.app_intent("ReturnShortcutResultIntent", BUNDLE, "Allternit", TEAM,
                        {"result": result, "requestId": text(self.request)})
        self.add(A + "exit")

    def fail(self, error, message, **more):
        self.answer(text(json.dumps({"ok": False, "error": error, "message": message, **more}, ensure_ascii=False)))

    def ok(self, message=None):
        self.answer(text(json.dumps({"ok": True, "action": self.current, **({"message": message} if message else {})},
                                    ensure_ascii=False)))

    def ok_with(self, output):
        """A Dictionary action writes the JSON, so quotes and new lines in the output are safe."""
        item = lambda kind, key, value: {"WFItemType": kind, "WFKey": text(key), "WFValue": value}
        d = self.add(A + "dictionary", "Dictionary", WFItems={
            "Value": {"WFDictionaryFieldValueItems": [
                item(4, "ok", {"Value": True, "WFSerializationType": "WFNumberSubstitutableState"}),
                item(0, "action", text(self.current)),
                item(0, "result", text(output))]},
            "WFSerializationType": "WFDictionaryFieldValue"})
        self.answer(text(d))

    def need(self, key):
        """An input the action cannot do without. A missing one ends the run."""
        v = self.param(key)
        with self.when(v, EMPTY):
            self.fail("bad_params", f"This action needs \"{key}\".", missing=[key])
        return v

    def dictionary(self, pairs):
        return self.add(A + "dictionary", "Dictionary", WFItems={
            "Value": {"WFDictionaryFieldValueItems": [
                {"WFItemType": 0, "WFKey": text(k), "WFValue": text(v)} for k, v in pairs]},
            "WFSerializationType": "WFDictionaryFieldValue"})

    def match(self, pattern, *parts):
        return self.add(A + "text.match", "Matches", WFMatchTextPattern=pattern,
                        WFMatchTextCaseSensitive=False, text=text(*parts))

    def finish(self):
        return {"WFWorkflowClientVersion": "2900", "WFWorkflowMinimumClientVersion": 900,
                "WFWorkflowMinimumClientVersionString": "900", "WFWorkflowTypes": [],
                "WFWorkflowIcon": {"WFWorkflowIconStartColor": 4282601983, "WFWorkflowIconGlyphNumber": 59511},
                "WFWorkflowHasShortcutInputVariables": True,
                "WFWorkflowInputContentItemClasses": ["WFStringContentItem"], "WFWorkflowImportQuestions": [],
                "WFWorkflowActions": self.actions}

IS, STARTS_WITH, HAS_VALUE, EMPTY = 4, 8, 100, 101  # WFCondition codes

class _If:
    def __init__(self, s, r, condition, value):
        self.s, self.group = s, s.uid()
        p = {"GroupingIdentifier": self.group, "WFControlFlowMode": 0, "WFCondition": condition,
             "WFInput": {"Type": "Variable", "Variable": attach(r)}}
        if value is not None:
            p["WFConditionalActionString"] = value
        s.add(A + "conditional", **p)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.s.add(A + "conditional", GroupingIdentifier=self.group, WFControlFlowMode=2)

# MARK: - Allternit Actions

LANGUAGES = {
    "ar_AE": "Arabic", "de_DE": "German", "en_GB": "English (UK)", "en_US": "English", "es_ES": "Spanish",
    "fr_FR": "French", "hi_IN": "Hindi", "id_ID": "Indonesian", "it_IT": "Italian", "ja_JP": "Japanese",
    "ko_KR": "Korean", "nl_NL": "Dutch", "pl_PL": "Polish", "pt_BR": "Portuguese", "ru_RU": "Russian",
    "th_TH": "Thai", "tr_TR": "Turkish", "uk_UA": "Ukrainian", "vi_VN": "Vietnamese",
    "zh_CN": "Chinese (Simplified)", "zh_TW": "Chinese (Traditional)",
}
# Identifiers of Apple's own Focus modes; UNVERIFIED except Do Not Disturb.
FOCUSES = {
    "Do Not Disturb": "com.apple.donotdisturb.mode.default", "Personal": "com.apple.focus.personal-time",
    "Work": "com.apple.focus.work", "Sleep": "com.apple.sleep.sleep-mode",
    "Driving": "com.apple.donotdisturb.mode.driving",
}
# UNVERIFIED: health type names as Shortcuts saves them, with the unit `value` is read in.
HEALTH = {"Steps": "count", "Water": "mL", "Caffeine": "mg", "Weight": "kg"}

def quantity(unit, r):
    return {"Value": {"Unit": unit, "Magnitude": attach(r)}, "WFSerializationType": "WFQuantityFieldValue"}

def on_off(s, act):
    """Runs act(True) or act(False) for the `on` input. It is read from the raw JSON: a
    true/false that went through Shortcuts comes out as a word in the phone's language."""
    for value, words in ((True, "true|1|\"(on|true|yes|1)\""), (False, "false|0|\"(off|false|no|0)\"")):
        with s.when(s.match(r'"on"\s*:\s*(' + words + r")\s*[,}]", s.input), HAS_VALUE):
            act(value)
            s.ok()
    s.fail("bad_params", "This action needs \"on\": true or false.", missing=["on"])

def when_text(s, key):
    """A date or time input as a real date; text that holds no date ends the run."""
    d = s.add(A + "detect.date", "Dates", WFInput=attach(s.param(key)))
    with s.when(d, EMPTY):
        s.fail("bad_params", f"\"{key}\" must be a date and time.", missing=[key])
    return d

def percent(s):
    return s.add(A + "math", "Calculation Result", WFInput=attach(s.need("level")), WFMathOperation="÷", WFMathOperand=100)

def focus(s, name, on):
    s.add(A + "dnd.set", Operation="Turn", Enabled=1 if on else 0, AssertionType="Turned Off",
          FocusModes={"Identifier": FOCUSES[name], "DisplayString": name})

def toggle(action, key="OnValue", **more):
    return lambda s: on_off(s, lambda on: s.add(A + action, operation="set", **{key: on}, **more))

def messages_send(s):
    to, body = s.need("to"), s.need("text")
    s.add(A + "sendmessage", ShowWhenRun=False, WFSendMessageActionRecipients=attach(to), WFSendMessageContent=text(body))
    s.ok()

def mail_send(s):
    to, subject, body = s.need("to"), s.param("subject"), s.need("body")
    s.add(A + "sendemail", WFSendEmailActionToRecipients=attach(to), WFSendEmailActionSubject=text(subject),
          WFSendEmailActionInputAttachments=text(body), WFSendEmailActionShowComposeSheet=False)
    s.ok()

def phone_call(s):
    s.add("com.apple.mobilephone.call", WFCallContact=attach(s.need("to")))
    s.ok()

def facetime_call(s):
    s.add("com.apple.facetime.facetime", WFFaceTimeType="Video", WFFaceTimeContact=attach(s.need("to")))
    s.ok()

def notes_create(s):
    title, body = s.need("title"), s.param("body")
    # WFCreateNoteInput is the older name of `contents`; an iPhone ignores the one it does not know.
    s.app_intent("CreateNoteLinkAction", "com.apple.mobilenotes", "Notes", APPLE,
                 {"name": text(title), "contents": text(body), "WFCreateNoteInput": text(body), "OpenWhenRun": False},
                 action="com.apple.mobilenotes.SharingExtension")
    s.ok()

def reminders_create(s):
    title = s.need("title")
    with s.when(s.param("due"), HAS_VALUE):
        due = when_text(s, "due")
        s.add(A + "addnewreminder", WFCalendarItemTitle=text(title), WFAlertEnabled="Alert",
              WFAlertCondition="At Time", WFAlertCustomTime=text(due))
        s.ok()
    s.add(A + "addnewreminder", WFCalendarItemTitle=text(title), WFAlertEnabled="No Alert")
    s.ok()

def calendar_create(s):
    title = s.need("title")
    s.need("start"), s.need("end")
    start, end = when_text(s, "start"), when_text(s, "end")
    s.add(A + "addnewevent", WFCalendarItemTitle=text(title), WFCalendarItemStartDate=text(start),
          WFCalendarItemEndDate=text(end), WFCalendarItemAllDay=False, ShowWhenRun=False)
    s.ok()

def encoded(s, r):
    return s.add(A + "urlencode", "URL Encoded Text", WFEncodeMode="Encode", WFInput=text(r))

def maps_directions(s):
    to, mode = encoded(s, s.need("to")), s.param("mode")
    # Apple's documented map link; dirflg d, w and r are driving, walking and transit.
    for name, flag in (("driving", "d"), ("walking", "w"), ("transit", "r")):
        with s.when(mode, IS, name):
            s.add(A + "openurl", WFInput=text("https://maps.apple.com/?daddr=", to, f"&dirflg={flag}"))
            s.ok()
    with s.when(mode, EMPTY):
        s.add(A + "openurl", WFInput=text("https://maps.apple.com/?daddr=", to))
        s.ok()
    s.fail("bad_params", "\"mode\" must be driving, walking or transit.")

def music_play(s):
    query = s.param("query")
    with s.when(query, EMPTY):
        s.add(A + "pausemusic", WFPlayPauseBehavior="Play")
        s.ok()
    row = lambda prop: {"Property": prop, "Operator": 99, "Removable": True, "Values": {"String": text(query), "Unit": 4}}
    found = s.add(A + "filter.music", "Music", WFContentItemLimitEnabled=True, WFContentItemLimitNumber=25,
                  WFContentItemFilter={"Value": {
                      "WFActionParameterFilterPrefix": 0, "WFContentPredicateBoundedDate": False,
                      "WFActionParameterFilterTemplates": [row("Title"), row("Artist"), row("Album")]},
                      "WFSerializationType": "WFContentPredicateTableTemplate"})
    with s.when(found, EMPTY):
        s.fail("not_found", "Nothing in this iPhone's music library matches.")
    s.add(A + "playmusic", WFMediaItems=attach(found))
    s.ok_with(found)

def music_pause(s):
    s.add(A + "pausemusic", WFPlayPauseBehavior="Pause")
    s.ok()

def photos_latest(s):
    count = s.param("count")
    with s.when(count, EMPTY):
        s.ok_with(s.add(A + "getlastphoto", "Latest Photos", WFGetLatestPhotoCount=1))
    s.ok_with(s.add(A + "getlastphoto", "Latest Photos", WFGetLatestPhotoCount=attach(count)))

def files_save(s):
    name, body = s.need("name"), s.need("text")
    content = s.add(A + "gettext", "Text", WFTextActionText=text(body))
    named = s.add(A + "setitemname", "Renamed Item", WFInput=attach(content), WFName=text(name), WFDontIncludeFileExtension=False)
    s.ok_with(s.add(A + "documentpicker.save", "Saved File", WFInput=attach(named), WFAskWhereToSave=False,
                    WFFileDestinationPath=text(name), WFSaveFileOverwrite=False))

def safari_open(s):
    url = s.need("url")
    # Web pages only: any other scheme could start another app.
    with s.when(s.match(r"^\s*https?://", url), HAS_VALUE):
        s.add(A + "openurl", WFInput=text(url))
        s.ok()
    s.fail("bad_params", "\"url\" must start with http:// or https://.")

def translate_text(s):
    body, to = s.need("text"), s.need("to")
    names = {}
    for code, name in LANGUAGES.items():
        for k in (code, code.replace("_", "-"), name, name.lower(), code.split("_")[0]):
            names.setdefault(k, code)
    names.update({"en": "en_US", "Chinese": "zh_CN", "chinese": "zh_CN"})
    code = s.add(A + "gettext", "Text", WFTextActionText=text(s.get(s.dictionary(names.items()), text(to))))
    for c in LANGUAGES:
        with s.when(code, IS, c):
            s.ok_with(s.add(A + "text.translate", "Translated Text", WFInputText=text(body), WFSelectedLanguage=c))
    s.fail("bad_params", "The iPhone does not translate to that language.")

def clipboard_get(s):
    s.ok_with(s.add(A + "getclipboard", "Clipboard"))

def clipboard_set(s):
    s.add(A + "setclipboard", WFInput=attach(s.need("text")))
    s.ok()

def focus_set(s):
    name = s.need("focus")
    for n in FOCUSES:
        with s.when(s.match(f"^\\s*{n}\\s*$", name), HAS_VALUE):
            on_off(s, lambda on: focus(s, n, on))
    s.fail("not_available", "This shortcut can set these Focus modes: " + ", ".join(FOCUSES) + ".")

def alarm_create(s):
    s.need("time")
    at, label = when_text(s, "time"), s.param("label")
    s.app_intent("CreateAlarmIntent", "com.apple.mobiletimer", "Clock", APPLE,
                 {"dateComponents": attach(at), "name": text(label), "OpenWhenRun": False},
                 action="com.apple.mobiletimer-framework.MobileTimerIntents.MTCreateAlarmIntent")
    s.ok()

def timer_start(s):
    s.add(A + "timer.start", WFDuration=quantity("sec", s.need("seconds")))
    s.ok()

def health_log(s):
    kind, value = s.need("type"), s.need("value")
    for n, unit in HEALTH.items():
        with s.when(s.match(f"^\\s*{n}\\s*$", kind), HAS_VALUE):
            s.add(A + "health.quantity.log", WFQuantitySampleType=n, WFQuantitySampleQuantity=quantity(unit, value))
            s.ok(f"Logged as {n} in {unit}.")
    s.fail("not_available", "This shortcut can log: " + ", ".join(f"{n} ({u})" for n, u in HEALTH.items()) + ".")

def weather_get(s):
    place = s.param("place")
    with s.when(place, HAS_VALUE):
        s.ok_with(s.add(A + "weather.currentconditions", "Weather Conditions", WFWeatherCustomLocation=attach(place)))
    s.ok_with(s.add(A + "weather.currentconditions", "Weather Conditions"))

def open_app(s, bundle, name, team):
    d = {"BundleIdentifier": bundle, "Name": name}
    if team:
        d["TeamIdentifier"] = team
    s.add(A + "openapp", WFAppIdentifier=bundle, WFSelectedApp=d)

def wallet_open(s):
    named = s.param("pass")
    open_app(s, "com.apple.Passbook", "Wallet", APPLE)
    with s.when(named, HAS_VALUE):
        s.fail("not_available", "Allternit opened Wallet. Shortcuts has no action that opens one pass.")
    s.ok()

BUILT_IN = {
    "messages.send": messages_send, "mail.send": mail_send, "phone.call": phone_call, "facetime.call": facetime_call,
    "notes.create": notes_create, "reminders.create": reminders_create, "calendar.create": calendar_create,
    "maps.directions": maps_directions, "music.play": music_play, "music.pause": music_pause,
    "photos.latest": photos_latest, "files.save": files_save, "safari.open": safari_open,
    "translate.text": translate_text, "clipboard.get": clipboard_get, "clipboard.set": clipboard_set,
    "focus.set": focus_set, "wifi.set": toggle("wifi.set", ShowWhenRun=False),
    "bluetooth.set": toggle("bluetooth.set", ShowWhenRun=False),
    "low_power.set": toggle("lowpowermode.set", ShowWhenRun=False),
    "brightness.set": lambda s: (s.add(A + "setbrightness", WFBrightness=attach(percent(s)), ShowWhenRun=False), s.ok()),
    "volume.set": lambda s: (s.add(A + "setvolume", WFVolumeSetting="Media", WFVolume=attach(percent(s))), s.ok()),
    "flashlight.set": toggle("flashlight", key="state", ShowWhenRun=False),
    "dnd.set": lambda s: on_off(s, lambda on: focus(s, "Do Not Disturb", on)),
    "alarm.create": alarm_create, "timer.start": timer_start, "health.log": health_log,
    "weather.get": weather_get, "wallet.open": wallet_open,
}

def actions_shortcut(catalog):
    s = Shortcut(catalog["name"])
    s.start()
    for a in catalog["actions"]:
        with s.branch(a["id"]):
            BUILT_IN[a["id"]](s)
    s.scope, s.n = "unknown", 0
    s.fail("unknown_action", "The Allternit Actions shortcut has no such action.")
    return s.finish()

# MARK: - App shortcuts

# Input types were not in the packages. These names are words the person or bot writes, so
# they go in as text; any other input goes in as a variable, and Shortcuts turns it into
# the app's own type (a list, a project, a date) when it can. UNVERIFIED per app.
TEXT_INPUTS = {
    "body", "comment", "content", "contentDescription", "criteria", "customStatus", "description",
    "fieldName", "issueKey", "jqlQuery", "keywords", "link", "mailMessage", "memo", "message", "newMessage",
    "merchant", "name", "passcode", "personName", "companyName", "prompt", "query", "queryTask", "queryWord",
    "question", "request", "searchQuery", "searchText", "subject", "subjectContent", "summary", "taskName",
    "text", "title", "topic", "meetingId", "callId", "conversationId", "eventId", "recordId", "leadID",
}

def value(key, r):
    return text(r) if key in TEXT_INPUTS else attach(r)

def with_extras(s, needed, extra, run):
    """Runs the action with the extra inputs only when at least one was given, so the app's
    own defaults stay in place otherwise."""
    if extra:
        refs = {k: s.param(k) for k in extra}
        with s.when(s.match(r"\S", *refs.values()), HAS_VALUE):
            run({**needed, **refs})
    run(needed)

def app_action(s, app, id, f):
    bundle, name, team = app["bundleId"], app["name"], app.get("teamId")
    if f["how"] == "open":
        open_app(s, bundle, name, team)
        s.ok()
        return
    needed = {k: s.need(k) for k in f["need"]}
    if f["how"] == "link":
        refs = {k: encoded(s, r) for k, r in {**needed, **{k: s.param(k) for k in f["extra"]}}.items()}
        s.add(A + "openurl", WFInput=text(*[refs[p[1:-1]] if p[:1] == "{" else p for p in re.split(r"(\{\w+\})", f["url"]) if p]))
        s.ok()
        return
    if f["how"] == "siri":
        definition = {"BundleIdentifier": bundle, "Name": name, **({"TeamIdentifier": team} if team else {})}
        # An "open" action has to come forward; the others run without showing the app.
        siri = lambda cls, params: s.add(f"{bundle}.{cls}", IntentAppDefinition=definition,
                                         **({} if "Open" in cls else {"ShowWhenRun": False}), **params)
        if f.get("issue"):
            issue = siri("GetIssueIntent", {"issueKey": text(needed.pop("issueKey"))})
            with s.when(issue, EMPTY):
                s.fail("not_found", f"{name} did not find that issue.")
            fixed = {"issue": attach(issue)}
        else:
            fixed = {}
        run = lambda refs: s.ok_with(siri(id, {**fixed, **{k: value(k, r) for k, r in refs.items()}}))
    else:
        fixed = {}
        if f.get("pick"):
            # The person picks the picture; a bot cannot choose one for another app.
            fixed[f["pick"]] = attach(s.add(A + "selectphoto", "Photos", WFSelectMultiplePhotos=False))
        run = lambda refs: s.ok_with(s.app_intent(id, bundle, name, team, {**fixed, **{k: value(k, r) for k, r in refs.items()}}))
    with_extras(s, needed, f["extra"], run)

def app_shortcut(app, facts):
    s = Shortcut(app["shortcut"])
    s.start()
    for a in app["intents"]:
        with s.branch(a["id"]):
            app_action(s, facts, a["id"], facts["actions"][a["id"]])
    s.scope, s.n = "unknown", 0
    if all(f["how"] == "open" for f in facts["actions"].values()):
        open_app(s, facts["bundleId"], app["name"], facts.get("teamId"))
        s.fail("not_available", f"{app['name']} offers no actions to Shortcuts. Allternit opened the app instead.")
    else:
        s.fail("unknown_action", f"The {app['shortcut']} shortcut has no such action.")
    return s.finish()

# MARK: - Messages shortcuts (Native Bridge). They read no JSON input.

def messages_import():
    s = Shortcut("Allternit Messages Import")
    # DOES NOT WORK YET. This id is not in the macOS 27.2 action list or in iOS 26.4's
    # ActionKit and WorkflowKit. The listed action is com.apple.MobileSMS.MessageEntity, but
    # its id alone does not help: ImportMessagesIntent needs JSON rows, and
    # - MessageEntity has no sent-or-received property (from_me);
    # - sender and conversation are nested entities, and how a saved shortcut stores a read
    #   of an entity's property is not in the action list.
    # A Find Messages shortcut built by hand on an iPhone and exported would show both.
    found = s.add(A + "searchmessages", "Messages", WFContentItemSortProperty="Date",
                  WFContentItemSortOrder="Latest First", WFContentItemLimitEnabled=False)
    s.app_intent("ImportMessagesIntent", BUNDLE, "Allternit", TEAM, {"text": text(found)})
    return s

def messages_send_texts():
    s = Shortcut("Allternit Send Texts")
    pending = s.app_intent("GetPendingSendsIntent", BUNDLE, "Allternit", TEAM, {})
    d = s.add(A + "detect.dictionary", WFInput=attach({**pending, "OutputName": "Texts to Send"}))
    group = s.uid()
    s.add(A + "repeat.each", GroupingIdentifier=group, WFControlFlowMode=0, WFInput=attach({**d, "OutputName": "Dictionary"}))
    item = {"Type": "Variable", "VariableName": "Repeat Item"}
    id, recipient, body = (s.get(item, k) for k in ("id", "recipient", "body"))
    s.add(A + "sendmessage", ShowWhenRun=False, WFSendMessageContent=text(body), WFSendMessageActionRecipients=attach(recipient))
    s.app_intent("CompleteSendIntent", BUNDLE, "Allternit", TEAM, {"textId": text(id), "outcome": "sent"})
    s.add(A + "repeat.each", GroupingIdentifier=group, WFControlFlowMode=2)
    return s

def messages_file(s):
    w = s.finish()
    del w["WFWorkflowHasShortcutInputVariables"]
    w["WFWorkflowInputContentItemClasses"] = []
    return w

# MARK: - Main

def build():
    """Every shortcut by name."""
    catalog = json.loads((IOS / "Core/Device/phone-actions-catalog.json").read_text())
    facts = plistlib.loads((OUT / "app-facts.plist").read_bytes())
    out = {"Allternit Messages Import": messages_file(messages_import()),
           "Allternit Send Texts": messages_file(messages_send_texts()),
           catalog["actions"]["name"]: actions_shortcut(catalog["actions"])}
    for app in catalog["apps"]:
        out[app["shortcut"]] = app_shortcut(app, facts[app["id"]])
    return out

if __name__ == "__main__":
    built = build()
    for old in OUT.glob("*.shortcut.plist"):
        if old.name.removesuffix(".shortcut.plist") not in built:
            old.unlink()
    for name, w in built.items():
        (OUT / f"{name}.shortcut.plist").write_bytes(plistlib.dumps(w))
    print(f"wrote {len(built)} sources")
