"""Stop all's local leg and person input (Agents wall D6/D7): halt, resume,
person_activity through the real Driver and RPC dispatch, with a fake Cua
engine (no screen). Run: pytest domains/computer-use/driver/tests/test_halt.py"""

import json
import os
import sys
import threading
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from allternit_driver import element_map as em  # noqa: E402
from allternit_driver.core import Driver, DriverError  # noqa: E402
from allternit_driver.live.macos import AGENT, OTHER, PERSON, DoubleEscape, PointerCheck, classify_source  # noqa: E402
from allternit_driver.server import dispatch, handle_line  # noqa: E402


class FakeCua:
    """Cua is a vendor engine: this stands in for its daemon."""

    available = True
    tools = set()
    error = None

    def __init__(self):
        self.calls = []
        self.on_pixel = None

    def read(self, pid, window_id, max_elements=None):
        return [em.RawNode(key="0", role="AXWindow", bounds=(0, 0, 400, 300))], {"app": "Notes", "degraded": None}

    def windows(self, pid=None):
        return [{"pid": 7, "window_id": 9, "app_name": "Notes"}]

    def pixel(self, tool, args):
        self.calls.append((tool, args))
        if self.on_pixel:
            self.on_pixel()
        return {}

    def start(self):
        pass

    def close(self):
        pass


def make_driver():
    cua = FakeCua()
    no_arc = type("NoArc", (), {"available": False, "error": None, "hub": None, "close": lambda s: None})()
    return Driver(cua, arc=no_arc, os_name="linux"), cua


def click(x):
    return {"pixel": {"tool": "click", "args": {"x": x, "y": 10}}}


class HaltTest(unittest.TestCase):
    def test_halted_driver_refuses_ops_but_answers_control(self):
        d, cua = make_driver()
        dispatch(d, "halt", {"reason": "Stop all from Desktop"})
        with self.assertRaises(DriverError) as caught:
            dispatch(d, "read_ui", {"pid": 7})
        self.assertEqual(caught.exception.code, "driver_halted")
        # Over the wire: the error carries the code and the reason.
        reply = json.loads(handle_line(d, b'{"jsonrpc":"2.0","id":1,"method":"pixel_click","params":{"x":1,"y":1}}', None))
        self.assertEqual(reply["error"]["data"]["code"], "driver_halted")
        self.assertEqual(reply["error"]["data"]["reason"], "Stop all from Desktop")
        self.assertEqual(cua.calls, [])
        status = dispatch(d, "status", {})
        self.assertEqual(status["control"]["state"], "halted")
        self.assertTrue(dispatch(d, "hello", {})["hello"]["halt"])

    def test_halt_mid_batch_stops_before_the_next_step(self):
        d, cua = make_driver()
        cua.on_pixel = lambda: d.halt({"reason": "Stop all"})  # Arrives while step 0 runs.
        out = dispatch(d, "run_batch", {"pid": 7, "steps": [click(1), click(2), click(3)]})
        self.assertEqual([c[1]["x"] for c in cua.calls], [1])
        self.assertFalse(out["ok"])
        self.assertEqual((out["failed_at"], out["stopped"]), (1, "driver_halted"))
        self.assertEqual([s.get("code") for s in out["steps"]], [None, "driver_halted"])

    def test_halt_wakes_a_waiting_batch_step(self):
        d, cua = make_driver()
        threading.Timer(0.1, lambda: d.halt({})).start()
        began = time.monotonic()
        out = dispatch(d, "run_batch", {"pid": 7, "steps": [{"wait": 8000}, click(1)]})
        self.assertLess(time.monotonic() - began, 3.0)
        self.assertEqual((out["failed_at"], out["stopped"]), (0, "driver_halted"))
        self.assertEqual(cua.calls, [])

    def test_resume_restores(self):
        d, cua = make_driver()
        d.halt({"reason": "test"})
        state = dispatch(d, "resume", {})
        self.assertEqual(state["state"], "running")
        dispatch(d, "pixel_click", {"x": 5, "y": 5})
        self.assertEqual(len(cua.calls), 1)


