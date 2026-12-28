"""The Allternit Driver: one API over two engines.

Ops: read_ui, act, run_batch, verify, screenshot, zoom, wait, pixel_*,
status and router. Each op is routed (router.py), each read lands in our own
element map (element_map.py), and every window has one reader and one input
owner at a time (locks.py). A window whose tree is empty or can't see into a
drawn region reads through the vision fallback (vision/) instead or as well.

Control: halt / resume / person_activity. A halted driver, or one paused
because a person used this Mac while an agent was acting, refuses every op
and stops a running batch before its next step.
"""

from __future__ import annotations

import base64
import contextlib
import logging
import os
import sys
import threading
import time
from dataclasses import dataclass
from typing import Any, Callable, Iterator

from . import element_map as em
from . import live as lv
from . import vision as vz
from .engines.arc import ArcEngine
from .engines.cua import CuaEngine, CuaError
from .locks import WindowLocks
from .router import ARC, CUA, SOURCE_MODES, Audit, Decision, Router

log = logging.getLogger("allternit_driver")

# Cua desktop-scope tools the pixel_* ops forward (screen coordinates).
PIXEL_TOOLS = {
    "click", "double_click", "right_click", "move_cursor", "drag", "scroll",
    "type_text", "press_key", "hotkey", "get_cursor_position", "get_screen_size",
}
DEFAULT_MAX_ELEMENTS = 200
COALESCE_S = 0.25  # A reader that waited on another reader reuses a map this fresh.
PREWARM_WHILE_USED_S = 600.0  # Prewarm the frontmost app while a read happened this recently.

# Control (Agents wall D6/D7). These always answer, halted or not.
# ``own_screen`` is here too: "Bring it here" must work after a Stop. So is
# ``human_window``: it carries a person's own actions, never an agent's.
CONTROL_METHODS = frozenset({"ping", "status", "hello", "router", "halt", "resume", "person_activity", "own_screen",
                             "human_window"})
# Ops that put input on this computer. While one runs, and for
# PERSON_WINDOW_S after, a person's own input pauses the driver.
INPUT_METHODS = frozenset({"act", "run_batch", "safari_window"})
PIXEL_READS = frozenset({"get_cursor_position", "get_screen_size"})
PERSON_WINDOW_S = float(os.environ.get("ALLTERNIT_DRIVER_PERSON_WINDOW_S", "15"))
# Esc twice (Allternit Live stop path): the listen-only tap stays on this long
# after any agent input, here or on the agents' own screen, so a person who
# waits for a slow step can still stop it.
ESCAPE_WINDOW_S = float(os.environ.get("ALLTERNIT_DRIVER_ESCAPE_WINDOW_S", "120"))
# Own screen: how often an own-screen app's windows are checked for new ones to follow.
OWN_FOLLOW_S = 0.5
HALTED, PAUSED_FOR_PERSON, RUNNING = "halted", "paused_for_person", "running"


class DriverError(Exception):
    def __init__(self, code: str, message: str, data: dict[str, Any] | None = None) -> None:
        super().__init__(message)
        self.code = code
        self.data = data or {}


@dataclass
class Target:
    pid: int
    window_id: int
    app: str  # Bundle id (macOS) or app name: the router's app key.
    # The X display the window is on (Linux guests with one display per
    # agent, ":10" and up); None on macOS/Windows and for the unit's own.
    display: str | None = None

    @property
    def key(self) -> str:
        return f"{self.pid}:{self.window_id}"


def _ms(start: float) -> float:
    return round((time.perf_counter() - start) * 1000, 1)


