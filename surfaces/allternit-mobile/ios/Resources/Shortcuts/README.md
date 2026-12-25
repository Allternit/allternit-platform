# Allternit shortcuts

61 signed shortcuts ship in the app: **Allternit Actions**, one for each of the 58 catalog apps, and
two for Messages. Settings > Device Access > iPhone actions offers each one through the share sheet
(Shortcuts > Add Shortcut). An iCloud link in the catalog's `link` field is optional and opens the
same shortcut directly.

## Build

```bash
cd surfaces/allternit-mobile/ios
python3 Scripts/trim-phone-actions-catalog.py <research folder>  # only when the research or names change
python3 tools/make-shortcut-sources.py                           # writes *.shortcut.plist
tools/sign-shortcuts.sh                                          # signs what changed, 4 at a time
python3 tools/check-shortcuts.py                                 # every action has a branch, every branch answers
xcodegen generate                                                # when a shortcut was added or removed
```

| File | What it is |
|---|---|
| `app-facts.plist` | Bundle ids, Team IDs, inputs and links per app. Written by the trim script. |
| `*.shortcut.plist` | Unsigned source. Ids are derived from names, so a second run gives no diff. |
| `*.shortcut` | Signed by Apple's service (`shortcuts sign --mode anyone`, needs network). Ships in the app. |
| `signed-sources.plist` | Hash of the source each file was signed from. The signer skips a match; `FORCE=1` signs all. |

`project.yml` leaves `*.plist` and `*.md` out of the app.

## Input and answer

Any web page or app can open `shortcuts://run-shortcut` with an input of its own, so the shortcuts do
not trust their input. Allternit Actions and the app shortcuts take only `request_id` from it and get
the rest from the app with Get Request from Allternit (`GetShortcutRequestIntent`, which also takes the
shortcut's own name). The app answers once, for a run it started that has not timed out. An empty answer
stops the shortcut with no action and no result. `check-shortcuts.py` fails if any other step reads the
input.

The answer is JSON text, `{"action", "params"}`, and the branch named by `action` runs. Every other way through ends with Return Result to Allternit
(`ReturnShortcutResultIntent`) with the `request_id`, then stops:

- `{"ok": true, "action": "…", "result": "…"}`; `result` is the action's output as text, if it has one.
- `{"ok": false, "error": "…", "message": "…"}` with `bad_params` (plus `missing`), `unknown_action`,
  `not_found` or `not_available`.

If Apple's action itself fails, the shortcut stops and Shortcuts sends the x-error callback instead.

- `level` is 0 to 100. `on` is true or false. `due`, `start`, `end` and `time` are any text Shortcuts reads as a date.
- An app's optional inputs are set only when at least one is given, so the app's defaults stay otherwise.
- An action that needs a picture asks the person to pick one on the iPhone.
- Apps with no App Intent use a SiriKit action the app offers to Shortcuts, or a link the app claims
  (`link.*` ids are ours). An app with neither only opens, and answers `not_available` to anything else.

## Messages shortcuts

| Shortcut | Does |
|---|---|
| Allternit Messages Import | Find Messages > Import Messages to Allternit. The exact name matters: the provider's `sync.request` runs it. |
| Allternit Send Texts | Get Texts to Send > Repeat with each > Send Message (Show When Run off) > Mark Text Sent |

A text is approved only on the in-app review screen, never from a shortcut. Send Texts only sends
what the send lane already approved, and gets each text once.

**Messages Import does not work yet.** The importer needs JSON rows with date, sender, conversation, text
and sent or received. Apple's Find Messages action offers no sent-or-received property, and how a saved
shortcut reads a message's sender and conversation is not in the Mac's action list. Build a Find Messages
shortcut by hand on an iPhone and export it to learn the format, then fix `messages_import()`.

Automation trigger (cannot be shipped as a file; the app's guide shows these 3 taps):

1. Shortcuts > Automation > + > Time of Day (or Message > Message Contains).
2. Run Immediately, Notify When Run off.
3. Action: Run Shortcut > "Allternit Messages Import" (or "Allternit Send Texts").

## Confirm on an iPhone

Signing does not prove that an action imports: a wrong id shows as an empty action. Open each
shortcut once, fix any empty action in the generator, sign and check again. Known doubts are marked
UNVERIFIED in `tools/make-shortcut-sources.py`.
