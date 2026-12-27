"""``human_window``: one app for a person while an agent waits for them.

* ``probe``: which app and window, and what can be done with it. Moves nothing.
* ``bring``: the window comes to the person (from the agents' own screen when it
  lives there) and to the front.
* ``return``: it goes back, and what the person used before has the focus again: the
  app that was in front, or their own window of the same app.
* ``picture``: a PNG of that window only.
* ``input``: one tap, text, key or scroll from the person into that window, in
  the background. ``x``/``y`` are fractions of the picture. ``dy`` is a fraction
  of its height, positive scrolls down.

Fails closed: an answer with ``ok: false`` and a ``reason`` (``unsupported``,
``app_not_running``, ``window_gone``, ``cannot_raise``, ``driver_error``), never
an exception. Only a malformed request is refused (``bad_input``). With
``window_id`` no other window of the app moves or rises.

What a person types may be a password: ``text`` and ``key`` are never logged,
returned or stored, so failures are logged by type only.

macOS does all five. On Windows a window can come to the front and stays there;
its picture and input would include whatever covers it, so those are
``unsupported``. Linux: ``unsupported``.
"""

from __future__ import annotations

import base64
import hashlib
import logging
import math
from typing import TYPE_CHECKING, Any

from .core import DriverError

if TYPE_CHECKING:
    from .core import Driver

log = logging.getLogger("allternit_driver.human_window")

KINDS = ("tap", "type", "key", "scroll")
MAX_SCROLL = 5.0  # Picture heights in one scroll.

# What each op answers when it did nothing.
_NOTHING: dict[str, dict[str, Any]] = {
    "probe": {"can_bring": False, "was_own": False, "picture": False},
    "bring": {"was_own": False, "prev_front_pid": None},
    "return": {"app_returned": False, "front_restored": False},
    "picture": {},
    "input": {},
}


class Refused(Exception):
    def __init__(self, reason: str) -> None:
        super().__init__(reason)
        self.reason = reason


def run(driver: "Driver", p: dict[str, Any]) -> dict[str, Any]:
    op = str(p.get("op") or "")
    if op not in _NOTHING:
        raise DriverError("bad_input", f"human_window's op is one of {', '.join(_NOTHING)}")
    pid, window = _int(p, "pid"), _int(p, "window_id")
    if pid is None and not str(p.get("app") or "").strip():
        # Never the front app by default: that is the person's, or Allternit itself.
        raise DriverError("bad_input", "human_window needs app or pid")
    fields = _input(p) if op == "input" else {}
    try:
        if driver._arc_ok():
            out = _mac(driver, op, p, pid, window, fields)
        elif driver._native_ok() and hasattr(driver.native, "bring_forward"):
            out = _windows(driver.native, op, p, pid, window)
        else:
            raise Refused("unsupported")
    except Exception as e:  # Every reason is an answer.
        reason = e.reason if isinstance(e, Refused) else "driver_error"
        log.warning("human_window %s: %s (%s)", op, reason, type(e).__name__)
        out = {"ok": False, **_NOTHING[op], "reason": reason}
        if op == "probe":
            out["app"] = {"name": str(p.get("app") or pid), **({"pid": pid} if pid else {})}
        return out
    log.info("human_window %s: ok=%s", op, out["ok"])
    return out


# ---- the request -----------------------------------------------------------------


def _int(p: dict[str, Any], name: str) -> int | None:
    raw = p.get(name)
    if raw in (None, "", 0):
        return None
    try:
        return int(raw)
    except (TypeError, ValueError, OverflowError):
        raise DriverError("bad_input", f"{name} is a number") from None


def _number(p: dict[str, Any], name: str) -> float:
    raw = p.get(name)
    if isinstance(raw, bool) or not isinstance(raw, (int, float)) or not math.isfinite(raw):
        raise DriverError("bad_input", f"{name} is a number")
    return float(raw)


def _input(p: dict[str, Any]) -> dict[str, Any]:
    """The checked fields of one input. Refusals never quote what was sent."""
    kind = p.get("kind")
    if kind not in KINDS:
        raise DriverError("bad_input", f"kind is one of {', '.join(KINDS)}")
    out: dict[str, Any] = {"kind": kind}
    if kind == "tap" or (kind == "scroll" and (p.get("x") is not None or p.get("y") is not None)):
        at = (_number(p, "x"), _number(p, "y"))
        if not all(0 <= v <= 1 for v in at):
            raise DriverError("bad_input", "x and y are fractions of the picture, from 0 to 1")
        out["at"] = at
    if kind == "scroll":
        out["dy"] = max(-MAX_SCROLL, min(_number(p, "dy"), MAX_SCROLL))
    if kind in ("type", "key"):
        name = "text" if kind == "type" else "key"
        if not isinstance(p.get(name), str) or not p[name]:
            raise DriverError("bad_input", f"{kind} needs {name}")
        out[name] = p[name]
    return out