class Driver:
    def __init__(self, cua: CuaEngine, arc: ArcEngine | None = None, native: Any | None = None, state_dir: str | None = None, os_name: str = sys.platform) -> None:
        self.os = os_name
        self.cua = cua
        self.arc = arc if arc is not None else ArcEngine()
        self.native = native  # The guest-image engine (AT-SPI on Linux, UIA on Windows); None on macOS.
        self.audit = Audit(state_dir)
        self.router = Router(os_name, state_dir, self.audit)
        self.maps = em.ElementMaps()
        self.locks = WindowLocks()
        self._snaps: dict[str, Any] = {}  # window key -> arc snapshot behind the current map
        self._targets: dict[str, Target] = {}  # window key -> target
        self._labels: dict[int, str] = {}  # pid -> app key
        self._pids: dict[str, int] = {}  # app name / bundle id -> pid
        self._last_use = float("-inf")
        self.live = lv.LiveMaps(self._observer(), self._live_refresh, self._live_forget)
        self.vision = vz.Vision(state_dir, self._shoot)
        # Control state. ``_stop`` is set while halted or paused, so a batch's
        # wait step wakes at once; ``_ctl`` guards the rest.
        self._ctl = threading.Lock()
        self._stop = threading.Event()
        self._halt: dict[str, Any] | None = None  # {"reason", "since"}
        self._person: dict[str, Any] | None = None  # {"source", "since"}
        self._last_person: dict[str, Any] | None = None
        self._inputs = 0  # Input ops in flight on the person's screen ("here").
        self._input_end = float("-inf")  # monotonic end of the last input op
        # Allternit Live own screen: apps whose windows are on the agents' hidden
        # display. Their input never arms or waits on a person pause (the person's
        # mouse is theirs), but a halt still stops it.
        self._own_pids: dict[int, str] = {}
        # Own-screen apps with a window here for a person (human_window): pid -> that
        # window, or None for all of them.
        self._human_here: dict[int, int | None] = {}
        self._own_inputs = 0
        self._own_input_end = float("-inf")
        self._own_follow: threading.Thread | None = None
        self.person_watch: Any = None  # live.macos.PersonWatch on macOS

    def _observer(self) -> lv.Observer:
        """This OS's accessibility notifications for the live map. Any failure
        leaves the base Observer: every window then reads on a timer."""
        try:
            if self.os == "darwin":
                from .live.macos import AXHub

                if self.arc.hub is None:
                    self.arc.hub = AXHub()
                return self.arc.hub
            if self.os.startswith("linux"):
                from .live.atspi import ATSPIObserver

                return ATSPIObserver()
            if self.os == "win32":
                from .live.uia import UIAObserver

                return UIAObserver()
        except Exception as e:
            log.warning("live map observer unavailable: %s", e)
        return lv.Observer()

    def start(self) -> None:
        if self.os == "darwin":
            self.arc.start()
            self._start_person_watch()
        if self._arc_ok():
            self._last_use = time.monotonic()  # Warm the frontmost app once at launch, too.
            threading.Thread(target=self._prewarm, name="arc-prewarm", daemon=True).start()
        # Cua's MCP session can take seconds to come up; the API answers
        # meanwhile (macOS reads are arc's), and a Cua call waits for it.
        if self.cua.available:
            threading.Thread(target=self.cua.start, name="cua-start", daemon=True).start()
        if self.native is not None:
            try:
                self.native.start()
            except Exception as e:  # The native engine reports its own error; reads then refuse clearly.
                log.warning("native engine start failed: %s", e)

    def _prewarm(self) -> None:
        """While computer use is active (a read in the last 10 minutes), get the
        frontmost app's window ready before anyone asks: its notification
        watch, window lookup and first walk. The first read_ui of an app the
        user just switched to is then a cached re-read. Nothing runs while no
        agent is using the driver."""
        import AppKit  # type: ignore

        ws = AppKit.NSWorkspace.sharedWorkspace()
        warmed: int | None = None
        while True:
            time.sleep(0.5)
            if time.monotonic() - self._last_use > PREWARM_WHILE_USED_S:
                continue
            try:
                front = ws.frontmostApplication()
                pid = int(front.processIdentifier()) if front is not None else None
                if pid is None or pid == warmed or pid == os.getpid():
                    continue
                warmed = pid
                t = Target(pid, self.arc.resolve(pid, None), self._label(pid))
                self._targets[t.key] = t
                self._read(t, asked=False)
            except Exception as e:  # An app without windows, or one quitting.
                log.debug("prewarm skipped: %s", e)

    def close(self) -> None:
        if self.person_watch is not None:
            self.person_watch.close()
        self.vision.close()
        self.live.close()
        self.router.save()
        self.arc.close()
        self.cua.close()
        if self.native is not None:
            try:
                self.native.close()
            except Exception:
                pass

    # ---- control: halt / resume / person input (Agents wall D6, D7) -----------------
    #
    # halt is the local-first leg of Stop all: Desktop main sends it over this
    # socket, so it works with the API hung and no network. A halted driver
    # refuses every op except the control methods and stops a running batch
    # before its next step. Person input works the same way, but only while an
    # agent is putting input on this Mac (an input op running, or one ended in
    # the last PERSON_WINDOW_S): then the driver pauses until ``resume``.

    def _start_person_watch(self) -> None:
        if os.environ.get("ALLTERNIT_DRIVER_PERSON_WATCH", "1") == "0":
            return
        try:
            from .live.macos import PersonWatch

            self.person_watch = PersonWatch(self._person_seen, self._armed,
                                            use_tap=os.environ.get("ALLTERNIT_DRIVER_PERSON_TAP", "1") != "0",
                                            listening=self._listening, on_escape=self._escape_twice)
            self.person_watch.start()
        except Exception as e:  # The person check is lost; halt still works.
            log.warning("person input watch unavailable: %s", e)
            self.person_watch = None

    def _armed(self) -> bool:
        """An agent is acting on the person's screen now, or just was."""
        return self._inputs > 0 or time.monotonic() - self._input_end < PERSON_WINDOW_S

    def _listening(self) -> bool:
        """Esc twice is watched: any agent input (here or own screen) in the last ESCAPE_WINDOW_S."""
        now = time.monotonic()
        return (self._armed() or self._own_inputs > 0 or now - self._input_end < ESCAPE_WINDOW_S
                or now - self._own_input_end < ESCAPE_WINDOW_S)

    def _escape_twice(self) -> None:
        """A person pressed Esc twice within a second (listen-only tap: the key still
        reaches their app). Stops every agent on this computer at once; Desktop
        sees the halt (source ``escape``) and sends Stop all for every run."""
        self.halt({"reason": "Esc pressed twice", "source": "escape"})

    def _on_own_screen(self, p: dict[str, Any] | None) -> bool:
        """True when an op targets an app on the agents' own screen. Any doubt is
        False, so the op is treated as "here" and a person can still take over."""
        if not self._own_pids or not p:
            return False
        try:
            if p.get("pid"):
                return self._own_window(int(p["pid"]), p.get("window_id"))
            if p.get("element"):
                key = self.maps.window_of(p["element"]) or self.vision.maps.window_of(p["element"])
                t = self._targets.get(key) if key else None
                return t is not None and self._own_window(t.pid, t.window_id)
            app = str(p.get("app") or "").strip().lower()
            pid = self._pids.get(app) if app else None
            return pid is not None and self._own_window(pid, p.get("window_id"))
        except Exception:
            return False

    def _own_window(self, pid: int, window_id: Any = None) -> bool:
        """An own-screen app's window, unless a person has it here (``human_window``)."""
        if pid not in self._own_pids:
            return False
        if pid not in self._human_here:
            return True
        here = self._human_here[pid]
        return here is not None and bool(window_id) and int(window_id) != here

    def _person_seen(self, source: str) -> bool:
        """A person used the keyboard or pointer. Pauses the driver when an
        agent is acting; otherwise only noted. True when it paused."""
        with self._ctl:
            self._last_person = {"source": source, "at": time.time()}
            if not self._armed() or self._person is not None:
                return False
            self._person = {"source": source, "since": time.time()}
            self._stop.set()
        log.info("paused: person input (%s) while an agent was acting", source)
        return True

    def gate(self, own_screen: bool = False) -> None:
        """Raise when the driver may not act: halted, or paused for a person (only
        for input on the person's own screen; ``own_screen`` ops keep going)."""
        halt, person = self._halt, self._person
        if halt is not None:
            raise DriverError("driver_halted", f"Stopped: {halt['reason']}. Resume to let agents use this computer again.", dict(halt))
        if person is not None and not own_screen:
            raise DriverError("person_active", "Paused: someone is using this computer. Resume to let agents continue.", dict(person))

    @contextlib.contextmanager
    def op(self, method: str, params: dict[str, Any] | None = None) -> Iterator[None]:
        """Every RPC goes through here: the gate for ops, and the input count
        that arms person detection for ops that put input on this computer.
        Input to an app on the agents' own screen (Allternit Live) is counted
        apart: it never arms the person pause, so the person's mouse stays theirs."""
        if method in CONTROL_METHODS:
            yield
            return
        is_input = method in INPUT_METHODS or (method.startswith("pixel_") and method[6:] not in PIXEL_READS)
        own = is_input and not method.startswith("pixel_") and self._on_own_screen(params)
        self.gate(own_screen=own)
        if not is_input:
            yield
            return
        if own:
            with self._ctl:
                self._own_inputs += 1
            try:
                yield
            finally:
                with self._ctl:
                    self._own_inputs -= 1
                    self._own_input_end = time.monotonic()
            return
        with self._ctl:
            self._inputs += 1
        try:
            # A batch marks each input step itself, so the pointer check
            # still sees a person during its waits.
            if self.person_watch is not None and method != "run_batch":
                with self.person_watch.agent_input():
                    yield
            else:
                yield
        finally:
            with self._ctl:
                self._inputs -= 1
                self._input_end = time.monotonic()

    def control(self) -> dict[str, Any]:
        state = HALTED if self._halt is not None else PAUSED_FOR_PERSON if self._person is not None else RUNNING
        return {
            "state": state, "halt": self._halt, "person": self._person, "last_person": self._last_person,
            "acting": self._armed(), "person_window_s": PERSON_WINDOW_S,
            "own_screen": self._own_screen_state(),
            "person_watch": self.person_watch.status() if self.person_watch is not None else {"mode": "off"},
        }

    def halt(self, p: dict[str, Any] | None = None) -> dict[str, Any]:
        """Stop all, local leg. Params: reason (shown in every refusal).
        Idempotent: a second halt keeps the first ``since``."""
        reason = str((p or {}).get("reason") or "Stop all").strip()[:200] or "Stop all"
        source = str((p or {}).get("source") or "").strip()[:40]
        with self._ctl:
            if self._halt is not None:
                return self.control()
            self._halt = {"reason": reason, "since": time.time(), **({"source": source} if source else {})}
            self._stop.set()
        log.info("halted: %s", reason)
        return self.control()

    def resume(self, _p: dict[str, Any] | None = None) -> dict[str, Any]:
        """Clear a halt and a person pause. Who may resume is the caller's
        check (a person's session); this socket is owner-only."""
        with self._ctl:
            self._halt = None
            self._person = None
            self._input_end = float("-inf")  # The person who resumed is not "new" input.
            self._stop.clear()
        log.info("resumed")
        return self.control()

    def person_activity(self, p: dict[str, Any] | None = None) -> dict[str, Any]:
        """A person-input signal from outside the driver (Desktop main, a
        hotkey). Same rule as the driver's own watch."""
        paused = self._person_seen(str((p or {}).get("source") or "signal")[:40])
        return {"paused": paused, **self.control()}

    # ---- Allternit Live: the agents' own screen (macOS) ---------------------------

    def _own_screen_state(self) -> dict[str, Any]:
        display = None
        if self._own_pids:
            try:
                from arc_cua.backends.macos_parking import OWN_SCREEN_NAME, SharedDisplay

                current = SharedDisplay.current()
                if current is not None:
                    display = {"id": current.id, "name": OWN_SCREEN_NAME}
            except Exception:
                display = None
        return {"apps": [{"pid": pid, "app": app} for pid, app in self._own_pids.items()], "display": display}

    def _start_own_follow(self) -> None:
        """While any app is on the agents' own screen, every OWN_FOLLOW_S move the
        windows it opens there too (the driver's own window list). Ends by itself
        when the last app comes back here."""
        with self._ctl:
            if self._own_follow is not None and self._own_follow.is_alive():
                return
            self._own_follow = threading.Thread(target=self._own_follow_loop, name="own-screen-follow", daemon=True)
            self._own_follow.start()

    def _own_follow_loop(self) -> None:
        while self._own_pids:
            for pid in list(self._own_pids):
                try:
                    self.arc.own_screen_follow(pid)
                except Exception as e:  # An app quitting or busy: try again next tick.
                    log.debug("own screen follow %s: %s", pid, e)
            time.sleep(OWN_FOLLOW_S)

    def own_screen(self, p: dict[str, Any] | None = None) -> dict[str, Any]:
        """Move apps to the agents' own hidden screen (``mode: own``) or back here
        (``mode: here``, "Bring it here"). Params: ``mode``, ``pids`` and/or
        ``apps`` (names or bundle ids; ``here`` with neither = every app).
        macOS only. Fails closed: when this Mac can't, the answer is
        ``mode: here`` with ``reason`` and nothing moved. Never raises for that."""
        p = p or {}
        mode = "own" if p.get("mode") == "own" else "here"
        pids: list[int] = []
        for raw in (p.get("pids") or [])[:16]:
            try:
                pids.append(int(raw))
            except (TypeError, ValueError):
                continue
        names = [str(a).strip() for a in (p.get("apps") or [])[:16] if str(a).strip()]
        failed: list[dict[str, Any]] = []
        if self.os != "darwin" or not self._arc_ok():
            if mode == "here":
                return {"mode": "here", "moved": [], "failed": [], **self._own_screen_state()}
            return {"mode": "here", "reason": "unsupported",
                    "message": "Agents work on their own screen only on a Mac (or a cloud computer).",
                    "moved": [], "failed": [], **self._own_screen_state()}
        for name in names:
            try:
                pids.append(self._mac_pid(name))
            except Exception as e:
                failed.append({"app": name, "reason": str(e)[:200]})
        if mode == "here" and not pids and not names:
            pids = list(self._own_pids)
        if mode == "own":
            from arc_cua.backends.macos_background import unavailable_reason

            why = unavailable_reason()
            if why is not None:
                return {"mode": "here", "reason": "background_input_unavailable", "message": why,
                        "moved": [], "failed": failed, **self._own_screen_state()}
        moved: list[dict[str, Any]] = []
        for pid in dict.fromkeys(pids):
            label = self._label(pid)
            try:
                self.arc.own_screen(pid, mode == "own")
            except Exception as e:  # TargetUnavailable and private-API refusals: this app stays here.
                failed.append({"pid": pid, "app": label, "reason": str(e)[:200]})
                if mode == "own":
                    continue
            with self._ctl:
                if mode == "own":
                    self._own_pids[pid] = label
                else:
                    self._own_pids.pop(pid, None)
                    self._human_here.pop(pid, None)
            moved.append({"pid": pid, "app": label})
        if self._own_pids:
            self._start_own_follow()
        state = self._own_screen_state()
        out: dict[str, Any] = {"mode": "own" if self._own_pids else "here", "moved": moved, "failed": failed, **state}
        if mode == "own" and not moved:
            out["reason"] = "own_screen_unavailable"
            out["message"] = failed[0]["reason"] if failed else "No app window could move to the agents' screen."
        log.info("own_screen %s: moved=%d failed=%d", mode, len(moved), len(failed))
        return out

    def human_window(self, p: dict[str, Any] | None = None) -> dict[str, Any]:
        """One app for a person, while an agent waits for them (``request_human``):
        ``op`` probe, bring, return, picture or input. See ``human_window.py``."""
        from . import human_window

        return human_window.run(self, p or {})

    def _sleep(self, seconds: float) -> None:
        """A batch's wait step: wakes at once on halt or a person pause."""
        if self._stop.wait(max(0.0, seconds)):
            self.gate()

    def _step_input(self) -> Any:
        return self.person_watch.agent_input() if self.person_watch is not None else contextlib.nullcontext()

    # ---- engines / routing -------------------------------------------------------

    def _arc_ok(self) -> bool:
        return self.os == "darwin" and self.arc.available

    def _native_ok(self) -> bool:
        return self.native is not None and bool(self.native.available)

    def _fallback(self) -> Any:
        """The engine that serves non-arc targets: the native guest engine
        when it is up, else Cua. Raises when neither can serve."""
        if self._native_ok():
            return self.native
        if self.cua.available:
            return self.cua
        raise DriverError("engine_unavailable", "no accessibility engine is available on this computer", {"engines": self.engines()})

    def capable(self, op: str) -> set[str]:
        arc, cua = self._arc_ok(), self.cua.available
        if self.os == "darwin":
            table = {
                "read": {ARC} if arc else set(),
                "wait": {ARC} if arc else set(),
                "settle": {ARC} if arc else set(),
                "menu": {ARC} if arc else set(),
                # Cua 0.34 has no run_actions: our executor runs batches on the map's engine.
                "batch": {ARC} if arc else set(),
                "verify": {ARC} if arc else set(),
                "screenshot": {ARC} if arc else set(),
            }.get(op, set())
            if cua and (op != "batch" or not arc):
                table = table | {CUA}
            return table
        # Guests (and any non-mac host): the native engine is primary; Cua
        # only when it is actually installed here.
        native_name = self.native.name if self.native is not None else ""
        if op in ("read", "wait", "settle", "menu", "batch", "verify", "screenshot"):
            if self._native_ok():
                return {native_name}
            return {CUA} if cua else set()
        if op == "pixel":
            if cua:
                return {CUA}
            if self.native is not None and bool(self.native.pixel_available):
                return {native_name}
            return set()
        # zoom, record, parse_visual_regions: Cua only.
        return {CUA} if cua else set()

    def _engine(self, name: str) -> Any:
        if self.native is not None and name == self.native.name:
            return self.native
        return self.arc if name == ARC else self.cua

    def _routed(self, op: str, app: str, run: Callable[[Decision], Any], capable: set[str] | None = None) -> Any:
        decision = self.router.choose(op, app, self.capable(op) if capable is None else capable)
        if decision.reason == "unavailable":
            raise DriverError("engine_unavailable", f"no engine can {op} here", {"engines": self.engines()})
        start = time.perf_counter()
        try:
            out = run(decision)
        except Exception as e:
            self.router.record(op, app, decision, _ms(start), False, str(e))
            raise
        self.router.record(op, app, decision, _ms(start), True)
        return out

    def engines(self) -> dict[str, Any]:
        out = {
            "arc": {"available": self._arc_ok(), "error": self.arc.error},
            "cua": {"available": self.cua.available, "error": self.cua.error,
                    "run_actions": "run_actions" in self.cua.tools},
        }
        if self.native is not None:
            out["native"] = {"name": self.native.name, "available": bool(self.native.available), "error": self.native.error}
        return out

    # ---- targets ---------------------------------------------------------------------

    def _label(self, pid: int, fallback: str = "") -> str:
        label = self._labels.get(pid)
        if label is None and self._arc_ok():
            for app in self.arc.apps():
                self._labels[app["pid"]] = app["bundle_id"] or app["name"]
            label = self._labels.get(pid)
        return label or fallback or str(pid)

    def target(self, p: dict[str, Any]) -> Target:
        if p.get("element"):
            key = self.maps.window_of(p["element"]) or self.vision.maps.window_of(p["element"])
            if key and key in self._targets:
                return self._targets[key]
        pid = int(p["pid"]) if p.get("pid") else None
        wid = int(p["window_id"]) if p.get("window_id") else None
        app = str(p.get("app") or "").strip()
        display = self._display_param(p)
        if self._arc_ok():
            if pid is None:
                pid = self._mac_pid(app)
            wid = self.arc.resolve(pid, wid)
            t = Target(pid, wid, self._label(pid, app))
        else:
            engine = self._fallback()
            wins = [w for w in engine.windows(pid) if w.get("is_on_screen", True)]
            if app:
                wins = [w for w in wins if app.lower() in str(w.get("app_name", "")).lower()]
            if display:
                # One agent's display: never fall through to another agent's window.
                wins = [w for w in wins if w.get("display") == display]
            if wid:
                wins = [w for w in wins if int(w.get("window_id", 0)) == wid] or wins
            if not wins:
                where = f" on display {display}" if display else ""
                raise DriverError("window_not_found", f"no on-screen window for {app or pid or 'the front app'}{where}")
            w = wins[0]
            t = Target(int(w["pid"]), int(w["window_id"]), str(w.get("app_name") or app or w["pid"]),
                       w.get("display") or display)
        self._targets[t.key] = t
        return t

    def _display_param(self, p: dict[str, Any]) -> str | None:
        """``display`` (":10") on a Linux guest call; refused elsewhere, where
        the driver has one screen."""
        raw = p.get("display")
        if raw in (None, ""):
            return None
        if not self.os.startswith("linux"):
            raise DriverError("bad_input", "display applies to Linux computers only")
        from .engines.atspi import check_display

        try:
            return check_display(raw)
        except Exception as e:
            raise DriverError("bad_input", str(e)) from e

    def _mac_pid(self, app: str) -> int:
        import AppKit  # type: ignore

        ws = AppKit.NSWorkspace.sharedWorkspace()
        if not app:
            front = ws.frontmostApplication()
            if front is None:
                raise DriverError("window_not_found", "no frontmost app")
            return int(front.processIdentifier())
        q = app.lower()
        pid = self._pids.get(q)
        if pid is not None:
            running = AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
            if running is not None and not running.isTerminated():
                return pid
        for a in ws.runningApplications():
            name, bundle = str(a.localizedName() or ""), str(a.bundleIdentifier() or "")
            if q in (name.lower(), bundle.lower()):
                self._pids[q] = int(a.processIdentifier())
                return self._pids[q]
        raise DriverError("app_not_running", f"{app} isn't running")

    # ---- read_ui ---------------------------------------------------------------------

    def read_ui(self, p: dict[str, Any]) -> dict[str, Any]:
        """Tree of a window as our element map. Params: app | pid [+ window_id],
        query, max_elements (default 200), since (a version: answer only the
        changes), fresh (skip the no-change shortcut), crops (attach crop hashes),
        paths (add each element's tree path: replay locators),
        vision (auto | off | only: the vision fallback switch, default auto),
        target (ground this description to one element id), zoom (auto |
        always | never: zoom-and-reground for target)."""
        start = time.perf_counter()
        self._last_use = time.monotonic()
        mode = str(p.get("vision") or "auto")
        if mode not in SOURCE_MODES:
            raise DriverError("bad_input", f"vision must be one of {', '.join(SOURCE_MODES)}")
        t = self.target(p)
        version: em.Version | None = None
        ax_error: str | None = None
        if mode != "only":
            try:
                version, info, t = self._read_tree(t, p)
            except DriverError:
                raise
            except Exception as e:  # No tree at all: vision may still read the window.
                if mode == "off":
                    raise
                ax_error = f"{type(e).__name__}: {e}"
        elements = list(version.elements.values()) if version is not None else []
        decision = self.router.choose_source(t.app, elements, mode, ax_error)
        if version is not None:
            out = self._answer(t, version, info, p)
        else:
            out = {"window": {"pid": t.pid, "window_id": t.window_id, "app": t.app, **({"display": t.display} if t.display else {})}, "engine": None, "cached": False}
        out["source"] = decision.source
        out["source_reason"] = decision.reason
        if decision.source != "ax":
            try:
                vver, _shot = self.vision.read(t, decision.regions, elements, fresh=bool(p.get("fresh")))
                self._merge_vision(out, t, vver, decision.source, p)
            except Exception as e:
                state = getattr(e, "state", "error")
                if version is None:
                    raise DriverError("vision_unavailable", f"this window has no usable tree and vision isn't ready: {e}",
                                      {"vision": {**self.vision.status(), "state": state}, **({"ax_error": ax_error} if ax_error else {})}) from e
                out["vision"] = {"state": state, "error": str(e)[:300]}
        if p.get("target"):
            candidates = elements + list(self._vision_elements(t.key))
            try:
                out["grounded"] = self.vision.ground(t, str(p["target"]), candidates, str(p.get("zoom") or "auto"))
            except Exception as e:
                out["grounded"] = {"status": "unavailable", "state": getattr(e, "state", "error"), "error": str(e)[:300]}
        out["ms"] = _ms(start)
        return out

    def _read_tree(self, t: Target, p: dict[str, Any]) -> tuple[em.Version, dict[str, Any], Target]:
        try:
            version, info = self._read(t, fresh=bool(p.get("fresh")), crops=bool(p.get("crops")))
        except Exception as e:
            # The app's window, resolved without a notification since, closed
            # quietly (in the background): resolve it again once.
            if p.get("window_id") or type(e).__name__ != "TargetUnavailable" or not self._arc_ok():
                raise
            self.arc.forget_window(t.pid)
            self.live.drop(t.key, "window gone")
            t = self.target(p)
            version, info = self._read(t, fresh=bool(p.get("fresh")), crops=bool(p.get("crops")))
        return version, info, t

    def _vision_elements(self, key: str) -> list[em.Element]:
        cur = self.vision.maps.window(key).current
        return list(cur.elements.values()) if cur is not None else []

    def _merge_vision(self, out: dict[str, Any], t: Target, vver: em.Version, source: str, p: dict[str, Any]) -> None:
        """Put a vision map into a read_ui answer: the whole answer for a
        vision-only read, extra elements for a hybrid one."""
        limit = p.get("max_elements", DEFAULT_MAX_ELEMENTS)
        kept, total = em.select(vver.elements.values(), p.get("query"), int(limit) if limit else None)
        rows = [e.public() for e in kept]
        out["marks"] = len(vver.elements)
        if source == "vision":
            out.update(version=vver.number, engine="vision", cached=False)
            for k in ("diff", "reset", "elements", "total", "truncated"):
                out.pop(k, None)
            since = p.get("since")
            if since is not None:
                diff = self.vision.maps.window(t.key).diff(int(since))
                if diff is not None:
                    out["diff"] = diff
                    return
                out["reset"] = True
            out["elements"], out["total"] = rows, total
            if len(kept) < total and not p.get("query"):
                out["truncated"] = True
            return
        out["vision_version"] = vver.number
        if "elements" in out:
            out["elements"].extend(rows)
            out["total"] = out.get("total", 0) + total
        else:
            out["vision_elements"] = rows

    def _read(self, t: Target, fresh: bool = False, crops: bool = False, asked: bool = True) -> tuple[em.Version, dict[str, Any]]:
        """The window's map. A watched, clean window answers from the live map
        with no accessibility call; a dirty one is patched first; ``fresh``
        (a forced refresh) and first sight walk the whole window."""
        self.live.ensure(t.key, t.pid, t.window_id, asked)

        def run(d: Decision) -> tuple[em.Version, dict[str, Any]]:
            with self.locks.reader(t.key) as waited:
                cur = self.maps.window(t.key).current
                mode = "full"
                if not fresh and not crops and cur is not None and cur.engine == d.engine:
                    mode = self.live.serve(t.key)
                    if mode is None or (waited and time.monotonic() - cur.meta.get("_at", 0) < COALESCE_S):
                        return cur, {"engine": d.engine, "cached": True}
                return self._walk(t, d.engine, full=mode == "full", crops=crops), {"engine": d.engine, "cached": False}

        return self._routed("read", t.app, run)

    def _walk(self, t: Target, engine: str, full: bool, crops: bool = False) -> em.Version:
        """Re-read one window into its map (reader lock held): a patch or a full
        walk on arc; a read on Cua (narrow while the window is degraded)."""
        full = self.live.begin(t.key) or full
        if engine == ARC:
            nodes, meta, snap = self.arc.read(t.pid, t.window_id, full=full)
            self._snaps[t.key] = snap
        else:
            w = self.live.get(t.key)
            narrow = lv.DEGRADED_MAX_ELEMENTS if w is not None and w.degraded else None
            nodes, meta = self._engine(engine).read(t.pid, t.window_id, max_elements=narrow)
        origin = nodes[0].bounds[:2] if nodes and nodes[0].bounds else (0.0, 0.0)
        elements = em.build(nodes, origin)
        if crops and engine == ARC:
            self.arc.crop_hashes(t.pid, t.window_id, elements)
        meta["_at"] = time.monotonic()
        version, _ = self.maps.record(t.key, elements, engine, meta)
        self.live.done(t.key, full)
        self.router.mark_degraded(t.app, meta.get("degraded"))
        return version

    def _live_refresh(self, key: str, full: bool) -> None:
        """The live map's worker: patch a window after its notifications."""
        t = self._targets.get(key)
        cur = self.maps.window(key).current
        if t is None or cur is None:
            return
        with self.locks.reader(key):
            try:
                self._walk(t, cur.engine, full)
            except Exception as e:
                if type(e).__name__ != "TargetUnavailable":
                    raise
                if self.arc.running(t.pid):
                    raise lv.WindowGone(str(e)) from e
                raise lv.AppGone(str(e)) from e

    def _live_forget(self, key: str) -> None:
        """A window left the live map (idle, evicted, or its app quit)."""
        t = self._targets.pop(key, None)
        self._snaps.pop(key, None)
        self.maps.forget(key)
        if t is not None and t.pid in self._own_pids and self._arc_ok() and self.arc.running(t.pid):
            return  # Releasing it would bring its windows back here while an agent waits.
        if t is not None and self._arc_ok() and not any(o.pid == t.pid for o in self._targets.values()):
            self.arc.release(t.pid)
            self._labels.pop(t.pid, None)

    def _display_id(self, window_id: int | None) -> str | None:
        """macOS: the display a window is on (CGDirectDisplayID as a string, the same
        id Desktop's per-display cursor windows report), for computer events'
        ``display_id``. None anywhere else, or when the window server won't say."""
        if self.os != "darwin" or not window_id:
            return None
        try:
            import Quartz  # type: ignore

            info = Quartz.CGWindowListCopyWindowInfo(Quartz.kCGWindowListOptionIncludingWindow, int(window_id))
            if not info:
                return None
            b = info[0]["kCGWindowBounds"]
            center = (float(b["X"]) + float(b["Width"]) / 2, float(b["Y"]) + float(b["Height"]) / 2)
            err, ids, count = Quartz.CGGetDisplaysWithPoint(center, 1, None, None)
            return str(int(ids[0])) if not err and count else None
        except Exception:
            return None

    def _answer(self, t: Target, version: em.Version, info: dict[str, Any], p: dict[str, Any]) -> dict[str, Any]:
        meta = version.meta
        out: dict[str, Any] = {
            "window": {"pid": t.pid, "window_id": t.window_id, "app": meta.get("app") or t.app, "title": meta.get("title"),
                       **({"display": t.display} if t.display else {}),
                       **({"display_id": did} if (did := self._display_id(t.window_id)) else {})},
            "version": version.number,
            "engine": info["engine"],
            "cached": info["cached"],
            "live": self.live.state(t.key),
        }
        degraded = self.router.degraded.get(t.app)
        if degraded:
            out["degraded"] = True
            out["degraded_reason"] = degraded
        paths = bool(p.get("paths"))
        since = p.get("since")
        if since is not None:
            diff = self.maps.window(t.key).diff(int(since), paths)
            if diff is not None:
                out["diff"] = diff
                return out
            out["reset"] = True  # That version is gone: here is the whole map.
        limit = p.get("max_elements", DEFAULT_MAX_ELEMENTS)
        kept, total = em.select(version.elements.values(), p.get("query"), int(limit) if limit else None)
        out["elements"] = [e.public(paths) for e in kept]
        out["total"] = total
        if len(kept) < total and not p.get("query"):
            out["truncated"] = True
        return out

    # ---- act -------------------------------------------------------------------------

    def act(self, p: dict[str, Any]) -> dict[str, Any]:
        """Act on an element id: click, double_click, right_click, set_value,
        type, select, press (key), focus; or ``menu`` with ``path`` and a window.
        ``version`` pins the map the action was planned on: an older one is
        refused with the fresh map.

        ``focus: false`` (``set_value`` only) writes the value through
        accessibility on that element and nothing else: no focus step and no
        key-typing fallback. Focusing a field in a window that isn't key makes
        that window key, and the person's typing then goes into it (Safari
        spike, 2026-11-26), so ``use_credential`` uses this on the person's
        own computer. A field that refuses the write answers ``value_rejected``."""
        start = time.perf_counter()
        op = str(p.get("op") or "click")
        focus = _focus_arg(p)
        if focus is False:
            if op not in ("set_value", "type"):
                raise DriverError("bad_input", "focus: false applies to set_value and type only")
            if str(p.get("id") or "").startswith("v"):
                # A vision element is a pixel position: writing to it means
                # clicking and typing at the screen, which is exactly what
                # focus: false must never do.
                raise DriverError("bad_input", "focus: false needs an accessibility element id from read_ui, not a vision element")
        if op == "menu":
            out = self._menu(self.target(p), p.get("path"))
            out["ms"] = _ms(start)
            return out
        eid = str(p.get("id") or "")
        if eid.startswith("v"):
            out = self._act_vision(eid, op, p.get("value"), p.get("key"))
            out["ms"] = _ms(start)
            return out
        key = self.maps.window_of(eid)
        if not key or key not in self._targets:
            raise DriverError("unknown_element", f"{eid} isn't in any element map; call read_ui first")
        t = self._targets[key]
        wm = self.maps.window(key)
        self._read(t)  # Up to date with every notification so far (no AX call when clean).
        try:
            cur = wm.check(int(p["version"]) if p.get("version") is not None else None)
        except em.StaleVersion:
            fresh = self.read_ui({"pid": t.pid, "window_id": t.window_id})
            return {"status": "stale_version", "map": fresh, "ms": _ms(start)}
        out = self._act_on(t, cur, eid, op, p.get("value"), p.get("key"), focus=focus)
        out["ms"] = _ms(start)
        return out

    def _act_on(
        self, t: Target, cur: em.Version, eid: str, op: str, value: Any, key: str | None, focus: bool | None = None,
    ) -> dict[str, Any]:
        element = cur.elements.get(eid)
        if element is None:
            raise DriverError("element_gone", f"{eid} is not in version {cur.number}")
        before = cur.number
        with self.locks.input(t.key):
            start = time.perf_counter()
            d = Decision(cur.engine, "map")
            try:
                if focus is False and cur.engine != ARC:
                    # Value write only (see act) on the engines without arc's
                    # no-focus AXValue path (below): their direct value setter
                    # (AT-SPI text, UIA ValuePattern), never focus, never keys.
                    # Cua has no proven focus-free setter, so it refuses.
                    writer = getattr(self._engine(cur.engine), "write_value_only", None)
                    if writer is None or op != "set_value":
                        raise DriverError("unsupported_op", f"the {cur.engine} engine can't {op} without focusing the field")
                    if not writer(t.pid, t.window_id, element.native, "" if value is None else str(value)):
                        raise DriverError("value_rejected", "the field rejected the value, and focus:false allows no typing")
                    status, settled = "done", None
                    cur, _ = self._read(t, fresh=True)
                elif op == "press" and cur.engine == ARC and self.cua.available:
                    # arc's Skylight key posting can take the whole sidecar
                    # down (SIGSEGV in the private SPI path on macOS 14).
                    # Key input runs on the Cua engine instead — the same
                    # engine the pixel key ops route to. The key goes to the
                    # window's focus (arc map natives are arc element ids,
                    # not Cua tokens, so no element token is passed).
                    self.cua.act(t.pid, t.window_id, {}, op, value, key)
                    status, settled = "done", None
                    cur, _ = self._read(t, fresh=True)
                    d = Decision(CUA, "map")
                elif op in ("set_value", "type") and cur.engine == ARC:
                    # Same crash class as press: arc types into web fields
                    # (and any field that only takes keys) by borrowing key
                    # focus through SkyLight's private SPI, which SIGSEGVs
                    # the sidecar on macOS 14 when the app isn't frontmost.
                    # Write the value through accessibility (focus + AXValue,
                    # read back; no SkyLight); a field that refuses it is
                    # typed into on the Cua engine. ``focus`` false (use_credential)
                    # never focuses and never types. Safari fields that refuse
                    # the value go through the Safari key queue: Safari sends
                    # keys to its key window whatever window they name.
                    text = "" if value is None else str(value)
                    snap = self._snaps[t.key]
                    if self.arc.write_value(snap, element.native, text, replace=op == "set_value", focus=focus):
                        d = Decision(ARC, "map")
                    elif focus is False:
                        raise DriverError("value_rejected", "the field rejected the value, and focus:false allows no typing")
                    elif self.arc.is_safari(t.pid):
                        try:
                            self.arc.type_queued(snap, element.native, text, replace=op == "set_value")
                        except Exception as e:
                            raise _coded(e) from e
                        d = Decision(ARC, "map")
                    elif self.cua.available:
                        self.cua.act(t.pid, t.window_id, {}, "type", text, None)
                        d = Decision(CUA, "map")
                    else:
                        raise DriverError("unsupported_op", "this field refuses an accessibility value write and no key-input engine is available")
                    status, settled = "done", None
                    cur, _ = self._read(t, fresh=True)
                elif cur.engine == ARC:
                    res = self.arc.act(self._snaps[t.key], element.native, op, value, key)
                    status = res.status
                    if res.snapshot is not None:
                        self._snaps[t.key] = res.snapshot
                        nodes = self.arc.nodes(res.snapshot)
                        meta = {**self.arc.meta(res.snapshot), "_at": time.monotonic()}
                        origin = nodes[0].bounds[:2] if nodes and nodes[0].bounds else (0.0, 0.0)
                        cur, _ = self.maps.record(t.key, em.build(nodes, origin), ARC, meta)
                        self.live.done(t.key, False)
                    settled = getattr(res, "settled", None)
                else:
                    self._engine(cur.engine).act(t.pid, t.window_id, element.native, op, value, key)
                    status, settled = "done", None
                    cur, _ = self._read(t, fresh=True)
            except Exception as e:
                self.router.record("act", t.app, d, _ms(start), False, str(e))
                raise
            self.router.record("act", t.app, d, _ms(start), status == "done")
        out: dict[str, Any] = {"status": status, "version": cur.number, "engine": d.engine}
        if settled is not None:
            out["settled"] = {"reacted": settled.reacted, "timed_out": settled.timed_out, "ms": settled.elapsed_ms}
        if status == "done" and focus is False:
            # A value-only write carries secrets (use_credential): the reply
            # never echoes the element diff, which would hold the new value.
            pass
        elif status == "done":
            diff = self.maps.window(t.key).diff(before)
            if diff is not None:
                out["changes"] = diff
        else:  # changed / stale: the app moved under the plan; hand back the fresh map.
            out["map"] = self._answer(t, cur, {"engine": cur.engine, "cached": False}, {})
        return out

    def _act_vision(self, eid: str, op: str, value: Any, key: str | None) -> dict[str, Any]:
        """Act on a vision element: a pixel action at its centre, after the
        pixel freshness check. Same ops as a tree element except menu."""
        found = self.vision.locate(eid)
        if found is None or found[0] not in self._targets:
            raise DriverError("unknown_element", f"{eid} isn't in any element map; call read_ui first")
        wkey, element = found
        t = self._targets[wkey]
        if op not in ("click", "focus", "select", "set_value", "type", "double_click", "right_click", "press"):
            raise DriverError("unsupported_op", f"{op} isn't an element action")
        if not self.cua.available:
            raise DriverError("engine_unavailable", "acting on a vision element needs Cua's pixel input")

        def px(tool: str, args: dict[str, Any]) -> None:
            # Window-targeted: Cua maps window-local screenshot px to the
            # screen itself (any display, any backing scale) and sends keys
            # to this pid.
            self.cua.pixel(tool, {"pid": t.pid, "window_id": t.window_id, **args})

        # Pixel input lands on whatever is under the pointer: like pixel_*, it
        # owns all input (desktop_input) from the freshness check to the end.
        with self.locks.desktop_input():
            s0 = time.perf_counter()
            d = Decision("vision", "map")
            try:
                fresh, (x, y) = self.vision.fresh_point(t, element)
                if fresh:
                    if op == "double_click":
                        px("click", {"x": x, "y": y, "count": 2})
                    elif op == "right_click":
                        px("click", {"x": x, "y": y, "button": "right"})
                    elif op != "press":
                        px("click", {"x": x, "y": y})
                    if op in ("set_value", "type"):
                        if op == "set_value":
                            px("hotkey", {"keys": ["cmd" if self.os == "darwin" else "ctrl", "a"]})
                        px("type_text", {"text": "" if value is None else str(value)})
                    elif op == "press":
                        from .engines.cua import _cua_key

                        px("press_key", {"key": _cua_key(key or "return")})
            except Exception as e:
                self.router.record("act", t.app, d, _ms(s0), False, str(e))
                raise
            self.router.record("act", t.app, d, _ms(s0), fresh)
        self.vision.invalidate(t.key)
        if not fresh:  # The region changed since the read: hand back the fresh map.
            return {"status": "stale_version", "map": self.read_ui({"pid": t.pid, "window_id": t.window_id})}
        return {"status": "done", "engine": "vision", "source": "vision", "point": [round(x, 1), round(y, 1)]}

    def _menu(self, t: Target, path: Any) -> dict[str, Any]:
        parts = [s.strip() for s in (path.split(">") if isinstance(path, str) else list(path or [])) if str(s).strip()]
        if not parts:
            raise DriverError("bad_input", "menu needs a path such as 'File > Save'")
        prev = self.maps.window(t.key).current

        def run(d: Decision) -> None:
            with self.locks.input(t.key):
                self._engine(d.engine).menu(t.pid, t.window_id, parts)

        self._routed("menu", t.app, run)
        cur, info = self._read(t, fresh=True)
        out: dict[str, Any] = {"status": "done", "version": cur.number, "engine": info["engine"]}
        if prev is not None and (diff := self.maps.window(t.key).diff(prev.number)) is not None:
            out["changes"] = diff
        return out

    # ---- conditions (wait_for / expect / verify) ------------------------------------------

    @staticmethod
    def check(version: em.Version, cond: dict[str, Any]) -> tuple[bool, str]:
        """Evaluate one bounded check on a map: id | role/name selector, then
        gone / text / value / enabled. All given parts must hold."""
        matches = list(version.elements.values())
        if cond.get("id"):
            e = version.elements.get(cond["id"])
            matches = [e] if e is not None else []
        if cond.get("role"):
            role = str(cond["role"]).removeprefix("AX").lower()
            matches = [e for e in matches if e.role.lower() == role]
        if cond.get("name"):
            name = str(cond["name"]).lower()
            matches = [e for e in matches if name in e.name.lower()]
        selector = any(cond.get(k) for k in ("id", "role", "name"))
        if cond.get("gone"):
            return (not matches, "gone" if not matches else f"{len(matches)} still present")
        if selector and not matches:
            return False, "no element matches"
        if "text" in cond:
            text = str(cond["text"]).lower()
            hit = any(text in e.name.lower() or text in em._text(e.value).lower() for e in matches)
            if not hit:
                return False, f"no match shows {cond['text']!r}"
        if "value" in cond:
            want = str(cond["value"])
            if not any(em._text(e.value) == want for e in matches):
                got = em._text(matches[0].value) if matches else ""
                return False, f"value is {got!r}, not {want!r}"
        if "enabled" in cond and not any(e.enabled == bool(cond["enabled"]) for e in matches):
            return False, f"enabled is not {bool(cond['enabled'])}"
        return True, "ok"

    def _await(self, t: Target, cond: dict[str, Any], timeout_ms: int) -> tuple[bool, str, em.Version]:
        deadline = time.monotonic() + max(0, timeout_ms) / 1000
        version, _ = self._read(t)
        while True:
            ok, why = self.check(version, cond)
            if ok or time.monotonic() >= deadline:
                return ok, why, version
            remaining = deadline - time.monotonic()
            if version.engine == ARC and t.key in self._snaps:
                with self.locks.reader(t.key):
                    snap = self.arc.wait(self._snaps[t.key], timeout_s=min(remaining, 1.0))
                self._snaps[t.key] = snap
                nodes = self.arc.nodes(snap)
                origin = nodes[0].bounds[:2] if nodes and nodes[0].bounds else (0.0, 0.0)
                version, _ = self.maps.record(t.key, em.build(nodes, origin), ARC, {**self.arc.meta(snap), "_at": time.monotonic()})
            else:
                time.sleep(min(remaining, 0.15))
                version, _ = self._read(t, fresh=True)

    # ---- run_batch -----------------------------------------------------------------

    def run_batch(self, p: dict[str, Any]) -> dict[str, Any]:
        """Ordered steps, each one of {act: {id, op, value?, key?}},
        {menu: path}, {pixel: {tool, args}}, {wait: ms}, with optional
        ``wait_for`` (before) and ``expect`` (after) checks and ``timeout_ms``.
        Stops at the first failed step or check; ends with one observe and a
        cross-check by the other engine."""
        start = time.perf_counter()
        steps = list(p.get("steps") or [])
        if not steps:
            raise DriverError("bad_input", "run_batch needs steps")
        first_id = next((s["act"]["id"] for s in steps if isinstance(s.get("act"), dict) and s["act"].get("id")), None)
        t = self.target({**p, "element": first_id})
        wm = self.maps.window(t.key)
        self._read(t)  # Up to date with every notification so far (no AX call when clean).
        if p.get("version") is not None:
            try:
                wm.check(int(p["version"]))
            except em.StaleVersion:
                return {"ok": False, "status": "stale_version", "map": self.read_ui({"pid": t.pid, "window_id": t.window_id}), "ms": _ms(start)}
        initial = wm.current.number
        batch_engine = self.router.choose("batch", t.app, self.capable("batch"))
        results: list[dict[str, Any]] = []
        failed_at: int | None = None
        stopped: str | None = None
        engines_used: set[str] = set()
        for i, step in enumerate(steps):
            s0 = time.perf_counter()
            timeout = int(step.get("timeout_ms", 3000))
            res: dict[str, Any] = {"i": i}
            try:
                self.gate()  # Halted, or a person took over: stop before this step.
                if step.get("wait_for"):
                    ok, why, _ = self._await(t, step["wait_for"], timeout)
                    if not ok:
                        raise DriverError("wait_for_failed", why)
                    self.gate()
                if isinstance(step.get("act"), dict) and str(step["act"].get("id") or "").startswith("v"):
                    a = step["act"]
                    with self._step_input():
                        out = self._act_vision(str(a["id"]), str(a.get("op") or "click"), a.get("value"), a.get("key"))
                    engines_used.add("vision")
                    if out["status"] != "done":
                        raise DriverError(out["status"], f"the window changed before step {i}")
                elif isinstance(step.get("act"), dict):
                    a = step["act"]
                    cur = wm.current
                    with self._step_input():
                        out = self._act_on(t, cur, str(a.get("id")), str(a.get("op") or "click"), a.get("value"), a.get("key"),
                                           focus=_focus_arg(a))
                    engines_used.add(out["engine"])
                    if out["status"] != "done":
                        raise DriverError(out["status"], f"the window changed before step {i}")
                elif step.get("menu"):
                    with self._step_input():
                        engines_used.add(self._menu(t, step["menu"])["engine"])
                elif isinstance(step.get("pixel"), dict):
                    with self._step_input():
                        self.pixel(str(step["pixel"].get("tool")), dict(step["pixel"].get("args") or {}))
                    engines_used.add(CUA)
                elif step.get("wait") is not None:
                    self._sleep(min(float(step["wait"]), 10_000) / 1000)
                elif not step.get("wait_for"):
                    raise DriverError("bad_input", f"step {i} has nothing to do")
                if step.get("expect"):
                    ok, why, _ = self._await(t, step["expect"], int(step.get("timeout_ms", 1500)))
                    if not ok:
                        raise DriverError("expect_failed", why)
                res["status"] = "ok"
            except DriverError as e:
                res.update(status="failed", code=e.code, error=str(e))
                failed_at = i
            except Exception as e:
                res.update(status="failed", code="error", error=str(e)[:300])
                failed_at = i
            res["ms"] = _ms(s0)
            results.append(res)
            if failed_at is not None:
                if res.get("code") in ("driver_halted", "person_active"):
                    stopped = res["code"]
                break
        self.router.record("batch", t.app, batch_engine, _ms(start), failed_at is None)
        final, info = self._read(t, fresh=True)  # The one observe.
        out: dict[str, Any] = {
            "ok": failed_at is None, "steps": results, "version": final.number, "engine": info["engine"],
            "cross_check": self._cross_check(t, steps, engines_used, final),
        }
        if failed_at is not None:
            out["failed_at"] = failed_at
        if stopped is not None:
            out["stopped"] = stopped  # driver_halted | person_active: the rest of the batch did not run.
        diff = wm.diff(initial)
        out["changes"] = diff if diff is not None else self._answer(t, final, info, {})
        out["ms"] = _ms(start)
        return out

    def _cross_check(self, t: Target, steps: list[dict[str, Any]], used: set[str], final: em.Version) -> dict[str, Any]:
        """One cheap confirm by the engine that didn't run the batch. macOS: arc's
        freshness check (the final expect on a fresh, uncached walk). Elsewhere:
        Cua's verify_state on the final expect."""
        last = next((s["expect"] for s in reversed(steps) if s.get("expect")), None)
        if last is None:
            return {"skipped": "no expect to confirm"}
        start = time.perf_counter()
        try:
            if self._arc_ok():
                ok, why = self.check(final, last) if final.engine == ARC else self.check(self._read(t, fresh=True)[0], last)
                return {"engine": ARC, "ok": ok, "detail": why, "ms": _ms(start)}
            expect = _cua_predicate(last)
            if final.engine == CUA and self.cua.available and expect is not None:
                r = self.cua.verify(t.pid, t.window_id, [expect], timeout_ms=0)
                return {"engine": CUA, "ok": _cua_verified(r), "detail": r.get("_text", "")[:200], "ms": _ms(start)}
            if expect is None:
                return {"skipped": "check not expressible as verify_state"}
            # One-engine guests: the batch already ended with one fresh
            # observe; confirm the expect on that map.
            ok, why = self.check(final, last)
            return {"engine": final.engine, "ok": ok, "detail": why, "ms": _ms(start)}
        except Exception as e:
            return {"engine": CUA if not self._arc_ok() else ARC, "ok": None, "detail": str(e)[:200], "ms": _ms(start)}

    # ---- verify / wait ------------------------------------------------------------------

    def verify(self, p: dict[str, Any]) -> dict[str, Any]:
        """Bounded checks (role, name, text, gone, value, enabled) on a fresh read."""
        start = time.perf_counter()
        checks = list(p.get("checks") or [])
        if not checks:
            raise DriverError("bad_input", "verify needs checks")
        t = self.target({**p, "element": next((c.get("id") for c in checks if c.get("id")), None)})

        def run(d: Decision) -> list[dict[str, Any]]:
            preds = [_cua_predicate(c) for c in checks]
            if d.engine == CUA and all(preds):
                r = self.cua.verify(t.pid, t.window_id, preds, timeout_ms=int(p.get("timeout_ms", 0)))
                ok = _cua_verified(r)
                return [{"check": c, "ok": ok, "detail": "verify_state"} for c in checks]
            version = self._read(t, fresh=True)[0]
            out = []
            for c in checks:
                ok, why = self.check(version, c)
                out.append({"check": c, "ok": ok, "detail": why})
            return out

        results = self._routed("verify", t.app, run)
        if not all(r["ok"] for r in results) and self.router.sources.get(t.app, {}).get("source") in ("vision", "hybrid"):
            # The window reads through vision: checks the tree can't see (a
            # canvas label, a drawn status) are checked on fresh marks too.
            try:
                vver, _ = self.vision.read(t, fresh=True)
                for r in results:
                    if not r["ok"]:
                        ok, why = self.check(vver, r["check"])
                        if ok:
                            r.update(ok=True, detail="ok (vision)")
            except Exception as e:
                log.info("vision verify skipped: %s", e)
        return {"ok": all(r["ok"] for r in results), "results": results, "ms": _ms(start)}

    def wait(self, p: dict[str, Any]) -> dict[str, Any]:
        """Wait for a condition (``for``) or for the window to change/settle, up to timeout_ms."""
        start = time.perf_counter()
        t = self.target(p)
        timeout = int(p.get("timeout_ms", 2000))
        if p.get("for"):
            ok, why, version = self._await(t, p["for"], timeout)
            return {"ok": ok, "detail": why, "version": version.number, "ms": _ms(start)}
        before = self._read(t)[0].number

        def run(d: Decision) -> em.Version:
            if d.engine == ARC and t.key in self._snaps:
                snap = self.arc.wait(self._snaps[t.key], timeout_s=timeout / 1000)
                self._snaps[t.key] = snap
                nodes = self.arc.nodes(snap)
                origin = nodes[0].bounds[:2] if nodes and nodes[0].bounds else (0.0, 0.0)
                return self.maps.record(t.key, em.build(nodes, origin), ARC, {**self.arc.meta(snap), "_at": time.monotonic()})[0]
            deadline = time.monotonic() + timeout / 1000
            while True:  # The live map patches on each notification; poll it, not the app.
                v = self._read(t)[0]
                if v.number != before or time.monotonic() >= deadline:
                    return v
                time.sleep(0.02)

        version = self._routed("wait", t.app, run)
        out: dict[str, Any] = {"ok": True, "changed": version.number != before, "version": version.number, "ms": _ms(start)}
        if version.number != before and (diff := self.maps.window(t.key).diff(before)) is not None:
            out["changes"] = diff
        return out

    # ---- pixels ------------------------------------------------------------------------

    def safari_window(self, p: dict[str, Any]) -> dict[str, Any]:
        """One agent run's own Safari window (macOS): ``op`` "open" opens a window in
        the "Allternit Agent" profile and returns its ``pid`` + ``window_id``; "close"
        with those closes it. Only windows this driver opened can be closed. A missing
        profile that can't be made by script is ``profile_missing`` (data: reason,
        profile, steps for Desktop's setup card)."""
        if not self._arc_ok():
            raise DriverError("engine_unavailable", "Safari agent windows need the arc engine (macOS)")
        op = str(p.get("op") or "open")
        try:
            out = self.arc.safari_window(op, p.get("pid"), p.get("window_id"),
                                         create_profile=p.get("create_profile", True) is not False)
        except ValueError as e:
            raise DriverError("bad_input", str(e)) from e
        except Exception as e:
            raise _coded(e) from e
        if op == "close" and out.get("closed"):
            self.arc.forget_window(int(p["pid"]))
        return out

    def screenshot(self, p: dict[str, Any]) -> dict[str, Any]:
        """PNG of a window (app / pid / window_id) or, with none given, the
        desktop; on Linux, ``display`` picks an agent's screen (the live view of
        that agent's run)."""
        start = time.perf_counter()
        window = any(p.get(k) for k in ("app", "pid", "window_id"))
        t = self.target(p) if window else None
        display = (t.display if t is not None else None) or self._display_param(p)
        native_name = self.native.name if self.native is not None else ""
        if t is None and display and self._native_ok():
            capable = {native_name}
        else:
            capable = self.capable("screenshot") if t else ({CUA} if self.cua.available else set())

        def run(d: Decision) -> dict[str, Any]:
            if d.engine == ARC and t is not None:
                png, scale = self.arc.screenshot(t.pid, t.window_id)
                return {"png": base64.b64encode(png).decode(), "scale": scale}
            engine = self._engine(d.engine)
            if display and engine is self.native:
                png = engine.screenshot(t.pid if t else None, t.window_id if t else None, display=display)
            else:
                png = engine.screenshot(t.pid if t else None, t.window_id if t else None)
            out = {"png": base64.b64encode(png).decode()}
            if display:
                out["display"] = display
            return out

        out = self._routed("screenshot", t.app if t else "desktop", run, capable)
        out["ms"] = _ms(start)
        return out

    def zoom(self, p: dict[str, Any]) -> dict[str, Any]:
        """Cropped image of a window region [x1, y1, x2, y2] in screenshot pixels."""
        start = time.perf_counter()
        t = self.target(p)
        region = p.get("region")
        if not isinstance(region, list) or len(region) != 4:
            raise DriverError("bad_input", "zoom needs region [x1, y1, x2, y2]")
        png = self._routed("zoom", t.app, lambda d: self.cua.zoom(t.pid, t.window_id, [float(v) for v in region]))
        return {"png": base64.b64encode(png).decode(), "ms": _ms(start)}

    def _shoot(self, t: Target) -> vz.Shot:
        """A window screenshot for the vision fallback, with the window's
        top-left in screen points and its image px per point."""
        if self._arc_ok():
            png, scale = self.arc.screenshot(t.pid, t.window_id)
            origin = _quartz_window_origin(t.window_id)
        else:
            engine = self._fallback()
            png = engine.screenshot(t.pid, t.window_id)
            origin, width = (0.0, 0.0), 0.0
            for w in engine.windows(t.pid):
                if int(w.get("window_id", 0)) == t.window_id:
                    b = w.get("bounds") or w.get("frame") or {}
                    origin = (float(b.get("x", 0)), float(b.get("y", 0)))
                    width = float(b.get("width", b.get("w", 0)) or 0)
                    break
            scale = vz.png_size(png)[0] / width if width else 1.0
        if origin is None:
            cur = self.maps.window(t.key).current
            first = next(iter(cur.elements.values()), None) if cur else None
            origin = tuple(first.bounds[:2]) if first is not None and first.bounds else (0.0, 0.0)
        return vz.Shot(png, origin, scale)

    def pixel(self, tool: str, args: dict[str, Any]) -> dict[str, Any]:
        """Screen-wide input through the desktop-scope pixel path (Cua's
        desktop scope on macOS, the native engine's XTEST/user32 path on
        guest images)."""
        if tool not in PIXEL_TOOLS:
            raise DriverError("bad_input", f"pixel_{tool} isn't a pixel op")
        if args.get("display") not in (None, ""):
            args = {**args, "display": self._display_param(args)}
        args = {"scope": "desktop", **args} if tool not in ("get_cursor_position", "get_screen_size") else args
        reads = tool in ("get_cursor_position", "get_screen_size")

        def run(d: Decision) -> dict[str, Any]:
            if reads:
                return self._engine(d.engine).pixel(tool, args)
            with self.locks.desktop_input():
                return self._engine(d.engine).pixel(tool, args)

        out = self._routed("pixel", "desktop", run, self.capable("pixel"))
        out.pop("_images", None)
        text = out.pop("_text", "")
        if text:
            out["text"] = text
        return out

    # ---- introspection ----------------------------------------------------------------

    # ---- safety (allternit-api computer_safety) -------------------------------------

    def context(self, p: dict[str, Any]) -> dict[str, Any]:
        """Where an action lands: app, bundle id, window title, page URL, the
        element under ``point`` (screen px) and map elements by ``ids``. The
        elements' own window decides the app when ids are given."""
        from . import safety

        described: dict[str, Any] = {}
        pid: int | None = int(p["pid"]) if p.get("pid") else None
        for eid in [str(i) for i in (p.get("ids") or [])][:64]:
            key = self.maps.window_of(eid)
            cur = self.maps.window(key).current if key else None
            element = cur.elements.get(eid) if cur is not None else None
            if element is None:
                continue
            d: dict[str, Any] = {"role": element.role, "name": element.name}
            if "secure" in (element.role or "").lower():
                d["secure"] = True
            described[eid] = d
            t = self._targets.get(key) if key else None
            if t is not None and pid is None:
                pid = t.pid
        if pid is None and (p.get("app") or p.get("window_id")):
            try:
                pid = self.target(p).pid
            except Exception:
                pid = None
        try:
            return safety.context(p, pid, described)
        except safety.Unsupported as e:
            raise DriverError("unsupported", str(e)) from e

    def ocr(self, p: dict[str, Any]) -> dict[str, Any]:
        """Text lines with per-word boxes for one PNG (redaction input)."""
        from . import safety

        try:
            return safety.ocr(p)
        except safety.Unsupported as e:
            raise DriverError("unsupported", str(e)) from e

    def status(self, _p: dict[str, Any] | None = None) -> dict[str, Any]:
        return {"os": self.os, "engines": self.engines(), "live": self.live.status(), "vision": self.vision.status(),
                "control": self.control()}

    def hello(self, _p: dict[str, Any] | None = None) -> dict[str, Any]:
        """What this driver can serve — the capability report a control plane
        (allternit-api) probes before routing structured members here. Every
        claim is computed from the same ``capable`` table the router uses, so
        it is never more optimistic than a real call."""
        structured = bool(self.capable("read"))
        out = self.status()
        out["hello"] = {
            "version": 1,
            "read_ui": structured,
            "act": structured,
            "run_batch": bool(self.capable("batch")),
            "verify": bool(self.capable("verify")),
            "wait": bool(self.capable("wait")),
            "screenshot": bool(self.capable("screenshot")),
            "zoom": bool(self.capable("zoom")),
            "pixel": sorted(PIXEL_TOOLS) if self.capable("pixel") else [],
            # context: macOS (AX hit test) or a guest native engine (AT-SPI /
            # UIA). ocr stays Apple-Vision-only for now; the executor's own
            # rules cover the rest, per the computer-safety docs.
            "safety_context": self.os == "darwin" or self._native_ok(),
            "safety_ocr": self.os == "darwin",
            # Linux guests: one X display per agent (allternit-agent-display);
            # screenshot / pixel_* / read_ui take ``display``.
            "displays": self.os.startswith("linux") and self._native_ok(),
            # A Safari window per agent run, act's focus option and the Safari
            # key queue (macOS, arc engine).
            "safari_window": self._arc_ok(),
            # One app for a person (request_human). Windows: probe, bring and return only.
            "human_window": self._arc_ok() or (self._native_ok() and hasattr(self.native, "bring_forward")),
            # halt / resume / person_activity, and the driver_halted /
            # person_active refusals (Agents wall D6/D7).
            "halt": True,
            "person_watch": self.person_watch is not None,
        }
        return out

    def router_table(self, _p: dict[str, Any] | None = None) -> dict[str, Any]:
        return self.router.table()


