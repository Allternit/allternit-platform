"""Give background control a window when the target app has none on screen.

A minimized window, or the windows of a hidden app, are moved onto an invisible
display where the app treats them as visible: they render, expose their
accessibility tree and take input, while the user never sees them. ``restore``
puts everything back as it was. Windows move only while out of sight (minimized
or hidden), so the user never sees them travel.

Allternit Live "own screen" (``WindowParking.own_screen``): with two or more
agents, each app's open windows move onto one shared invisible display
(``SharedDisplay``, named ``OWN_SCREEN_NAME`` so Desktop can find and preview
it), where background input (``macos_background``) still reaches them.
``restore`` ("Bring it here") moves them back. While a run is there,
``WindowParking.follow`` moves windows the app opens later onto it too. The
display touches the person's arrangement at one corner only, and a pointer
guard warps the pointer back if it still wanders onto it. Every private API is checked
first; when one is missing this raises ``TargetUnavailable`` and nothing moves
(fail closed: the run stays on the person's screen).

"Bring it here" for one window (``own_here`` / ``own_back``, the driver's
``human_window``): the app stays on the agents' screen and only that window comes
to the person, until they are done with it.
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, replace
from typing import Any

from ..errors import TargetUnavailable

logger = logging.getLogger(__name__)

#: The shared own-screen display's name. Desktop finds the display by it (screen label)
#: to show "Their screen, live" and to keep agent cursor windows off it.
OWN_SCREEN_NAME = "Allternit Agents"

_CLASSES = ("CGVirtualDisplayDescriptor", "CGVirtualDisplay", "CGVirtualDisplaySettings", "CGVirtualDisplayMode")


class VirtualDisplay:
    """An invisible display, the mechanism behind Screen Sharing's headless sessions.

    Private API, resolved at runtime. The display disappears when ``close()`` is
    called or this object is released.
    """

    def __init__(self, name: str = "arc-cua", width: int = 1920, height: int = 1080) -> None:
        import AppKit  # type: ignore
        import objc  # type: ignore

        descriptor_class, display_class, settings_class, mode_class = (objc.lookUpClass(name) for name in _CLASSES)
        descriptor = descriptor_class.alloc().init()
        descriptor.setValue_forKey_(name, "name")
        descriptor.setValue_forKey_(width, "maxPixelsWide")
        descriptor.setValue_forKey_(height, "maxPixelsHigh")
        descriptor.setValue_forKey_(AppKit.NSValue.valueWithSize_((width * 0.26, height * 0.26)), "sizeInMillimeters")
        descriptor.setValue_forKey_(0x7448, "productID")
        descriptor.setValue_forKey_(0x7448, "vendorID")
        descriptor.setValue_forKey_(1, "serialNum")
        try:
            import libdispatch  # type: ignore

            descriptor.setValue_forKey_(libdispatch.dispatch_get_main_queue(), "queue")
        except ImportError:
            pass
        display = display_class.alloc().initWithDescriptor_(descriptor)
        mode = mode_class.alloc().initWithWidth_height_refreshRate_(width, height, 60.0)
        if display is None or mode is None:
            raise RuntimeError("Could not create a virtual display")
        settings = settings_class.alloc().init()
        settings.setValue_forKey_(0, "hiDPI")
        settings.setValue_forKey_([mode], "modes")
        if not display.applySettings_(settings) or not display.displayID():
            raise RuntimeError("Could not configure a virtual display")
        self._display: Any = display
        self.id = int(display.displayID())

    @staticmethod
    def supported() -> bool:
        try:
            import objc  # type: ignore

            return all(objc.lookUpClass(name) for name in _CLASSES)
        except Exception:
            return False

    @property
    def bounds(self) -> tuple[float, float, float, float]:
        import Quartz  # type: ignore

        rect = Quartz.CGDisplayBounds(self.id)
        return (rect.origin.x, rect.origin.y, rect.size.width, rect.size.height)

    def close(self) -> None:
        self._display = None


Rect = tuple[float, float, float, float]  # x, y, width, height (global points)
#: How often the pointer guard checks that the person's pointer is not on the agents' screen.
POINTER_GUARD_S = 0.1


def _overlaps(a: Rect, b: Rect) -> bool:
    return a[0] < b[0] + b[2] and b[0] < a[0] + a[2] and a[1] < b[1] + b[3] and b[1] < a[1] + a[3]


def corner_origin(person: list[Rect], size: tuple[float, float]) -> tuple[float, float] | None:
    """Where the agents' display goes so it touches the person's displays at one
    corner only: off a display's bottom-right corner, the one farthest out, with no
    other display on that spot or sharing an edge with it. None when no corner is free."""
    width, height = size
    for x, y, w, h in sorted(person, key=lambda r: (r[0] + r[2]) + (r[1] + r[3]), reverse=True):
        spot = (x + w, y + h, width, height)
        # Grown by one point: a display that only shares an edge would let the pointer through.
        grown = (spot[0] - 1, spot[1] - 1, width + 1, height + 1)
        if not any(_overlaps(grown, other) for other in person if other != (x, y, w, h)):
            return spot[0], spot[1]
    return None


def nearest_point(point: tuple[float, float], person: list[Rect]) -> tuple[float, float] | None:
    """The closest point on the person's displays (inside by one point), for the pointer guard."""
    best: tuple[float, tuple[float, float]] | None = None
    for x, y, w, h in person:
        px = min(max(point[0], x), x + w - 1)
        py = min(max(point[1], y), y + h - 1)
        d = (px - point[0]) ** 2 + (py - point[1]) ** 2
        if best is None or d < best[0]:
            best = (d, (px, py))
    return best[1] if best else None


