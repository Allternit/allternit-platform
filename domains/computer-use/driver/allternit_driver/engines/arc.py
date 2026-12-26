"""arc engine: the forked arc-driver, in process (macOS only).

Fast accessibility reads of the visible rows, settle on AX notifications, the
freshness guard, menu-bar commands, and minimized/hidden windows. All arc
calls run under one lock: arc's Driver is not documented as thread-safe, and
AX itself serializes per app anyway.
"""

from __future__ import annotations

import logging
import sys
import threading
import time
from typing import Any

from ..element_map import RawNode

log = logging.getLogger("allternit_driver.arc")


_KEYS = {
    "return": "ENTER", "enter": "ENTER", "esc": "ESCAPE", "escape": "ESCAPE", "tab": "TAB",
    "space": "SPACE", "backspace": "BACKSPACE", "delete": "DELETE", "up": "ARROW_UP",
    "down": "ARROW_DOWN", "left": "ARROW_LEFT", "right": "ARROW_RIGHT", "home": "HOME",
    "end": "END", "pageup": "PAGE_UP", "page_up": "PAGE_UP", "pagedown": "PAGE_DOWN",
    "page_down": "PAGE_DOWN", "-": "MINUS", "=": "EQUAL", "[": "LEFT_BRACKET",
    "]": "RIGHT_BRACKET", "\\": "BACKSLASH", ";": "SEMICOLON", "'": "QUOTE", ",": "COMMA",
    ".": "PERIOD", "/": "SLASH", "`": "GRAVE",
}
_MODS = {"cmd": "MOD", "command": "MOD", "super": "MOD", "meta": "MOD", "mod": "MOD", "ctrl": "CTRL",
         "control": "CTRL", "alt": "ALT", "option": "ALT", "opt": "ALT", "shift": "SHIFT"}


def arc_keys(spec: str) -> str:
    """``cmd+shift+s`` / ``Return`` / ``ENTER`` → arc's ``MOD+SHIFT+S`` / ``ENTER``."""
    parts = [p.strip() for p in spec.split("+") if p.strip()]
    if not parts:
        raise ValueError("an empty key")
    *mods, key = parts
    k = _KEYS.get(key.lower(), key.upper())
    return "+".join([*(_MODS.get(m.lower(), m.upper()) for m in mods), k])


def window_point(at: tuple[float, float], width: float, height: float) -> tuple[float, float]:
    """A fraction of a window's picture as a point inside the window."""
    return min(at[0] * width, max(width - 1, 0)), min(at[1] * height, max(height - 1, 0))


