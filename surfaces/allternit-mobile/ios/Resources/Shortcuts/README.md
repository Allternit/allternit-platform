# Allternit Messages Shortcuts

Sources are `*.shortcut.plist` (unsigned, text). `tools/make-shortcut-sources.py` writes them,
`tools/sign-shortcuts.sh` signs them with `shortcuts sign --mode anyone` into `*.shortcut`,
which ship in the app bundle. An iCloud share link (Shortcuts > Share > Copy iCloud Link) of the
same signed file also works if the app should link out instead of exporting from the bundle.

| Shortcut | Does |
|---|---|
| Allternit Messages Import | Find Messages > Import Messages to Allternit. The exact name matters: the provider's `sync.request` runs it. |
| Allternit Send Texts | Get Texts to Send > Repeat with each > Send Message (Show When Run off) > Mark Text Sent |

## Automation trigger (cannot be shipped as a file; the app's guide shows these 3 taps)

1. Shortcuts > Automation > + > Time of Day (or Message > Message Contains).
2. Run Immediately, Notify When Run off.
3. Action: Run Shortcut > "Allternit Messages Import" (or "Allternit Send Texts").

## Unverified (confirm on a device)

- Action ids `is.workflow.actions.searchmessages` (Find Messages) and the App Intent id format
  `com.allternit.mobile.<IntentName>` were written from memory; the signed file imports, but a wrong
  id shows as an empty action. Open each shortcut once and fix any empty action, then re-export.
- A text is approved only on the in-app review screen, never from a shortcut. Send Texts only
  sends what the send lane already approved.
