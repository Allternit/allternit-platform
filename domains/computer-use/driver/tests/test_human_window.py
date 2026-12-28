"""human_window: one window comes to a person and goes back, through the real
Driver, arc engine and window parking. Only macOS itself is faked (``Mac``:
AppKit, accessibility, the window list and posted events), so nothing here
touches the screen. Run: pytest domains/computer-use/driver/tests/test_human_window.py"""

import json
import logging
import os
import sys
import time
import unittest
from types import SimpleNamespace as NS
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "arc"))

import arc_cua  # noqa: E402
from allternit_driver import live as lv  # noqa: E402
from allternit_driver.core import Driver, DriverError  # noqa: E402
from allternit_driver.engines.arc import ArcEngine  # noqa: E402
from allternit_driver.server import dispatch, handle_line  # noqa: E402
from arc_cua.backends import macos_app, macos_background, macos_parking, macos_safari  # noqa: E402

BROWSER, MAIL, NOTES, ALLTERNIT = 9_000_101, 9_000_202, 9_000_303, 9_000_404  # No real pid is this high.
AGENT_WIN, PERSON_WIN, MAIL_WIN, NOTES_WIN, DESKTOP_WIN = 11, 12, 21, 31, 41
SCREEN = (0.0, 0.0, 1512.0, 982.0)
AGENTS = (1512.0, 982.0, 1920.0, 1080.0)


class Window:
    def __init__(self, mac, wid, pid, pos):
        self.mac, self.id, self.pid, self.pos = mac, wid, pid, pos
        self.size, self.minimized, self.closed = (800.0, 600.0), False, False

    def get(self, name):
        if self.closed:
            return None
        return {"AXPosition": self.pos, "AXSize": self.size, "AXMinimized": self.minimized, "AXTitle": "",
                "AXChildren": ()}.get(name)

    def set(self, name, value):
        if self.closed:
            return -25202
        if name == "AXPosition":
            self.pos = tuple(value)
        elif name == "AXMinimized":
            self.minimized = value
        elif name == "AXMain":
            self.mac.apps[self.pid].key = self.id
        return 0


class App:
    """A running app: its NSRunningApplication and its accessibility element."""

    def __init__(self, mac, pid, name, bundle):
        self.mac, self.pid, self.name, self.bundle = mac, pid, name, bundle
        self.key, self.hidden, self.quit = None, False, False

    localizedName = lambda self: self.name  # noqa: E731
    bundleIdentifier = lambda self: self.bundle  # noqa: E731
    bundleURL = lambda self: None  # noqa: E731
    processIdentifier = lambda self: self.pid  # noqa: E731
    isTerminated = lambda self: self.quit  # noqa: E731
    isHidden = lambda self: self.hidden  # noqa: E731
    activationPolicy = lambda self: 0  # noqa: E731

    def unhide(self):
        self.hidden = False

    def activateWithOptions_(self, options):
        self.mac.front = self.pid

    def get(self, name):
        windows = [w for w in self.mac.windows.values() if w.pid == self.pid and not w.closed]
        return {"AXWindows": windows, "AXHidden": self.hidden,
                "AXFocusedWindow": self.mac.windows.get(self.key)}.get(name)


class Display:
    """The agents' display (CGVirtualDisplay)."""

    id, bounds = 9, AGENTS

    def __init__(self, name=""):
        pass

    supported = staticmethod(lambda: True)

    def close(self):
        pass