def _person_rects(own_id: int) -> list[Rect]:
    import Quartz  # type: ignore

    err, ids, count = Quartz.CGGetActiveDisplayList(16, None, None)
    if err:
        return []
    rects = []
    for display in list(ids)[:count]:
        if int(display) == own_id:
            continue
        r = Quartz.CGDisplayBounds(display)
        rects.append((float(r.origin.x), float(r.origin.y), float(r.size.width), float(r.size.height)))
    return rects


def _place_at_corner(display: VirtualDisplay) -> bool:
    """Move the agents' display so it meets the person's arrangement at one corner.
    False (display left where macOS put it) when any call fails: the pointer guard still runs."""
    try:
        import Quartz  # type: ignore

        _, _, width, height = display.bounds
        origin = corner_origin(_person_rects(display.id), (width, height))
        if origin is None:
            return False
        err, config = Quartz.CGBeginDisplayConfiguration(None)
        if err or config is None:
            return False
        Quartz.CGConfigureDisplayOrigin(config, display.id, int(origin[0]), int(origin[1]))
        if Quartz.CGCompleteDisplayConfiguration(config, Quartz.kCGConfigureForSession):
            return False
        return wait_until(lambda: display.bounds[:2] == origin, 1)
    except Exception as e:
        logger.info("own screen: corner placement unavailable: %s", e)
        return False


class PointerGuard:
    """Warps the person's pointer back onto their own displays when it lands on the
    agents' screen. Agents there use background input, so they never need the pointer."""

    def __init__(self, display: VirtualDisplay) -> None:
        self._display = display
        self._stop = threading.Event()
        threading.Thread(target=self._run, name="own-screen-pointer-guard", daemon=True).start()

    def close(self) -> None:
        self._stop.set()

    def _run(self) -> None:
        try:
            import Quartz  # type: ignore
        except Exception:
            return
        while not self._stop.wait(POINTER_GUARD_S):
            try:
                bounds = self._display.bounds
                loc = Quartz.CGEventGetLocation(Quartz.CGEventCreate(None))
                point = (float(loc.x), float(loc.y))
                if not _on_display((point[0], point[1], 0, 0), bounds):
                    continue
                target = nearest_point(point, _person_rects(self._display.id))
                if target is not None:
                    Quartz.CGWarpMouseCursorPosition(Quartz.CGPointMake(*target))
                    Quartz.CGAssociateMouseAndMouseCursorPosition(True)
            except Exception as e:  # A failed check never stops the run; try again next tick.
                logger.debug("own screen pointer guard: %s", e)