# ---- macOS -------------------------------------------------------------------------


def _mac(driver: "Driver", op: str, p: dict[str, Any], pid: int | None, wanted: int | None,
         fields: dict[str, Any]) -> dict[str, Any]:
    arc = driver.arc
    if pid is None:
        try:
            pid = driver._mac_pid(str(p["app"]).strip())
        except DriverError:
            pid = None  # Not running.
    if pid is not None and not arc.running(pid):
        pid = None
    if op == "return":
        return _mac_return(driver, pid, _int(p, "prev_front_pid"))
    if pid is None:
        raise Refused("app_not_running")
    try:
        window = arc.human_find(pid, wanted)
    except Exception as e:
        raise Refused(_why(arc, pid, e)) from None
    alone = wanted is not None
    try:
        if op == "probe":
            facts = arc.human_probe(pid, window, alone)
            out = {"ok": True, "app": {**arc.identity(pid), "window_id": window}, **facts}
            if not facts["can_bring"]:
                out["reason"] = "cannot_raise"
            return out
        if op == "bring":
            raised, was_own, previous = arc.human_bring(pid, window, alone)
            if raised and was_own:
                driver._human_here[pid] = window if alone else None
            out = {"ok": raised, "was_own": was_own, "prev_front_pid": previous}
            return out if raised else {**out, "reason": "cannot_raise"}
        if op == "picture":
            png, width, height = arc.human_picture(pid, window)
            return {"ok": True, "png_base64": base64.b64encode(png).decode(), "width": width, "height": height,
                    "hash": hashlib.sha256(png).hexdigest()}
        with driver.locks.input(f"{pid}:{window}"):
            arc.human_input(pid, window, **fields)
        return {"ok": True}
    except Exception as e:
        raise Refused(_why(arc, pid, e)) from None


def _mac_return(driver: "Driver", pid: int | None, previous: int | None) -> dict[str, Any]:
    """The driver's own record of what it brought decides what goes back, so a repeated
    or late return is harmless, whatever ``was_own`` says."""
    arc = driver.arc
    if pid is None:
        for gone in [here for here in list(driver._human_here) if not arc.running(here)]:
            driver._human_here.pop(gone, None)
            driver._own_pids.pop(gone, None)
            arc.release(gone)
        return {"ok": True, "app_returned": False, "front_restored": _front(arc, None, previous),
                "return_note": "app_quit"}
    try:
        state = arc.human_return(pid)
    except Exception as e:  # The person's front app still comes back.
        log.warning("human_window return: %s", type(e).__name__)
        state = "failed"
    driver._human_here.pop(pid, None)
    out: dict[str, Any] = {"ok": state != "failed", "app_returned": state == "back",
                           "front_restored": _front(arc, pid, previous)}
    if state == "here":
        out["return_note"] = "was_here"
    elif state != "back":
        out["reason"] = "window_gone" if state == "gone" else "driver_error"
    return out


def _front(arc: Any, pid: int | None, previous: int | None) -> bool:
    try:
        return bool(arc.human_front(pid, previous))
    except Exception as e:
        log.warning("human_window front: %s", type(e).__name__)
        return False


def _why(arc: Any, pid: int, e: Exception) -> str:
    log.info("human_window failed: %s", type(e).__name__)
    if not arc.running(pid):
        return "app_not_running"
    return "window_gone" if getattr(type(e), "code", None) == "target_unavailable" else "driver_error"


# ---- Windows ------------------------------------------------------------------------


def _windows(native: Any, op: str, p: dict[str, Any], pid: int | None, wanted: int | None) -> dict[str, Any]:
    if op in ("picture", "input"):
        raise Refused("unsupported")
    if op == "return":  # The app stays in front on Windows.
        return {"ok": True, "app_returned": False, "front_restored": False, "return_note": "was_here"}
    windows = [w for w in native.windows(pid) if w["title"]]
    if pid is None:
        name = str(p["app"]).strip().lower().removesuffix(".exe")
        windows = [w for w in windows if w["app_name"].lower().removesuffix(".exe") == name]
    if not windows:
        raise Refused("app_not_running")
    if wanted is not None:
        windows = [w for w in windows if w["window_id"] == wanted]
        if not windows:
            raise Refused("window_gone")
    w = windows[0]
    if op == "probe":
        return {"ok": True, "app": {"name": w["app_name"], "pid": w["pid"], "window_id": w["window_id"]},
                "can_bring": True, "was_own": False, "picture": False}
    if not native.bring_forward(w["pid"], w["window_id"]):
        raise Refused("cannot_raise")
    return {"ok": True, "was_own": False, "prev_front_pid": None}
