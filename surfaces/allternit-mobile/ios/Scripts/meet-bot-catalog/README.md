# Meet bot catalog generator

Regenerates the phone bot + team catalog from the web templates in allternit-ai.

One command (from this folder, with a `node_modules` symlink to `$AI_REPO/node_modules`):

    ln -sfn $AI_REPO/node_modules node_modules   # once; gitignored
    AI_REPO=~/Desktop/allternit-workspace/allternit-ai node build.mjs && node gen.mjs \
      && mv MeetBotCatalogData.swift ../../Features/Onboarding/MeetBotCatalogData.swift

`gen.mjs` writes `catalog.json` and `MeetBotCatalogData.swift` here (both gitignored scratch) and
also writes the Android asset `android/feature/shell/src/main/assets/meet-bot-catalog.json`.
Output holds `primary`, `templates`, `looks` and `teams` (from `BUILTIN_TEAM_TEMPLATES`).
Run it in the same train as any allternit-ai template change.