class SharedDisplay:
    """The one own-screen display every app in a Live run shares, counted by user.

    It is created by the first app moved onto it and released when the last one
    comes back, so the person never has more than one extra (invisible) display.
    """

    _lock = threading.Lock()
    _display: VirtualDisplay | None = None
    _guard: PointerGuard | None = None
    _users = 0
    _slots = 0

    @classmethod
    def acquire(cls) -> tuple[VirtualDisplay, int]:
        """The display and this user's slot (windows cascade by slot). Raises RuntimeError."""
        with cls._lock:
            if cls._display is None:
                cls._display = VirtualDisplay(OWN_SCREEN_NAME)
                cls._slots = 0
            cls._users += 1
            slot = cls._slots
            cls._slots += 1
            return cls._display, slot

    @classmethod
    def release(cls) -> None:
        with cls._lock:
            cls._users = max(0, cls._users - 1)
            if cls._users == 0 and cls._display is not None:
                if cls._guard is not None:
                    cls._guard.close()
                    cls._guard = None
                cls._display.close()
                cls._display = None

    @classmethod
    def settle(cls) -> None:
        """Once the display is up: corner placement, then the pointer guard (once per display)."""
        with cls._lock:
            display = cls._display
            if display is None or cls._guard is not None:
                return
            placed = _place_at_corner(display)
            cls._guard = PointerGuard(display)
        logger.info("own screen: display=%s corner=%s", display.id, placed)

    @classmethod
    def current(cls) -> VirtualDisplay | None:
        return cls._display


@dataclass(frozen=True, slots=True)
class _Parked:
    window: Any
    id: int
    position: tuple[float, float]
    parked_at: tuple[float, float]


def wait_until(condition: Callable[[], bool], timeout: float) -> bool:
    """Poll while running the main run loop, which delivers display and window updates to this process."""
    from CoreFoundation import CFRunLoopRunInMode, kCFRunLoopDefaultMode  # type: ignore

    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if condition():
            return True
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, False)
    return condition()