class PersonInputTest(unittest.TestCase):
    def test_event_source_filter(self):
        me = os.getpid()
        self.assertEqual(classify_source(0, {me}), PERSON)  # Hardware input.
        self.assertEqual(classify_source(me, {me}), AGENT)  # Our own posted event.
        self.assertEqual(classify_source(4242, {me}), OTHER)  # Posted by other software (Cua's daemon).

    def test_person_input_pauses_only_while_an_agent_is_acting(self):
        d, cua = make_driver()
        idle = dispatch(d, "person_activity", {"source": "keyboard"})
        self.assertFalse(idle["paused"])  # A person using their own Mac with no agent acting.
        dispatch(d, "pixel_click", {"x": 1, "y": 1})  # An agent acted just now.
        acting = dispatch(d, "person_activity", {"source": "keyboard"})
        self.assertTrue(acting["paused"])
        self.assertEqual(acting["state"], "paused_for_person")
        with self.assertRaises(DriverError) as caught:
            dispatch(d, "pixel_click", {"x": 2, "y": 2})
        self.assertEqual(caught.exception.code, "person_active")
        dispatch(d, "resume", {})
        dispatch(d, "pixel_click", {"x": 3, "y": 3})
        self.assertEqual([c[1]["x"] for c in cua.calls], [1, 3])

    def test_person_input_mid_batch_stops_it(self):
        d, cua = make_driver()
        cua.on_pixel = lambda: d.person_activity({"source": "pointer"})
        out = dispatch(d, "run_batch", {"pid": 7, "steps": [click(1), click(2)]})
        self.assertEqual((out["failed_at"], out["stopped"]), (1, "person_active"))
        self.assertEqual(len(cua.calls), 1)

    def test_pointer_check_ignores_the_agents_own_moves(self):
        p = PointerCheck()
        self.assertFalse(p.sample((100.0, 100.0), 0.0))  # Baseline.
        self.assertFalse(p.sample((101.0, 100.0), 0.2))  # Jitter under the tolerance.
        p.agent_moved(0.4)  # The agent moved the pointer to (500, 300).
        self.assertFalse(p.sample((500.0, 300.0), 0.5))  # Still settling.
        self.assertFalse(p.sample((500.0, 300.0), 0.8))  # New baseline, not a person.
        self.assertTrue(p.sample((540.0, 320.0), 1.0))  # Moved with no agent input: a person.


class LiveControlTest(unittest.TestCase):
    """Allternit Live: Esc twice halts; a person's input pauses only "here" input."""

    def test_double_escape_needs_two_presses_within_a_second(self):
        esc = DoubleEscape()
        self.assertFalse(esc.press(10.0))
        self.assertFalse(esc.press(11.5))  # Too slow: starts over.
        self.assertTrue(esc.press(12.2))
        self.assertFalse(esc.press(12.4))  # A third press starts a new pair.

    def test_escape_twice_halts_with_its_source(self):
        d, _ = make_driver()
        d._escape_twice()
        control = dispatch(d, "status", {})["control"]
        self.assertEqual(control["state"], "halted")
        self.assertEqual(control["halt"]["source"], "escape")
        d._escape_twice()  # Idempotent: the first halt stays.
        self.assertEqual(dispatch(d, "status", {})["control"]["halt"]["since"], control["halt"]["since"])

    def test_person_pause_spares_own_screen_input_but_halt_does_not(self):
        d, _ = make_driver()
        d._own_pids[42] = "Notes"
        d._person = {"source": "pointer", "since": time.time()}
        with self.assertRaises(DriverError):
            with d.op("act", {"pid": 7}):  # Here: paused for the person.
                pass
        with d.op("act", {"pid": 42}):  # Own screen: keeps going.
            pass
        self.assertFalse(d._armed())  # Own-screen input never arms the person pause.
        d.halt({"reason": "Stop all"})
        with self.assertRaises(DriverError):
            with d.op("act", {"pid": 42}):
                pass

    def test_own_screen_off_a_mac_fails_closed(self):
        d, _ = make_driver()
        out = dispatch(d, "own_screen", {"mode": "own", "apps": ["Notes"]})
        self.assertEqual(out["mode"], "here")
        self.assertEqual(out["reason"], "unsupported")
        d.halt({})
        self.assertEqual(dispatch(d, "own_screen", {"mode": "here"})["mode"], "here")  # Answers while halted.


if __name__ == "__main__":
    unittest.main()
