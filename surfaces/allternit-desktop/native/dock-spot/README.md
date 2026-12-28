# dock-spot

A small macOS helper that reports where Allternit's icon sits on the Dock, so
the desktop pet can stand on it.

```
DockSpot --bundle "/Applications/Allternit Desktop.app" --interval-ms 250
```

It prints one JSON line when something changes:

```
{"v":1,"trusted":true,"found":true,"icon":{...},"dock":{...},"edge":"bottom","hidden":false,"screen":{...}}
```

- Coordinates are global points, top-left origin (Electron's `screen` space).
- `hidden` is true while an auto-hidden Dock keeps the icon past the screen edge.
- The Dock item is matched by its URL, never its title.
- It needs Accessibility (the app's grant) and never prompts for it; without it
  the line is `"trusted":false`.
- It exits when stdin closes, so it cannot outlive the app. Keep stdin open when
  running it by hand: `sleep 5 | build/DockSpot --bundle ...`.

Build: `npm run prepare:dock-spot`. In a dev run, `src/main/dock-spot.ts`
compiles it on first use.