class WindowParking:
    """Moves a hidden app's windows, or one minimized window, onto a virtual display and back."""

    def __init__(
        self,
        pid: int,
        app_name: str,
        *,
        frame: Callable[[int], tuple[float, float, float, float] | None],
    ) -> None:
        import ApplicationServices as AS  # type: ignore

        self.pid = pid
        self.app_name = app_name
        self._frame = frame
        self._app = AS.AXUIElementCreateApplication(pid)
        self._display: VirtualDisplay | None = None
        self._parked: list[_Parked] = []
        self._unminimized: Any = None
        self._unhid = False
        self._own = False
        self._here: set[int] = set()  # Own screen: windows a person has here for now.

    @property
    def active(self) -> bool:
        return bool(self._parked)

    @property
    def own(self) -> bool:
        """True while this app's windows are on the shared own-screen display."""
        return self._own

    @property
    def unminimized(self) -> Any:
        """The minimized window brought back for background control, if any."""
        return self._unminimized

    @property
    def app_hidden(self) -> bool:
        """True when the person hid the app, also while a parking has it unhidden."""
        return self._unhid or self.hidden()

    def on_own(self, wanted: int | None = None) -> bool:
        """Whether window ``wanted`` (None: the app) belongs on the agents' screen. True
        too while a person has it here (``own_here``)."""
        return self._own and any(wanted is None or entry.id == wanted for entry in self._parked)

    def needed(self) -> bool:
        """True when the app is hidden, or none of its windows is on screen but one is minimized."""
        if self.hidden():
            return True
        return any(_bool(window, "AXMinimized") for window in self.windows())

    def windows(self) -> list[Any]:
        return list(_attr(self._app, "AXWindows") or [])

    def hidden(self) -> bool:
        return _bool(self._app, "AXHidden")

    def park(self, wanted: int | None = None) -> None:
        """Park the windows background control will use; ``wanted`` is the window id to
        bring when it is minimized. Raises TargetUnavailable when that is not possible."""
        from .macos_background import window_id

        windows = self.windows()
        hidden = self.hidden()
        # A hidden app shows all its open windows when unhidden, so all of them move;
        # otherwise one minimized window is brought back: the wanted one, else the first.
        open_windows = [window for window in windows if not _bool(window, "AXMinimized")] if hidden else []
        minimized_windows = [w for w in windows if _bool(w, "AXMinimized")]
        if wanted is not None:
            minimized_windows.sort(key=lambda w: window_id(w) != wanted)
        minimized = None if open_windows else next(iter(minimized_windows), None)
        moving = open_windows or ([minimized] if minimized is not None else [])
        if not moving:
            raise TargetUnavailable(
                f"{self.app_name} has no window arc-cua can reach. Its windows may be closed or on another desktop."
            )
        if not VirtualDisplay.supported():
            raise TargetUnavailable(
                f"{self.app_name}'s window is minimized or hidden, and this Mac can't create a display to use it "
                "in the background."
            )
        display = VirtualDisplay()
        self._display = display
        if not wait_until(lambda: display.bounds[2] > 0, 3):
            self._release_display()
            raise TargetUnavailable("The background display didn't become ready.")
        x, y, _, _ = display.bounds
        for index, window in enumerate(moving):
            position = _position(window)
            identifier = window_id(window)
            if identifier is None or position is None:
                continue
            target = (x + 40 + index * 30, y + 40 + index * 30)
            _move(window, target)
            self._parked.append(_Parked(window, identifier, position, target))
        if not self._parked:
            self._release_display()
            raise TargetUnavailable(f"{self.app_name}'s window couldn't be moved for background control.")
        if hidden:
            _running_app(self.pid).unhide()
            self._unhid = True
        if minimized is not None:
            _set(minimized, "AXMinimized", False)
            self._unminimized = minimized
        # Unhiding can place windows back near the main screen; move them again until all are out of sight.
        landed = self._land(self._parked, display.bounds)
        logger.info("parked windows=%d hidden=%s landed=%s", len(self._parked), hidden, landed)
        if not landed:
            self.restore()
            raise TargetUnavailable(f"{self.app_name}'s window didn't open for background control.")

    def own_screen(self) -> int:
        """Move the app's open windows onto the shared own-screen display (Allternit Live,
        2+ agents) and return that display's id. Background input keeps working there;
        the person's screen is left alone. Raises TargetUnavailable, with nothing moved,
        when a private API is missing or the windows can't move."""
        from .macos_background import BackgroundInputUnavailable, ensure_available, window_id

        if self._own and (current := SharedDisplay.current()) is not None:
            return current.id
        try:
            ensure_available()
        except BackgroundInputUnavailable as e:
            raise TargetUnavailable(f"Agents can't work on their own screen on this Mac: {e}") from e
        if not VirtualDisplay.supported():
            raise TargetUnavailable("This Mac can't create a hidden screen for agents, so they work here.")
        if self._parked:
            self.restore()  # A minimized/hidden parking ends; own screen takes the open windows.
        windows = [window for window in self.windows() if not _bool(window, "AXMinimized")]
        if self.hidden() or not windows:
            raise TargetUnavailable(f"{self.app_name} has no open window to move to the agents' screen.")
        try:
            display, slot = SharedDisplay.acquire()
        except Exception as e:  # Private API refused at runtime.
            raise TargetUnavailable(f"The agents' screen couldn't be created: {e}") from e
        self._own = True
        if not wait_until(lambda: display.bounds[2] > 0, 3):
            self._release_display()
            raise TargetUnavailable("The agents' screen didn't become ready.")
        SharedDisplay.settle()
        x, y, _, _ = display.bounds
        for index, window in enumerate(windows):
            position = _position(window)
            identifier = window_id(window)
            if identifier is None or position is None:
                continue
            offset = 40 + ((slot + index) % 12) * 30
            target = (x + offset, y + offset)
            _move(window, target)
            self._parked.append(_Parked(window, identifier, position, target))
        if not self._parked:
            self._release_display()
            raise TargetUnavailable(f"{self.app_name}'s window couldn't be moved to the agents' screen.")
        if not self._land(self._parked, display.bounds):
            self.restore()
            raise TargetUnavailable(f"{self.app_name}'s window didn't move to the agents' screen.")
        logger.info("own screen: windows=%d display=%s", len(self._parked), display.id)
        return display.id

    def follow(self) -> int:
        """Own screen: move windows the app opened since onto the agents' screen too
        (a new document, a dialog). Returns how many moved. "Bring it here" puts
        each one where it first opened."""
        from .macos_background import window_id

        display = SharedDisplay.current()
        if not self._own or display is None:
            return 0
        if self._here:
            return 0  # A person is using the app here; what it opens (a sign-in window) stays with them.
        bounds = display.bounds
        known = {entry.id for entry in self._parked}
        moved = 0
        for window in self.windows():
            if _bool(window, "AXMinimized"):
                continue
            identifier = window_id(window)
            if identifier is None or identifier in known:
                continue
            position = _position(window)
            if position is None:
                continue
            if _on_display(self._frame(identifier), bounds):
                # Opened on the agents' screen already: back here it goes beside the first window.
                home = self._parked[0].position if self._parked else (bounds[0], bounds[1])
                position = (home[0] + 30, home[1] + 30) if self._parked else position
                self._parked.append(_Parked(window, identifier, position, _position(window) or position))
                continue
            offset = 40 + (len(self._parked) % 12) * 30
            target = (bounds[0] + offset, bounds[1] + offset)
            _move(window, target)
            self._parked.append(_Parked(window, identifier, position, target))
            moved += 1
        if moved:
            logger.info("own screen: followed %d new window(s) of %s", moved, self.app_name)
        return moved

    def own_here(self, wanted: int | None = None) -> bool:
        """Own screen: bring window ``wanted`` (None: all the app's windows) to the person,
        where it was before. The app's other windows stay on the agents' screen, and
        ``follow`` waits until ``own_back``. True when a window came from there. Raises
        TargetUnavailable, with it put back, when it doesn't arrive."""
        display = SharedDisplay.current()
        if not self._own or display is None:
            return False
        self.follow()  # A window opened since the last check belongs there too.
        bounds, person = display.bounds, _person_rects(display.id)
        coming = [entry for entry in self._parked if wanted is None or entry.id == wanted]
        already = set(self._here)
        if wanted is not None:
            self._here.add(wanted)  # Also one that was never moved (minimized): follow must not take it.
        for entry in coming:
            if entry.id in already:
                continue  # Here already, where the person put it.
            self._here.add(entry.id)
            frame = self._frame(entry.id)
            _move(entry.window, _home(entry.position, frame[2:] if frame is not None else (1.0, 1.0), person))
        if not wait_until(lambda: not any(_on_display(self._frame(entry.id), bounds) for entry in coming), 2):
            self.own_back()
            raise TargetUnavailable(f"{self.app_name}'s window didn't come back from the agents' screen.")
        logger.info("own screen: %d window(s) of %s here for a person", len(coming), self.app_name)
        return bool(coming)

    def own_back(self) -> str:
        """Send what ``own_here`` brought back to the agents' screen. ``"back"``; ``"here"``
        when nothing was brought or the app left the agents' screen meanwhile; ``"gone"``
        when the window was closed here; ``"failed"`` when it didn't move."""
        held, self._here = self._here, set()
        display = SharedDisplay.current()
        if not self._own or display is None or not any(entry.id in held for entry in self._parked):
            return "here"
        bounds = display.bounds
        kept: list[_Parked] = []
        going: list[_Parked] = []
        for entry in self._parked:
            if entry.id in held:
                position = _position(entry.window)
                if position is None:
                    continue  # Closed while it was here.
                spot = entry.parked_at
                if not _on_display((*spot, 0, 0), bounds):  # The displays were rearranged.
                    spot = (bounds[0] + 40, bounds[1] + 40)
                # The person may have moved it: next time it comes back to where they left it.
                entry = replace(entry, position=position, parked_at=spot)
                _move(entry.window, spot)
                going.append(entry)
            kept.append(entry)
        self._parked = kept
        if not going:
            return "gone"
        for entry in going:
            if _bool(entry.window, "AXMinimized"):
                _set(entry.window, "AXMinimized", False)
        if self.hidden():
            _running_app(self.pid).unhide()
        landed = self._land(going, bounds)
        logger.info("own screen: %d window(s) of %s back, landed=%s", len(going), self.app_name, landed)
        return "back" if landed else "failed"

    def _land(self, entries: list[_Parked], bounds: Rect) -> bool:
        """Wait until the windows are on the display, moving any that isn't again."""
        def landed_all() -> bool:
            pending = [entry for entry in entries if not _on_display(self._frame(entry.id), bounds)]
            for entry in pending:
                _move(entry.window, entry.parked_at)
            return not pending

        return wait_until(landed_all, 3)

    def restore(self) -> None:
        """Minimize or hide again, then move the windows back while they're out of sight.
        For own screen ("Bring it here") the windows move straight back where they were."""
        here, self._here = self._here, set()
        if not self._parked:
            self._release_display()
            return
        if (window := self._unminimized) is not None:
            _set(window, "AXMinimized", True)
            wait_until(lambda: _bool(window, "AXMinimized"), 2)
        if self._unhid:
            _running_app(self.pid).hide()
            wait_until(self.hidden, 2)
        for entry in self._parked:
            if entry.id not in here:  # One a person has here stays where they put it.
                _move(entry.window, entry.position)
        logger.info("restored parked windows=%d", len(self._parked))
        self._parked = []
        self._unminimized = None
        self._unhid = False
        self._release_display()

    def _release_display(self) -> None:
        if self._own:
            self._own = False
            SharedDisplay.release()
        if self._display is not None:
            self._display.close()
            self._display = None