class Mac:
    """What macOS knows: apps, windows front to back, the front app, and events posted."""

    def __init__(self):
        self.apps, self.windows, self.order = {}, {}, []
        self.front, self.clicks, self.typed, self.scrolled, self.fronted = None, [], [], [], []

    def app(self, pid, name, bundle, *windows):
        self.apps[pid] = App(self, pid, name, bundle)
        for wid, pos in windows:
            self.open(pid, wid, pos)

    def open(self, pid, wid, pos):
        self.windows[wid] = Window(self, wid, pid, pos)
        self.order.append(wid)
        self.apps[pid].key = self.apps[pid].key or wid

    def quit(self, pid):
        self.apps.pop(pid).quit = True
        for w in self.windows.values():
            w.closed = w.closed or w.pid == pid

    def info(self, options=None, _relative=None):
        shown = [self.windows[wid] for wid in self.order]
        return [{"num": w.id, "pid": w.pid, "layer": 0, "alpha": 1.0, "name": "",
                 "bounds": {"X": w.pos[0], "Y": w.pos[1], "Width": w.size[0], "Height": w.size[1]}}
                for w in shown if not w.closed
                and (options == "all" or not (w.minimized or self.apps[w.pid].hidden))]

    def front_window(self, pid, wid):
        """The window server's one-window activation."""
        self.front = pid
        self.fronted.append(wid)
        self.order.remove(wid)
        self.order.insert(0, wid)
        return True

    def modules(self):
        def rect(r):
            return NS(origin=NS(x=r[0], y=r[1]), size=NS(width=r[2], height=r[3]))

        running = NS(runningApplicationWithProcessIdentifier_=self.apps.get)
        workspace = NS(runningApplications=lambda: list(self.apps.values()),
                       frontmostApplication=lambda: self.apps.get(self.front))
        return {
            "AppKit": NS(NSRunningApplication=running, NSWorkspace=NS(sharedWorkspace=lambda: workspace),
                         NSApplicationActivationPolicyRegular=0),
            "ApplicationServices": NS(
                AXUIElementCreateApplication=self.apps.get,
                AXUIElementCopyAttributeValue=lambda el, name, _: (
                    (0, el.get(name)) if el is not None and el.get(name) is not None else (-25212, None)),
                AXUIElementSetAttributeValue=lambda el, name, value: el.set(name, value),
                AXUIElementPerformAction=lambda el, action: 0,
                AXUIElementCopyElementAtPosition=lambda *_: (-25212, None),  # No scroll bars.
                AXValueCreate=lambda kind, value: value,
                AXValueGetValue=lambda value, kind, _: (True, NS(x=value[0], y=value[1])),
                kAXValueCGPointType=1, kAXValueCGSizeType=2),
            "Quartz": NS(
                CGWindowListCopyWindowInfo=self.info,
                CGWindowListCreateDescriptionFromArray=lambda ids: [i for i in self.info("all") if i["num"] in ids],
                CGGetActiveDisplayList=lambda *_: (0, [1, Display.id], 2),
                CGDisplayBounds=lambda display: rect(AGENTS if display == Display.id else SCREEN),
                CGPreflightScreenCaptureAccess=lambda: True,
                kCGWindowListOptionOnScreenOnly=0, kCGWindowListExcludeDesktopElements=0,
                kCGWindowListOptionAll="all", kCGNullWindowID=0, kCGWindowNumber="num", kCGWindowOwnerPID="pid",
                kCGWindowLayer="layer", kCGWindowAlpha="alpha", kCGWindowBounds="bounds", kCGWindowName="name",
                kCGWindowIsOnscreen="on"),
            "Vision": NS(), "objc": NS(),
            "CoreFoundation": NS(CFRunLoopRunInMode=lambda *_: time.sleep(0.005), kCFRunLoopDefaultMode=0),
        }


class ArcApp:
    """arc's per-app session without its accessibility observers."""

    def __init__(self, pid):
        self.app = macos_app.MacOSApp(pid)

    def resolve_window(self):
        return self.app.require_window().window_id

    def settle_probe(self, wait=True):
        return None

    def close(self):
        self.app.close()


class Hub(lv.Observer):
    def epoch(self, pid):
        return None