def _quartz_window_origin(window_id: int) -> tuple[float, float] | None:
    """A macOS window's top-left in screen points (CGWindow bounds)."""
    try:
        import Quartz  # type: ignore

        info = Quartz.CGWindowListCopyWindowInfo(Quartz.kCGWindowListOptionIncludingWindow, window_id) or []
        for w in info:
            b = w.get("kCGWindowBounds")
            if b:
                return (float(b["X"]), float(b["Y"]))
    except Exception as e:
        log.debug("window origin: %s", e)
    return None


def _cua_predicate(cond: dict[str, Any]) -> dict[str, Any] | None:
    """Our check as a Cua verify_state predicate, when it can be one (Cua
    can't prove absence, and has no id or substring-of-value checks)."""
    if cond.get("gone") or cond.get("id") or "text" in cond:
        return None
    selector: dict[str, Any] = {}
    if cond.get("role"):
        role = str(cond["role"])
        selector["role"] = role if role.startswith("AX") or sys.platform != "darwin" else f"AX{role}"
    if cond.get("name"):
        selector["label_contains"] = str(cond["name"])
    if not selector:
        return None
    element: dict[str, Any] = {"selector": selector, "exists": True}
    if "value" in cond:
        element["value_equals"] = str(cond["value"])
    if "enabled" in cond:
        element["enabled"] = bool(cond["enabled"])
    return {"element": element}


