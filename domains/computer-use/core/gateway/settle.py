"""Lazy quiet wait for browser reads.

Actions reply at once. The next read of the same tab waits while requests
started since the action are still in flight:

- until none has been for ACU_SETTLE_QUIET_MS (150), or
- ACU_SETTLE_CAP_MS (3000) after the action finished, whichever comes first.

A read sent after the cap, or after the quiet window with nothing in flight,
does not wait. The quiet window starts when the action finishes, which is also
the grace for a request the click is only about to start: a read sent right
after an action that requests nothing costs up to that window.

Never counted: WebSocket, EventSource, media and ping requests, anything
started before the action, and long polls. A long poll is an endpoint (method
and URL without the query) that has once stayed open for 10 s or more on this
tab. It can hold one read to the cap before it is learned; after that it is
ignored.

ACU_SETTLE=off disables all of it.
"""

from __future__ import annotations

import asyncio
import os
import time
from typing import Any, Awaitable, Callable, Optional

IGNORED_TYPES = {"websocket", "eventsource", "media", "ping"}
LONG_POLL_S = 10.0
STEP_S = 0.025


def enabled() -> bool:
    return os.environ.get("ACU_SETTLE", "").strip().lower() != "off"


def _seconds(name: str, default_ms: int) -> float:
    try:
        return max(0.0, float(os.environ.get(name) or default_ms)) / 1000
    except ValueError:
        return default_ms / 1000


def _key(request: Any) -> tuple[str, str]:
    return request.method, request.url.split("#")[0].split("?")[0]


class Settle:
    """One tab's requests and the time of its last action."""

    def __init__(self, clock: Callable[[], float] = time.monotonic,
                 sleep: Callable[[float], Awaitable[Any]] = asyncio.sleep):
        self.clock, self.sleep = clock, sleep
        self.quiet = _seconds("ACU_SETTLE_QUIET_MS", 150)
        self.cap = _seconds("ACU_SETTLE_CAP_MS", 3000)
        self.pending: dict[Any, float] = {}
        self.long_polls: set[tuple[str, str]] = set()
        self.since: Optional[float] = None  # count requests started from here
        self.done: Optional[float] = None  # last action finished; None while it runs
        self.last_end = 0.0

    def listen(self, page: Any) -> None:
        page.on("request", self.started)
        page.on("requestfinished", self.ended)
        page.on("requestfailed", self.ended)

    def started(self, request: Any) -> None:
        try:
            if request.resource_type not in IGNORED_TYPES:
                self.pending[request] = self.clock()
        except Exception:
            pass

    def ended(self, request: Any) -> None:
        try:
            start = self.pending.pop(request, None)
            if start is None:
                return
            now = self.clock()
            if now - start >= LONG_POLL_S:
                self.long_polls.add(_key(request))
            elif self._counts(request, start):
                self.last_end = now
        except Exception:
            pass

    def _counts(self, request: Any, start: float) -> bool:
        return self.since is not None and start >= self.since and _key(request) not in self.long_polls

    def _busy(self) -> bool:
        return any(self._counts(r, t) for r, t in self.pending.items())

    def begin(self) -> None:
        """An action is starting."""
        try:
            now = self.clock()
            for request, start in list(self.pending.items()):
                if now - start >= LONG_POLL_S:
                    self.long_polls.add(_key(request))
                    del self.pending[request]
            # A second action must not forget what the one just before is still loading.
            if not (self.done is not None and now - self.done < self.cap and self._busy()):
                self.since = now
            self.done = None
        except Exception:
            pass

    def end(self) -> None:
        """The action finished, successfully or not."""
        self.done = self.clock()

    async def wait(self, closed: Callable[[], bool] = lambda: False) -> None:
        try:
            if self.since is None:
                return
            limit = self.clock() + self.cap
            while not closed():
                now = self.clock()
                done = self.done
                deadline = limit if done is None else min(limit, done + self.cap)
                if now >= deadline:
                    return
                if done is not None and not self._busy() and now - max(done, self.last_end) >= self.quiet:
                    return
                await self.sleep(min(STEP_S, deadline - now))
        except Exception:
            return
