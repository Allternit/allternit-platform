"""settle.py's wait rules, on a fake clock."""

import asyncio
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import settle  # noqa: E402


class Request:
    def __init__(self, url="http://x/result", kind="fetch"):
        self.url, self.resource_type, self.method = url, kind, "GET"


class Clock:
    """Sleeping advances time and fires the events that came due."""

    def __init__(self):
        self.now = 100.0
        self.due = []

    def __call__(self):
        return self.now

    def at(self, delay, fn, *args):
        self.due.append((self.now + delay, fn, args))

    async def sleep(self, seconds):
        self.now += seconds
        for item in [d for d in self.due if d[0] <= self.now]:
            self.due.remove(item)
            item[1](*item[2])


@pytest.fixture
def clock(monkeypatch):
    for name in ("ACU_SETTLE", "ACU_SETTLE_QUIET_MS", "ACU_SETTLE_CAP_MS"):
        monkeypatch.delenv(name, raising=False)
    return Clock()


def waited(tracker, clock):
    start = clock.now
    asyncio.run(tracker.wait())
    return clock.now - start


def clicked(clock, *requests):
    tracker = settle.Settle(clock, clock.sleep)
    tracker.begin()
    for request in requests:
        tracker.started(request)
    tracker.end()
    return tracker


def test_slow_fetch_is_waited_for_and_streams_are_not(clock):
    request = Request()
    tracker = clicked(clock, request, Request("http://x/events", "eventsource"))
    clock.at(1.5, tracker.ended, request)
    assert waited(tracker, clock) == pytest.approx(1.65, abs=0.05)


def test_cap_counts_from_the_action(clock):
    tracker = clicked(clock, Request())
    clock.now += 2.0
    assert waited(tracker, clock) == pytest.approx(1.0, abs=0.01)


def test_no_wait_after_a_pause_or_for_earlier_requests(clock):
    tracker = clicked(clock, Request())
    clock.now += 3.1
    assert waited(tracker, clock) == 0

    tracker = settle.Settle(clock, clock.sleep)
    tracker.started(Request())
    clock.now += 1.0
    tracker.begin()
    tracker.end()
    clock.now += 0.2
    assert waited(tracker, clock) == 0


def test_failed_request_releases(clock):
    request = Request()
    tracker = clicked(clock, request)
    clock.at(0.5, tracker.ended, request)
    assert waited(tracker, clock) == pytest.approx(0.65, abs=0.05)


def test_second_action_keeps_the_first_ones_loading(clock):
    request = Request()
    tracker = clicked(clock, request)
    tracker.begin()
    tracker.end()
    clock.at(1.0, tracker.ended, request)
    assert waited(tracker, clock) == pytest.approx(1.15, abs=0.05)


def test_long_poll_is_ignored_once_learned(clock):
    first = Request("http://x/poll?cursor=1")
    tracker = settle.Settle(clock, clock.sleep)
    tracker.started(first)
    clock.now += 30
    tracker.ended(first)
    tracker.begin()
    tracker.started(Request("http://x/poll?cursor=2"))
    tracker.end()
    assert waited(tracker, clock) == pytest.approx(0.15, abs=0.05)


def test_off_switch_attaches_nothing(clock, monkeypatch):
    import toolset_browser

    class Page:
        def __init__(self):
            self.events = []

        def on(self, event, _):
            self.events.append(event)

    monkeypatch.setenv("ACU_SETTLE", "off")
    tabs, page = toolset_browser.SessionTabs(None), Page()
    tabs.tab_id(page)
    assert tabs.settle == {}
    assert "request" not in page.events and "requestfinished" not in page.events