def _cua_verified(r: dict[str, Any]) -> bool:
    """Cua 0.34's verify_state answers ``status: "satisfied"`` (with one status
    per predicate); other builds expose a boolean ``satisfied`` or ``ok``."""
    status = r.get("status")
    if isinstance(status, str):
        return status == "satisfied"
    satisfied = r.get("satisfied", r.get("ok"))
    return bool(satisfied) if satisfied is not None else False


def handles_cua_error(e: Exception) -> DriverError:
    if isinstance(e, DriverError):
        return e
    if isinstance(e, CuaError):
        return DriverError(e.code, str(e))
    return _coded(e)


def _coded(e: Exception) -> DriverError:
    """An arc error keeps its stable code and data (``profile_missing`` with the
    setup steps, ``keys_held``, ``key_window_busy``); anything else is ``error``."""
    if isinstance(e, DriverError):
        return e
    code = getattr(type(e), "code", None)
    if isinstance(code, str) and code and type(e).__module__.startswith("arc_cua"):
        data = getattr(e, "data", None)
        return DriverError(code, str(e)[:500], data if isinstance(data, dict) else None)
    return DriverError("error", str(e)[:500])


def _focus_arg(p: dict[str, Any]) -> bool | None:
    """``act``'s optional ``focus``: true, false, or absent (the driver decides)."""
    focus = p.get("focus")
    return None if focus is None else bool(focus)