class HumanWindowTest(unittest.TestCase):
    def setUp(self):
        self.mac = mac = Mac()
        mac.app(BROWSER, "Browser", "com.example.browser", (AGENT_WIN, (100.0, 80.0)), (PERSON_WIN, (300.0, 200.0)))
        mac.app(MAIL, "Mail", "com.apple.mail", (MAIL_WIN, (50.0, 50.0)))
        mac.app(NOTES, "Notes", "com.apple.Notes", (NOTES_WIN, (60.0, 60.0)))
        mac.app(ALLTERNIT, "Allternit", "com.allternit.desktop", (DESKTOP_WIN, (0.0, 30.0)))
        mac.order = [DESKTOP_WIN, MAIL_WIN, NOTES_WIN, AGENT_WIN, PERSON_WIN]
        mac.front = MAIL
        macos_safari._safari_pids.clear()

        def click(pid, wid, point, **_):
            mac.clicks.append((wid, point))

        def type_text(pid, wid, text, **_):
            mac.typed.append((wid, text))

        def scroll(pid, wid, point, *, dx, dy):
            mac.scrolled.append((wid, point, dx, dy))

        for patch in (
            mock.patch.dict(sys.modules, mac.modules()),
            mock.patch.object(macos_app, "_alive", lambda pid: pid in mac.apps),
            mock.patch.multiple(macos_parking, VirtualDisplay=Display),
            # The pointer guard and corner placement move real displays and the real pointer.
            mock.patch.object(macos_parking.SharedDisplay, "settle", classmethod(lambda cls: None)),
            mock.patch.multiple(
                macos_background, ensure_available=lambda: None, unavailable_reason=lambda: None,
                window_id=lambda el: getattr(el, "id", None), front_pid=lambda: mac.front,
                key_window=lambda pid: mac.apps[pid].key, can_front_window=lambda: True,
                front_window=mac.front_window, click=click, type_text=type_text, scroll=scroll),
        ):
            patch.start()
            self.addCleanup(patch.stop)

        arc = ArcEngine(hub=Hub())
        arc._driver = arc_cua.Driver(app_factory=ArcApp)
        cua = NS(available=False, tools=set(), error=None, start=lambda: None, close=lambda: None)
        self.driver = Driver(cua, arc=arc, os_name="darwin")
        self.addCleanup(self.stop)

    def stop(self):
        self.driver._own_pids.clear()  # Ends the follow thread.
        if self.driver._own_follow is not None:
            self.driver._own_follow.join(2)
        self.driver.close()
        shared = macos_parking.SharedDisplay
        shared._display, shared._users = None, 0

    def call(self, op, **params):
        return dispatch(self.driver, "human_window", {"op": op, **params})

    def own_screen(self):
        out = dispatch(self.driver, "own_screen", {"mode": "own", "pids": [BROWSER]})
        self.assertEqual(out["mode"], "own")

    def on_agents_screen(self, wid):
        x, y = self.mac.windows[wid].pos
        return x >= AGENTS[0] and y >= AGENTS[1]

    # ---- one window here and back ----

    def test_only_the_named_window_comes_and_goes_back(self):
        self.own_screen()
        probe = self.call("probe", pid=BROWSER, window_id=AGENT_WIN)
        self.assertEqual(probe, {
            "ok": True, "can_bring": True, "was_own": True, "picture": True,
            "app": {"name": "Browser", "bundle_id": "com.example.browser", "pid": BROWSER, "window_id": AGENT_WIN}})
        self.assertTrue(self.on_agents_screen(AGENT_WIN))  # The probe moved nothing.

        out = self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.assertEqual(out, {"ok": True, "was_own": True, "prev_front_pid": MAIL})
        self.assertEqual(self.mac.windows[AGENT_WIN].pos, (100.0, 80.0))
        self.assertTrue(self.on_agents_screen(PERSON_WIN))
        self.assertEqual((self.mac.front, self.mac.fronted), (BROWSER, [AGENT_WIN]))

        out = self.call("return", pid=BROWSER, was_own=True, prev_front_pid=MAIL)
        self.assertEqual(out, {"ok": True, "app_returned": True, "front_restored": True})
        self.assertTrue(self.on_agents_screen(AGENT_WIN))
        self.assertEqual(self.mac.front, MAIL)

    def test_follow_leaves_the_window_and_its_popups_until_it_goes_back(self):
        self.own_screen()
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.mac.open(BROWSER, 13, (400.0, 300.0))  # A sign-in window the page opened.
        self.driver.arc.own_screen_follow(BROWSER)
        self.assertFalse(self.on_agents_screen(AGENT_WIN))
        self.assertFalse(self.on_agents_screen(13))
        self.call("return", pid=BROWSER, was_own=True)
        self.driver.arc.own_screen_follow(BROWSER)
        self.assertTrue(self.on_agents_screen(13))

    def test_idle_eviction_keeps_the_app_on_the_agents_screen(self):
        # The live map forgets a window after 5 idle minutes; a person can take longer.
        self.own_screen()
        t = self.driver.target({"pid": BROWSER, "window_id": AGENT_WIN})
        self.driver._live_forget(t.key)
        self.assertTrue(self.on_agents_screen(AGENT_WIN))

    def test_the_agents_window_does_not_keep_the_persons_typing_after_it_goes_back(self):
        self.own_screen()
        self.mac.windows[PERSON_WIN].pos = (300.0, 200.0)  # They took it back to their screen.
        self.mac.apps[BROWSER].key = PERSON_WIN
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.assertEqual(self.mac.apps[BROWSER].key, AGENT_WIN)
        self.call("return", pid=BROWSER, was_own=True, prev_front_pid=MAIL)
        self.assertEqual(self.mac.apps[BROWSER].key, PERSON_WIN)

    def test_a_window_that_cannot_be_raised_goes_back(self):
        self.own_screen()
        with mock.patch.object(macos_background, "front_window", lambda pid, wid: False):
            out = self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.assertEqual((out["ok"], out["reason"]), (False, "cannot_raise"))
        self.assertTrue(self.on_agents_screen(AGENT_WIN))
        self.assertEqual(self.mac.front, MAIL)

    def test_a_hidden_app_is_not_unhidden_when_that_shows_other_windows(self):
        self.mac.apps[BROWSER].hidden = True
        self.assertFalse(self.call("probe", pid=BROWSER, window_id=AGENT_WIN)["can_bring"])
        self.assertEqual(self.call("bring", pid=BROWSER, window_id=AGENT_WIN)["reason"], "cannot_raise")
        self.assertTrue(self.mac.apps[BROWSER].hidden)

    # ---- the person's front app ----

    def test_previous_app_is_never_allternit_and_unknown_is_null(self):
        self.mac.front = ALLTERNIT
        out = self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.assertEqual(out["prev_front_pid"], MAIL)  # The next app behind.
        self.call("return", pid=BROWSER, prev_front_pid=MAIL)
        self.mac.quit(MAIL)
        self.mac.quit(NOTES)
        self.mac.windows[PERSON_WIN].minimized = True
        self.mac.front = ALLTERNIT
        self.assertIsNone(self.call("bring", pid=BROWSER, window_id=AGENT_WIN)["prev_front_pid"])

    def person_in_the_same_app(self, front=BROWSER):
        """The person works in their own browser window; the agent's is behind it."""
        if 14 not in self.mac.windows:
            self.mac.open(BROWSER, 14, (500.0, 300.0))  # Another window of theirs.
        self.mac.order = [DESKTOP_WIN, PERSON_WIN, MAIL_WIN, 14, AGENT_WIN, NOTES_WIN]
        self.mac.apps[BROWSER].key, self.mac.front, self.mac.fronted[:] = PERSON_WIN, front, []

    def test_focus_goes_back_to_the_persons_own_window_of_the_same_app(self):
        for front in (BROWSER, ALLTERNIT):  # Allternit: they pressed its card.
            with self.subTest(front=front):
                self.person_in_the_same_app(front)
                out = self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
                self.assertEqual(out, {"ok": True, "was_own": False, "prev_front_pid": BROWSER})
                self.mac.front = front
                back = {"ok": True, "app_returned": False, "front_restored": True, "return_note": "was_here"}
                for _ in range(2):  # Repeating it changes nothing.
                    self.assertEqual(self.call("return", pid=BROWSER, prev_front_pid=BROWSER), back)
                    self.assertEqual((self.mac.front, self.mac.apps[BROWSER].key), (BROWSER, PERSON_WIN))
                    self.assertEqual(self.mac.fronted, [AGENT_WIN, PERSON_WIN])  # Their other window never rose.

    def test_a_closed_window_falls_back_to_the_app_used_before(self):
        self.person_in_the_same_app()
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.mac.windows[PERSON_WIN].closed = True
        self.assertTrue(self.call("return", pid=BROWSER, prev_front_pid=BROWSER)["front_restored"])
        self.assertEqual(self.mac.front, MAIL)

    def test_the_same_app_does_not_take_the_focus_from_where_the_person_went(self):
        self.person_in_the_same_app()
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.mac.front = NOTES
        self.assertFalse(self.call("return", pid=BROWSER, prev_front_pid=BROWSER)["front_restored"])
        self.assertEqual(self.mac.front, NOTES)
        self.assertEqual(self.mac.apps[BROWSER].key, PERSON_WIN)  # Not the agent's when they come back.

        self.person_in_the_same_app()
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.mac.apps[BROWSER].key = 14  # They clicked their other window.
        self.call("return", pid=BROWSER, prev_front_pid=BROWSER)
        self.assertEqual((self.mac.front, self.mac.apps[BROWSER].key), (BROWSER, 14))
        self.assertEqual(self.mac.fronted, [AGENT_WIN])

    def test_a_whole_app_already_in_front_stays_there(self):
        self.person_in_the_same_app()
        self.assertEqual(self.call("bring", pid=BROWSER)["prev_front_pid"], BROWSER)
        out = self.call("return", pid=BROWSER, prev_front_pid=BROWSER)
        self.assertEqual((out["front_restored"], out["return_note"]), (True, "was_here"))
        self.assertEqual((self.mac.front, self.mac.apps[BROWSER].key), (BROWSER, PERSON_WIN))

    def test_return_leaves_an_app_the_person_moved_on_to(self):
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.mac.front = NOTES
        out = self.call("return", pid=BROWSER, was_own=False, prev_front_pid=MAIL)
        self.assertEqual(out, {"ok": True, "app_returned": False, "front_restored": False, "return_note": "was_here"})
        self.assertEqual(self.mac.front, NOTES)

    def test_app_that_quit_while_here(self):
        self.own_screen()
        self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
        self.mac.quit(BROWSER)
        self.mac.front = ALLTERNIT  # Done was pressed on the card.
        out = self.call("return", pid=BROWSER, was_own=True, prev_front_pid=MAIL)
        self.assertEqual(out, {"ok": True, "app_returned": False, "front_restored": True, "return_note": "app_quit"})
        self.assertEqual(self.call("probe", pid=BROWSER)["reason"], "app_not_running")

    # ---- input ----

    def test_fractions_map_to_points_inside_the_window(self):
        for at, point in (((0.5, 0.25), (500.0, 230.0)), ((0, 0), (100.0, 80.0)), ((1, 1), (899.0, 679.0))):
            self.assertEqual(self.call("input", pid=BROWSER, window_id=AGENT_WIN, kind="tap", x=at[0], y=at[1]),
                             {"ok": True})
            self.assertEqual(self.mac.clicks.pop(), (AGENT_WIN, point))
        for x in (-0.01, 1.01, float("nan"), None, "0.5"):
            with self.assertRaises(DriverError) as caught:
                self.call("input", pid=BROWSER, window_id=AGENT_WIN, kind="tap", x=x, y=0.5)
            self.assertEqual(caught.exception.code, "bad_input")
        self.assertEqual(self.mac.clicks, [])

    def test_scroll_is_a_fraction_of_the_window_height(self):
        # 600 points tall. The driver's own scroll is positive upwards.
        for dy, points in ((0.5, -300), (-0.25, 150), (99, -3000)):
            self.assertTrue(self.call("input", pid=BROWSER, window_id=AGENT_WIN, kind="scroll", dy=dy)["ok"])
            self.assertEqual(self.mac.scrolled.pop(), (AGENT_WIN, (500.0, 380.0), 0, points))

    def test_input_keeps_a_brought_app_in_front_and_any_other_behind(self):
        def click(pid, wid, point, **_):
            self.mac.front = pid  # Some controls activate their app.

        with mock.patch.object(macos_background, "click", click):
            self.call("input", pid=BROWSER, window_id=AGENT_WIN, kind="tap", x=0.5, y=0.5)
            self.assertEqual(self.mac.front, MAIL)
            self.call("bring", pid=BROWSER, window_id=AGENT_WIN)
            self.call("input", pid=BROWSER, window_id=AGENT_WIN, kind="tap", x=0.5, y=0.5)
            self.assertEqual(self.mac.front, BROWSER)

    def test_typed_text_is_never_logged_or_returned(self):
        secret = "hunter2-834201"

        def refuse(pid, wid, text, **_):
            raise RuntimeError(f"could not type {text}")

        def send():
            line = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "human_window", "params": {
                "op": "input", "pid": BROWSER, "window_id": AGENT_WIN, "kind": "type", "text": secret}})
            return handle_line(self.driver, line.encode(), None).decode()

        with self.assertLogs(level=logging.DEBUG) as logs:
            sent = send()
            with mock.patch.object(macos_background, "type_text", refuse):
                failed = send()
        self.assertEqual(self.mac.typed, [(AGENT_WIN, secret)])
        self.assertEqual(json.loads(sent)["result"], {"ok": True})
        self.assertEqual(json.loads(failed)["result"], {"ok": False, "reason": "driver_error"})
        self.assertNotIn(secret, sent + failed + "\n".join(logs.output))


if __name__ == "__main__":
    unittest.main()
