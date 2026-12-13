# Mode hub contract (frozen 2026-11-23)

Source: `allternit-ai` branch `feat/mode-hub`, `src/shell/mode-hub/contract.ts`. iOS ports it to `ModeHubSpec.swift`, Android to `ModeHubSpec.kt`, each with a comment pointing back here. Changes after the freeze need a main-session OK.

## Modes (MODE_BUTTONS order)
`chat` Home · `bot` Bots · `code` Code · `browser` ACI

## Sections per mode
| Mode | id | Label | Short | Icon (phosphor) | Desktop view | Phone section | More row | Requires |
|---|---|---|---|---|---|---|---|---|
| Home | recents | Recents | Recents | ClockCounterClockwise | — (rail list) | chats | All chats | |
| Home | projects | Projects | Projects | Folder | projects | projects | All projects | |
| Home | artifacts | Artifacts | Artifacts | Shapes | artifacts-library | artifacts | All artifacts | |
| Home | automation | Automation Tasks | Automations | Timer | automation-tasks | automation | All tasks | |
| Home | meetings | Meetings | Meetings | VideoCamera | meetings | meetings | Open Meetings | meetings flag |
| Home | customize | Customize | Customize | SlidersHorizontal | customize | customize | Open Customize | |
| Home | freeweights | Freeweights Studio | Freeweights | Barbell | model-lab | model-lab | Open Freeweights | |
| Bots | main-bot | Main bot | Main bot | Star | bot-home {botId} | bots | Open main bot | |
| Bots | bots | Bots | Bots | Robot | bot-launchpad | bots | All bots | |
| Bots | groups | Group chats | Groups | UsersThree | groups-list | bots | All group chats | |
| Bots | office | Office | Office | Buildings | office | bots | Open Office | |
| Bots | bot-projects | Projects | Projects | Folder | bot-projects | bots | All projects | |
| Code | sessions | Sessions | Sessions | TerminalWindow | — (rail list) | code | All sessions | |
| Code | code-projects | Projects | Projects | Folder | projects | projects | All projects | |
| Code | code-artifacts | Artifacts | Artifacts | Shapes | artifacts-library | artifacts | All artifacts | |
| Code | code-automation | Automation Tasks | Automations | Timer | code-automations | automation | All tasks | |
| ACI | computers | Computers | Computers | Desktop | computers | aci | All computers | |
| ACI | mcp-apps | MCP Apps | Apps | SquaresFour | mini-apps | aci | All apps | |
| ACI | extensions | ACI Extensions | Extensions | PuzzlePiece | browser-extensions | aci | All extensions | |
| ACI | teach | Teach | Teach | Record | site-apis | aci | Open Teach | |

A card previews 1 item; an open section lists up to 4, then the More row. On iOS and Android, a section with no existing native screen is hidden (no new screens).

## New orb
| Mode | Main item |
|---|---|
| Home | New chat |
| Bots | New thread |
| Code | New thread |
| ACI | New session |

Pill items, right to left: the main item (where the orb was), then **Quick task** only when a session is open. ⌘N hint only in the Desktop app. Nothing else goes in the pill.

## Visibility
- Mode orb: hidden in the HUD composer and in the Bots-only app.
- New orb: shown only when a session is open, and not while the hub or Tools is open; hidden in the HUD composer.

## Timings and motion
| Name | Value |
|---|---|
| Hold to open the hub | 450 ms (press scale 1.1; was 0.94) |
| Hover intent before a mode switches | 120 ms |
| Orb → pill spring | stiffness 380, damping 30 |
| Lens spring | 520 / 26, mass 0.7 |
| Tick spring | 560 / 32, mass 0.6 |
| Sheet spring | 420 / 38, mass 0.9 |
| Slide starts the drag | 6 px (cancels the hold) |
| Lens press scale | 1.22 |
| Item magnify | 1.16 |
| Lens overshoot past the pill | 8 px |
| Lens stretch | velocity / 2400, max 0.3, squash 0.5 |
| Pill fold after a pick | 260 ms (0 with reduced motion) |
| Follow spring | 1400 / 70 |
| Swell spring | 620 / 24 |
| Jelly spring | 430 / 13, mass 0.8 |
| Stretch smoothing spring | 700 / 32 |
| Reduced motion | no springs or slides; states change at once |

2026-11-26, Eoj OK: liquid lens, Option B. Press the orb and slide to switch mode in one move; lift to pick. Hold still to open Shelves. Tap opens the pill. Reduced motion turns off swell, stretch and magnify.

## Haptics
| Moment | Kind | Web vibrate |
|---|---|---|
| Hold completes | medium | 14 ms |
| Lens moves | selection | 4 ms |
| Open an item | medium | 14 ms |
| Orb tap (phone) | light | 8 ms |
| New pick | medium | 14 ms |
| Card pick | light | 8 ms |

iOS: `Haptics.medium() / .light() / .selection()`. Android: `MotionHaptics`. iOS PWA: none (Safari has no vibrate).