def _on_display(frame: tuple[float, float, float, float] | None, display: tuple[float, float, float, float]) -> bool:
    """True when the window's top-left corner is on the display, so it doesn't reach onto the user's screens."""
    if frame is None:
        return False
    x, y, _, _ = frame
    dx, dy, width, height = display
    return dx <= x < dx + width and dy <= y < dy + height


def _home(position: tuple[float, float], size: tuple[float, float], person: list[Rect]) -> tuple[float, float]:
    """Where a window comes back to: its old position, or the person's first display when
    that is on none of theirs any more (a monitor unplugged, or it opened on the agents' screen)."""
    if not person or any(_overlaps((*position, *size), rect) for rect in person):
        return position
    return person[0][0] + 60, person[0][1] + 60


def _running_app(pid: int) -> Any:
    import AppKit  # type: ignore

    app = AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
    if app is None:
        raise TargetUnavailable(f"The app with process ID {pid} is no longer running.")
    return app


def _attr(element: Any, name: str) -> Any:
    import ApplicationServices as AS  # type: ignore

    from .macos_background import copy_attribute

    return copy_attribute(AS, element, name)[1]


def _bool(element: Any, name: str) -> bool:
    return _attr(element, name) is True


def _set(element: Any, name: str, value: Any) -> bool:
    import ApplicationServices as AS  # type: ignore

    return AS.AXUIElementSetAttributeValue(element, name, value) == 0


def _position(window: Any) -> tuple[float, float] | None:
    import ApplicationServices as AS  # type: ignore

    value = _attr(window, "AXPosition")
    if value is None:
        return None
    ok, point = AS.AXValueGetValue(value, AS.kAXValueCGPointType, None)
    return (float(point.x), float(point.y)) if ok else None


def _move(window: Any, point: tuple[float, float]) -> bool:
    import ApplicationServices as AS  # type: ignore

    value = AS.AXValueCreate(AS.kAXValueCGPointType, point)
    return value is not None and _set(window, "AXPosition", value)
