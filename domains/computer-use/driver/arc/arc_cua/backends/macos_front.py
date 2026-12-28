"""The person's front app: which one to give the front back to after an app was
brought to them, and giving it back (the driver's ``human_window``)."""

from __future__ import annotations

import logging
import os
from dataclasses import dataclass
from typing import Any

from . import macos_background as background
from . import macos_safari
from .macos_parking import SharedDisplay, _on_display, wait_until

logger = logging.getLogger(__name__)

DESKTOP_BUNDLE_ID = "com.allternit.desktop"  # Its helpers and the native host add a suffix.


@dataclass(frozen=True, slots=True)
class Before:
    """What the person was using when a window of ``target`` was brought to them."""

    window: int | None  # The brought window; None when the whole app was brought.
    previous: int | None  # The app in front, never Allternit. ``target`` when they were already using it.
    person: int | None  # Then: the window of ``target`` they were in.
    other: int | None  # The last app in front that isn't ``target``.
    key: int | None  # ``target``'s key window.


def before(target: int, window: int | None) -> Before:
    """Read what the person is using. With Allternit in front (they just clicked its card)
    that is the window right behind it: window order is the order windows were last used in."""
    ours = allternit_pids()
    # Their own windows: not the brought one, nor another run's Safari window.
    theirs = [(pid, w) for pid, w in _person_windows()
              if pid not in ours and w != window and not macos_safari.is_agent_window(pid, w) and _regular(pid)]
    front, key = background.front_pid(), background.key_window(target)
    other = front
    if front is None or front == target or front in ours or not _regular(front):
        other = next((pid for pid, _ in theirs if pid != target), None)
        used = (target, key) if front == target and (target, key) in theirs else next(iter(theirs), None)
        if used is not None and used[0] == target:
            return Before(window, target, used[1], other, key)
    return Before(window, other, None, other, key)


def give_back(app: Any, target: int | None, previous: int | None, was: Before | None) -> bool:
    """Undo a bring's focus, once its window went back: ``previous`` is in front again, or,
    when that is ``target`` itself, the window the person had there. ``app`` is the target's
    MacOSApp; None, like ``target``, once it quit. True when ``previous`` (or, with its
    window gone, the app used before it) is in front. A person who has moved on to
    another app keeps it."""
    now = leave(app, target, was) if app is not None and target is not None and was is not None else None
    if was is not None and previous == was.previous != was.other:
        if target is None:
            return restore_front(None, was.other)  # It quit.
        front = background.front_pid()
        if front != target and front not in allternit_pids():
            return False
        if was.window is None:
            if any(pid == target for pid, _ in _person_windows()):
                return front == target or _hand_front_to(target)
        elif front == target and now is not None:
            return True  # They are in a window of their own.
        elif (back := now or was.person) in _windows_of(target) and app is not None and app.raise_window(back):
            return True
        return restore_front(target, was.other)
    if previous == target:
        return target is not None and background.front_pid() == target  # Given back already.
    return restore_front(target, previous)


def leave(app: Any, target: int, was: Before) -> int | None:
    """Take the key focus of ``target`` off the brought window, raising nothing: out of sight
    or behind, it would still take what the person types in that app. Returns the window
    they are in instead when they had moved to another one themselves, else None."""
    if was.window is None:
        return None
    visible = _windows_of(target)
    now = background.key_window(target)
    brought = {was.window, *(sheet.window_id for sheet in app.attached_windows(was.window))}
    if now in visible and now not in brought:
        return now
    back = was.person or was.key
    if back in visible and back not in brought:
        macos_safari.make_key_window(target, back)
    return None


def restore_front(target: int | None, previous: int | None) -> bool:
    """Put ``previous`` back in front, but only from ``target`` or Allternit: a person who
    has moved on to another app keeps it. True when ``previous`` is in front."""
    if previous is None:
        return False
    front = background.front_pid()
    if front == previous:
        return True
    ours = allternit_pids()
    if previous in ours or (front != target and front not in ours):
        return False
    return _hand_front_to(previous)


def allternit_pids() -> set[int]:
    """Allternit Desktop, its native host, and this driver (Desktop's child)."""
    import AppKit  # type: ignore

    ours = {os.getpid(), os.getppid()}
    for app in AppKit.NSWorkspace.sharedWorkspace().runningApplications():
        bundle = str(app.bundleIdentifier() or "")
        if bundle == DESKTOP_BUNDLE_ID or bundle.startswith(DESKTOP_BUNDLE_ID + "."):
            ours.add(int(app.processIdentifier()))
    return ours


def _hand_front_to(pid: int) -> bool:
    import AppKit  # type: ignore

    def in_front() -> bool:
        return background.front_pid() == pid

    window = next((window for owner, window in _person_windows() if owner == pid), None)
    if window is not None and background.front_window(pid, window) and wait_until(in_front, 1):
        return True
    app = AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
    if app is None or app.isTerminated():
        return False
    app.activateWithOptions_(0)
    landed = wait_until(in_front, 1)
    logger.info("front handed back pid=%s landed=%s", pid, landed)
    return landed


def _regular(pid: int) -> bool:
    """An app with a Dock icon, not a background helper."""
    import AppKit  # type: ignore

    app = AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
    return app is not None and app.activationPolicy() == AppKit.NSApplicationActivationPolicyRegular


def _windows_of(pid: int) -> set[int]:
    return {window for owner, window in _person_windows() if owner == pid}


def _person_windows() -> list[tuple[int, int]]:
    """(pid, window id) of the normal windows on the person's displays, front to back."""
    import Quartz as Q  # type: ignore

    shared = SharedDisplay.current()
    agents = shared.bounds if shared is not None else None
    found = []
    options = Q.kCGWindowListOptionOnScreenOnly | Q.kCGWindowListExcludeDesktopElements
    for info in Q.CGWindowListCopyWindowInfo(options, Q.kCGNullWindowID) or []:
        if int(info.get(Q.kCGWindowLayer, 0) or 0) != 0 or not float(info.get(Q.kCGWindowAlpha, 1.0) or 0):
            continue
        rect = info.get(Q.kCGWindowBounds) or {}
        if agents is not None and _on_display((float(rect.get("X", 0)), float(rect.get("Y", 0)), 0, 0), agents):
            continue
        found.append((int(info.get(Q.kCGWindowOwnerPID, 0)), int(info.get(Q.kCGWindowNumber, 0))))
    return found