## Events
- `allternit:open-mode-hub`: opens the hub host (the phone drawer's mode icon fires it).
- `allternit:mode-arrive` `{ from, to }`: fired after a hub pick switches the mode (Mobile refresh lane hooks it).

## 2026-12-04 Shell IA (supersedes the mode list above)

Spec: handoffs/shell-ia-2026-12-04/DECISIONS.md (Eoj, 12-04). Web mirror: allternit-ai `src/shell/mode-hub/contract.ts` (additive exports) and `src/shell/rail/rail-model.ts`. Swift/Kotlin mirrors: S2.

```
MODES             home · code · aci (web ids chat · code · browser). Bots is not a mode.
STATE             { mode, botsRail }. botsRail = true shows the Bots rail; the orb lights no mode.
ACI_VIEWS (O5)    browser, computers, projects, artifacts, automation, catalog, files,
                  freeweights, extensions, teach, meetings, phones
ACI defaults      big = browser, computers · layout = grid · widgets = computers, needs-you, next-task
WEB TARGETS       project, library, goals-list, customize, model-lab, browser-extensions, site-apis,
                  meetings, computers, browser; files = Files space of the console; phones = Phones panel
RAIL ORDER        header · New (Desktop) · A://BOTS · Pinned · sections · Recents · [fade] More
                  (+ Search on Desktop) · footer. Bots rail bottom row = Group chats.
RECENTS           default 10; options 3 · 5 · 10
NEW MENU          New chat, New Code session, New automation task, New project, New section
KEYS              allternit:rail:bots-open, allternit:rail:sections, allternit:rail:recents-count,
                  allternit:rail:views (JSON array of view ids added straight to the rail, default none, device-local),
                  allternit:aci:views {order,hidden,big}, allternit:aci:layout, allternit:aci:widgets
                  (unchanged: allternit:rail:pinned and each surface's mode key)
HOST PARSE        ^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:@\s]+)(?::(\d+))?$ · user root · port 22 · port 1-65535
```

Section shape: `{ id, name, open, items: [{ kind: 'view' | 'session', id }] }`. Sections ship empty and are shared by Home and Code. Recents shows the last N (3, 5 or 10) of the active mode, then "See all in Sessions" / "See all in Code sessions". ACI views store: `{ order, hidden, big }`; layout and widgets live in their own keys; Reset puts everything back to O5 defaults.

### Host parse test vectors

| Input | user | host | port |
|---|---|---|---|
| `example.com` | root | example.com | 22 |
| `eoj@10.0.0.5` | eoj | 10.0.0.5 | 22 |
| `build.local:2222` | root | build.local | 2222 |
| `deploy@box.example.com:2200` | deploy | box.example.com | 2200 |
| `ops@[fe80::1]:2222` | ops | [fe80::1] | 2222 |
| `not a host` | null (invalid) | | |

### View target table (12 ACI ids, O5 order)

| Id | Web ViewRegistry key | iOS screen | Android route / screen |
|---|---|---|---|
| browser | `browser` | ACIWebBrowserView (ACITabView `.browser(URL)`) | AciWebBrowser (AciRun.kt, ACI Agent tab) |
| computers | `computers` | ACIComputersPane | AciComputers.kt (AciScreen computers tab) |
| projects | `project` | ProjectsListView | ProjectsListScreen (WorkspaceShell.kt) |
| artifacts | `library` | ArtifactsLibraryView | `artifacts-library` route (ArtifactsLibrary.kt) |
| automation | `goals-list` (Code mode keeps `code-automations`) | AutomationTasksPhoneView | AutomationRoot (AutomationHub.kt) |
| catalog | `customize` | CustomizeScreen | `customize` route (CatalogTabs.kt) |
| files | console Files tab of the selected computer | ACIComputerDetailView Files (inside a computer) | AciFiles.kt inside the computers pane, no standalone route |
| freeweights | `model-lab` | FreeweightsBrowseView (ModelsTabView) | ModelsRoot / FreeweightsIntroHost |
| extensions | `browser-extensions` | ACIExtensionsView | AciExtensions.kt (AciScreen extensions tab) |
| teach | `site-apis` | TeachView (full-screen cover) | AciTeachScreen |
| meetings | `meetings` | MeetingsView (sheet) | MeetingsScreens.kt |
| phones | Phones panel (PhonesSection) | PhonesSheet | PhonesSheet (PhonesScreens.kt) |

Source: handoffs/shell-ia-2026-12-04/findings/s0-facts.md section 1. A view with no native screen on a surface is left out of that surface's ACI list.

### Migration rule

A stored mode of `bot`, `bots` or `Bots` becomes Home with `botsRail = true`, read at load time on the client and written back once. `/embed/bots`, push links, Android intents and iOS launch arguments take the same path. Old rail tab keys stay on disk, unread.

### Hub view-id fix (web)

The hub sections used ids that are not ViewRegistry keys. Now: `projects` -> `project`, `artifacts-library` -> `library`, `automation-tasks` -> `goals-list` (Home); Code keeps `code-automations`. PhoneShell's open-view switch accepts both old and new ids, so phone links keep working.


## 2026-12-08 Interpret entry (additive, Eoj approved)

Eoj approved building the reviewed Interpret experience in the real Allternit app. Main-session approval covers an additive Home launch card and routable `interpret` workspace view, with native full-screen presentation and returning-user/deep-link entry. It adds no global rail tab and no fourth shell mode. Desktop/web/phone/PWA and native apps use the same feature identity. Existing Home, Code, ACI and Bots rail behavior stays intact. Interpret has one persistent language/media session across Talk, Show and Share. The actual managed service wire contract lives in the implementation's docs/INTERPRET_CONTRACT_V1.md. The prior native preview proves only visual behavior.