class ArcEngine:
    name = "arc"

    def __init__(self, hub: Any = None) -> None:
        self._lock = threading.RLock()
        self._driver: Any = None
        self.error: str | None = None
        # The live map's notification hub (live/macos.py): arc's journal, settle
        # counter and walk caches all run on its one observer per app.
        self.hub = hub
        self._resolved: dict[int, tuple[int, int]] = {}  # pid -> (hub epoch, window id)
        # Apps brought to a person -> what they were using before (macos_front.Before).
        self._before: dict[int, Any] = {}

    @property
    def available(self) -> bool:
        return self._driver is not None

    def start(self) -> None:
        if sys.platform != "darwin":
            self.error = "arc runs on macOS only"
            return
        try:
            from arc_cua import Driver

            if self.hub is None:
                from ..live.macos import AXHub

                self.hub = AXHub()
            from ..live.macos import app_factory

            self._driver = Driver(app_factory=app_factory(self.hub))
            status = Driver.status()
            # Load the frameworks and backends now (~0.5 s, once), not on the
            # first read a user is waiting for.
            import AppKit  # noqa: F401  # type: ignore
            from arc_cua.backends import macos_app, macos_ax, macos_changes, macos_events, macos_menus  # noqa: F401
            from arc_cua.backends.macos_ocr import _frameworks

            _frameworks()  # Quartz + Vision, loaded by the first window lookup otherwise.
            AppKit.NSWorkspace.sharedWorkspace().frontmostApplication()
            if not status["permissions"]["accessibility"]:
                self.error = "Accessibility permission is not granted"
            log.info("arc engine ready: %s", status)
        except Exception as e:
            self._driver = None
            self.error = f"arc engine unavailable: {e}"
            log.warning(self.error)

    def close(self) -> None:
        with self._lock:
            if self._driver is not None:
                self._driver.close()

    # ---- targets -------------------------------------------------------------

    def resolve(self, pid: int, window_id: int | None) -> int:
        if window_id:
            return int(window_id)
        # The app's current window, as last resolved, while no window-level
        # notification arrived since (no AX call); else ask the app again.
        epoch = self.hub.epoch(pid) if self.hub is not None else None
        hit = self._resolved.get(pid)
        if epoch is not None and hit is not None and hit[0] == epoch:
            return hit[1]
        with self._lock:
            self._driver._app(pid)  # Subscribes the app before its first walk.
            epoch = self.hub.epoch(pid) if self.hub is not None else None
            wid = self._driver.target(pid).window_id
        if epoch is not None:
            self._resolved[pid] = (epoch, wid)
        return wid

    def apps(self) -> list[dict[str, Any]]:
        from arc_cua import Driver

        return Driver.apps()

    # ---- reads -----------------------------------------------------------------

    def read(self, pid: int, window_id: int, full: bool = True) -> tuple[list[RawNode], dict[str, Any], Any]:
        """Walk one window. ``full=False`` patches: the walk cache re-reads only
        the elements the app's notifications named since the last walk (plus a
        child-list check of containers); ``full`` starts the cache over."""
        from arc_cua import WindowTarget

        with self._lock:
            if full:
                cache = getattr(self._driver._app(pid).backend(window_id), "_cache", None)
                if cache is not None:
                    cache.reset(None, None)
            snap = self._driver.observe(WindowTarget(pid, window_id))
        return self.nodes(snap), self.meta(snap), snap

    @staticmethod
    def running(pid: int) -> bool:
        import AppKit  # type: ignore

        app = AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
        return app is not None and not app.isTerminated()

    def forget_window(self, pid: int) -> None:
        self._resolved.pop(pid, None)

    def release(self, pid: int) -> None:
        """Stop working with an app (unwatched, or it quit): its observer, walk
        caches and parked windows go."""
        self._resolved.pop(pid, None)
        with self._lock:
            if self._driver is not None:
                try:
                    self._driver.release(pid)
                except Exception as e:
                    log.debug("release %s: %s", pid, e)

    def own_screen(self, pid: int, on: bool) -> int | None:
        """Allternit Live: move an app's windows to the agents' own screen (or back).
        Returns the own screen's display id, None when back here. Raises arc's
        TargetUnavailable when this Mac can't (private API missing): fail closed."""
        with self._lock:
            if self._driver is None:
                from arc_cua.errors import TargetUnavailable

                raise TargetUnavailable("The Mac driver isn't running.")
            return self._driver._app(pid).app.own_screen(on)

    def own_screen_follow(self, pid: int) -> int:
        """Allternit Live: move windows an own-screen app opened since onto the agents' screen."""
        with self._lock:
            if self._driver is None:
                return 0
            return self._driver._app(pid).app.own_screen_follow()

    # ---- one window for a person (human_window.py) -------------------------------

    @staticmethod
    def identity(pid: int) -> dict[str, Any]:
        """An app's name, bundle id and pid."""
        import AppKit  # type: ignore

        app = AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
        out: dict[str, Any] = {"name": str((app.localizedName() if app is not None else None) or pid), "pid": pid}
        if app is not None and app.bundleIdentifier():
            out["bundle_id"] = str(app.bundleIdentifier())
        return out

    def human_find(self, pid: int, window_id: int | None) -> int:
        """The window a person is asked to use: ``window_id`` when it is still that app's,
        else the app's current one. Raises TargetUnavailable when there is none."""
        if window_id is None:
            return self.resolve(pid, None)
        from arc_cua.errors import TargetUnavailable

        with self._lock:
            if not self._driver._app(pid).app.owns(window_id):
                raise TargetUnavailable(f"Window {window_id} of process {pid} is gone.")
        return window_id

    def human_probe(self, pid: int, window_id: int, alone: bool) -> dict[str, bool]:
        """What can be done with the window. Moves nothing. ``alone``: the caller named
        this window, so no other window of the app may move or rise."""
        from arc_cua.backends.macos_permissions import screen_recording_allowed

        with self._lock:
            app = self._driver._app(pid).app
            return {
                "can_bring": app.can_bring(window_id, alone=alone),
                "was_own": app.on_own_screen(window_id if alone else None),
                "picture": (app.on_display(window_id) or not app.own) and screen_recording_allowed(),
            }

    def human_bring(self, pid: int, window_id: int, alone: bool) -> tuple[bool, bool, int | None]:
        """Bring the window to the person: (raised, was on the agents' screen, the app they
        were using). Nothing stays moved when it can't be raised. Bringing the same window
        again keeps the first record of what they were using."""
        from arc_cua.backends import macos_background, macos_front

        with self._lock:
            app = self._driver._app(pid).app
            named = window_id if alone else None
            was = self._before.pop(pid, None)
            if was is None or was.window != named:
                was = macos_front.before(pid, named)
            was_own = app.on_own_screen(named)
            if not app.can_bring(window_id, alone=alone):
                return False, was_own, was.previous
            raised = False
            try:
                raised, was_own = app.bring_here(window_id, alone=alone)
                if raised:
                    self._before[pid] = was
            finally:
                if not raised:
                    if macos_background.front_pid() == pid:
                        macos_front.give_back(app, pid, was.previous, was)
                    else:
                        macos_front.leave(app, pid, was)
        self._resolved.pop(pid, None)
        return raised, was_own, was.previous

    def human_return(self, pid: int) -> str:
        """Send what ``human_bring`` brought back: back, here, gone or failed."""
        with self._lock:
            app = self._driver._apps.get(pid)
            return app.app.send_back() if app is not None else "here"

    def human_front(self, pid: int | None, previous: int | None) -> bool:
        """After ``human_return``: give the focus back to what the person was using. ``pid``
        is None once the app quit; its record is then under ``previous`` when that is the
        app itself."""
        from arc_cua.backends import macos_front

        with self._lock:
            was = self._before.pop(pid if pid is not None else previous, None)
            session = self._driver._apps.get(pid)
            return macos_front.give_back(session.app if session is not None else None, pid, previous, was)

    def _human_app(self, pid: int, window_id: int) -> Any:
        """The app, when its window can be used without moving anything the person sees."""
        from arc_cua.errors import UnsupportedDesktopAction

        app = self._driver._app(pid).app
        if app.own and not app.on_display(window_id):
            # Reaching a minimized window would end the app's whole own-screen parking.
            raise UnsupportedDesktopAction("The window is minimized")
        return app

    def human_picture(self, pid: int, window_id: int) -> tuple[bytes, int, int]:
        """PNG of the window (and a sheet attached to it) with its size in pixels."""
        from arc_cua import WindowTarget

        with self._lock:
            self._human_app(pid, window_id)
            shot = self._driver.screenshot(WindowTarget(pid, window_id))
        return shot.png, shot.width, shot.height

    def human_input(self, pid: int, window_id: int, kind: str, *, at: tuple[float, float] = (0.5, 0.5),
                    text: str = "", key: str = "", dy: float = 0) -> None:
        """One input from a person into one window, in the background. ``at`` and ``dy`` are
        fractions of the window (``dy`` of its height, positive scrolls down), so a client
        needs no pixel scale. Never logs ``text`` or ``key``."""
        from arc_cua import WindowTarget
        from arc_cua.backends import macos_background, macos_safari
        from arc_cua.backends.macos_ax import _press_hotkey, _press_key
        from arc_cua.errors import UnsupportedDesktopAction

        target = WindowTarget(pid, window_id)
        with self._lock:
            app = self._human_app(pid, window_id)
            bounds = self._driver._window(target, keys=kind in ("type", "key")).bounds
            if kind == "tap":
                self._driver.click_at(target, *window_point(at, bounds.width, bounds.height))
                return
            if kind == "scroll":
                self._driver.scroll_at(target, *window_point(at, bounds.width, bounds.height),
                                       dy=-dy * bounds.height)
                return
            if kind == "type":
                send = lambda: app.type_text(text, window_id=window_id)  # noqa: E731
            else:
                keys = arc_keys(key)
                if "MOD" in keys.split("+")[:-1] and macos_background.key_window(pid) != window_id:
                    # Command chords run through the app's menu, which acts on its key window.
                    raise UnsupportedDesktopAction("Another window of the app would take the shortcut")
                press = _press_hotkey if "+" in keys else _press_key
                send = lambda: press(app, keys, window_id)  # noqa: E731
            if not macos_safari.is_safari(pid):
                send()
                return
        # Safari's key queue can wait up to 30 s for a safe turn: outside the engine lock.
        send()

    @staticmethod
    def nodes(snap: Any) -> list[RawNode]:
        out = []
        for e in snap.elements:
            b = e.bounds
            out.append(RawNode(
                key=e.id, role=e.role, name=e.name or "", value=e.value,
                bounds=(b.x, b.y, b.width, b.height) if b is not None else None,
                parent=e.parent_id, enabled=e.enabled, focused=e.focused,
                actions=tuple(str(a).lower() for a in e.actions), native=e.id,
            ))
        return out

    @staticmethod
    def meta(snap: Any) -> dict[str, Any]:
        ctx = snap.context
        return {
            "app": snap.application, "title": snap.window,
            "degraded": None if snap.elements else "empty_tree",
            "hint": ctx.get("hint"),
        }

    def wait(self, snap: Any, timeout_s: float) -> Any:
        with self._lock:
            return self._driver.wait(snap, timeout_s=timeout_s)

    # ---- acting ----------------------------------------------------------------

    def act(self, snap: Any, native: str, op: str, value: Any = None, key: str | None = None) -> Any:
        """One element action, settled. Returns arc's ActResult (status done /
        changed / stale, with a fresh snapshot)."""
        from arc_cua import ActionKind

        with self._lock:
            if op == "focus":
                return self._focus(snap, native)
            if op == "press":
                if native:
                    self._focus(snap, native)
                return self._driver.press(self._driver.target_of(snap), arc_keys(key or "return"), settle=True)
            kind = {
                "click": ActionKind.CLICK, "select": ActionKind.CLICK, "double_click": ActionKind.DOUBLE_CLICK,
                "right_click": ActionKind.RIGHT_CLICK, "set_value": ActionKind.SET_VALUE, "type": ActionKind.TYPE_TEXT,
            }.get(op)
            if kind is None:
                raise ValueError(f"{op} isn't an element action")
            if kind in (ActionKind.SET_VALUE, ActionKind.TYPE_TEXT):
                element = snap.element(native)
                if kind not in element.actions:
                    # Fields that only take typing (web inputs, documents) or only a value write.
                    kind = ActionKind.TYPE_TEXT if kind == ActionKind.SET_VALUE else ActionKind.SET_VALUE
                return self._driver.act(snap, kind, native, value="" if value is None else str(value), settle=True)
            return self._driver.act(snap, kind, native, settle=True)

    def write_value(
        self, snap: Any, native: str, value: str, replace: bool = True, focus: bool | None = None,
    ) -> bool:
        """Write ``value`` into a text field through accessibility only (no
        SkyLight key posting): AXValue, read back. WebKit and AppKit fields take
        it in ~10 ms and fire their input events. Returns False when the field
        kept a different value (the caller types instead).

        ``focus``: True focuses the field first, so typing (the fallback) lands
        there. False never focuses (``use_credential``: a secret only goes to the
        field the agent picked). None decides: always, except in a Safari window
        that is not Safari's key window and not its only window, where focusing a
        web field makes that window key and the person's typing follows it."""
        import ApplicationServices as AS  # type: ignore
        from arc_cua.backends import macos_safari

        with self._lock:
            pid, window = snap.context["pid"], snap.context["window_id"]
            app = self._driver._app(pid)
            ref = getattr(app.backend(window), "_refs", {}).get(native)
            if ref is None:
                raise ValueError(f"{native} is no longer in the window")
            if focus is None:
                focus = macos_safari.focus_allowed(pid, window)
            # A field in a background app may refuse focus but still take a value write.
            focused = bool(focus) and AS.AXUIElementSetAttributeValue(ref, "AXFocused", True) == 0
            target = value if replace else None
            if target is None:
                err, current = AS.AXUIElementCopyAttributeValue(ref, "AXValue", None)
                target = f"{current or ''}{value}"
            wrote = AS.AXUIElementSetAttributeValue(ref, "AXValue", target) == 0
            if wrote and self._kept(AS, ref, target):
                if not macos_safari.is_safari(pid):
                    return True
                # A page can reset a value it did not see typed: read it again a moment later.
                time.sleep(0.15)
                if self._kept(AS, ref, target):
                    return True
            elif wrote and focus is False:
                # A password field (AXSecureTextField) hides its value from
                # accessibility, so the read-back can't confirm a write it
                # accepted (use_credential's no-focus path).
                _, subrole = AS.AXUIElementCopyAttributeValue(ref, "AXSubrole", None)
                if str(subrole or "") == "AXSecureTextField":
                    return True
            if focus and not focused:
                raise ValueError(f"{native} takes neither focus nor a value write")
            if replace and focused:
                AS.AXUIElementSetAttributeValue(ref, "AXValue", "")
            return False

    @staticmethod
    def _kept(AS: Any, ref: Any, target: str) -> bool:
        err, now = AS.AXUIElementCopyAttributeValue(ref, "AXValue", None)
        return err == 0 and str(now) == target

    @staticmethod
    def is_safari(pid: int) -> bool:
        from arc_cua.backends import macos_safari

        return macos_safari.is_safari(pid)

    def type_queued(self, snap: Any, native: str, text: str, replace: bool = True) -> None:
        """Type into a Safari field through the Safari key queue: the field is
        focused and typed into only while the agent's window is Safari's key
        window and the person is not using Safari; the key window is handed back
        after. Raises SafariKeysHeld (code ``keys_held``) when that never holds."""
        from arc_cua.backends import macos_safari

        pid, window = snap.context["pid"], snap.context["window_id"]
        with self._lock:
            ref = getattr(self._driver._app(pid).backend(window), "_refs", {}).get(native)
        if ref is None:
            raise ValueError(f"{native} is no longer in the window")
        # Outside the engine lock: the queue can wait up to 30 s for a safe turn,
        # and other windows' reads and value writes must not wait behind it.
        macos_safari.type_text(pid, window, text, field=ref, replace=replace)

    def safari_window(self, op: str, pid: int | None = None, window_id: int | None = None,
                      create_profile: bool = True) -> dict[str, Any]:
        """Open (``op`` "open") or close ("close") one agent run's Safari window."""
        from arc_cua import WindowTarget

        with self._lock:
            if op == "open":
                target = self._driver.open_safari_window(create_profile=create_profile)
                return {"pid": target.pid, "window_id": target.window_id}
            if op == "close":
                if not pid or not window_id:
                    raise ValueError("close needs the pid and window_id that open returned")
                return {"closed": self._driver.close_safari_window(WindowTarget(int(pid), int(window_id)))}
        raise ValueError(f"{op} isn't a safari_window op (open, close)")

    def _focus(self, snap: Any, native: str) -> Any:
        import ApplicationServices as AS  # type: ignore
        from arc_cua.driver import ActResult

        app = self._driver._app(snap.context["pid"])
        ref = getattr(app.backend(snap.context["window_id"]), "_refs", {}).get(native)
        if ref is None or AS.AXUIElementSetAttributeValue(ref, "AXFocused", True) != 0:
            raise ValueError(f"{native} can't take focus")
        return ActResult("done", self._driver.observe(self._driver.target_of(snap)))

    def menu(self, pid: int, window_id: int | None, path: list[str]) -> Any:
        from arc_cua import WindowTarget

        with self._lock:
            where = WindowTarget(pid, window_id) if window_id else pid
            return self._driver.run_command(where, " > ".join(path), settle=True)

    def commands(self, pid: int, query: str | None) -> list[dict[str, Any]]:
        with self._lock:
            cmds = self._driver.commands(pid, query=query)
        return [c if isinstance(c, dict) else getattr(c, "__dict__", {"path": str(c)}) for c in cmds]

    def screenshot(self, pid: int, window_id: int) -> tuple[bytes, float]:
        from arc_cua import WindowTarget

        with self._lock:
            shot = self._driver.screenshot(WindowTarget(pid, window_id), max_side=4096)
        return shot.png, shot.scale

    def crop_hashes(self, pid: int, window_id: int, elements: list[Any]) -> None:
        """Attach an 8x8 average hash of each element's pixels (``crop``): a
        small, change-tolerant fingerprint the vision fallback and replay
        compare. One window capture for all elements."""
        from arc_cua.backends.macos_ocr import _capture_window, _frameworks

        quartz = _frameworks()[0]
        with self._lock:
            image = _capture_window(quartz, window_id)
        if image is None or not elements or elements[0].bounds is None:
            return
        ox, oy, ow, _ = elements[0].bounds  # The window element comes first.
        scale = quartz.CGImageGetWidth(image) / max(ow, 1)
        gray = quartz.CGColorSpaceCreateDeviceGray()
        for e in elements:
            if e.bounds is None or e.bounds[2] < 2 or e.bounds[3] < 2:
                continue
            x, y, w, h = e.bounds
            rect = quartz.CGRectMake((x - ox) * scale, (y - oy) * scale, w * scale, h * scale)
            crop = quartz.CGImageCreateWithImageInRect(image, rect)
            if crop is None:
                continue
            ctx = quartz.CGBitmapContextCreate(None, 8, 8, 8, 8, gray, quartz.kCGImageAlphaNone)
            quartz.CGContextDrawImage(ctx, quartz.CGRectMake(0, 0, 8, 8), crop)
            data = quartz.CGBitmapContextGetData(ctx)
            pixels = bytes(data.as_buffer(64)) if hasattr(data, "as_buffer") else bytes(data[:64])
            mean = sum(pixels) / 64
            bits = 0
            for px in pixels:
                bits = (bits << 1) | (px >= mean)
            e.crop = f"{bits:016x}"
