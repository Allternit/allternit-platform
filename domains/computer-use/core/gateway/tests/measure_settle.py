#!/usr/bin/env python3
"""Do agents read browser pages before results have loaded?

Drives the handler behind POST /v1/toolset/browser (toolset_browser.py) against
local pages in settle_fixtures/, headless, and writes a Markdown table.

    python3 measure_settle.py [output.md]     (needs playwright + fastapi)

ACU_SETTLE=off measures the behaviour without the quiet wait (settle.py).

If Playwright's own browser build is not installed, the newest headless shell
already in its cache is used. Nothing is downloaded.
"""
import asyncio
import datetime
import os
import platform
import statistics
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from session_manager import session_manager  # noqa: E402
from toolset_browser import ToolsetBrowserRequest, toolset_browser  # noqa: E402

DEFAULT_OUT = HERE.parents[6] / "handoffs/needs-you-one-app-2026-12-26/settle-baseline.md"
RESULT = "RESULT-READY"
RUNS = 5
CASES = [
    ("A2: fetch, 100 ms", "fetch.html?d=100"),
    ("A: fetch, 400 ms", "fetch.html?d=400"),
    ("A2: fetch, 1500 ms", "fetch.html?d=1500"),
    ("B: stream + 1 s poll, instant change", "stream.html"),
    ("C: fetch, 400 ms, read 1 s after click", "fetch.html?d=400", 1.0),
]
STOP = threading.Event()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, body: bytes, kind: str = "text/plain"):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        url = urlparse(self.path)
        name = url.path.lstrip("/")
        try:
            if name in ("fetch.html", "stream.html"):
                self.send((HERE / "settle_fixtures" / name).read_bytes(), "text/html; charset=utf-8")
            elif name == "result":
                STOP.wait(int(parse_qs(url.query)["d"][0]) / 1000)
                self.send(RESULT.encode())
            elif name == "poll":
                self.send(b"ok")
            elif name == "events":
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.end_headers()
                while not STOP.is_set():
                    self.wfile.write(b"data: tick\n\n")
                    self.wfile.flush()
                    STOP.wait(0.25)
            else:
                self.send_error(404)
        except (BrokenPipeError, ConnectionResetError):
            pass


async def call(member: str, **inp):
    reply = await toolset_browser(ToolsetBrowserRequest(session_id="settle", member=member, input=inp))
    if reply["is_error"]:
        raise RuntimeError(f"{member}: {reply.get('text')}")
    return reply


async def start_browser() -> str:
    """Let session_manager launch; fall back to a cached headless shell."""
    await session_manager.initialize()
    if session_manager._browser:
        return "Playwright bundled build"
    cache = Path.home() / "Library/Caches/ms-playwright"
    shells = sorted(cache.glob("chromium_headless_shell-*/*/chrome-headless-shell"),
                    key=lambda p: int(p.parts[-3].rsplit("-", 1)[1]))
    if not shells:
        raise SystemExit("No Playwright browser is installed; nothing was measured.")
    # Same launch arguments as SessionManager.initialize.
    session_manager._browser = await session_manager._playwright.chromium.launch(
        executable_path=str(shells[-1]),
        headless=True,
        args=["--no-sandbox", "--disable-dev-shm-usage", "--disable-gpu", "--disable-web-security",
              "--disable-features=IsolateOrigins,site-per-process"],
    )
    return f"cached {shells[-1].parts[-3]}, not this Playwright's own build"


async def one_run(url: str, pause: float = 0.0) -> dict:
    await call("navigate", url=url)
    found = await call("find", query="Search flights button")
    ref = found["text"].split("[", 1)[1].split("]", 1)[0]

    start = time.perf_counter()
    clicked = await call("left_click", target={"type": "ref", "ref": ref})
    replied = time.perf_counter()
    await asyncio.sleep(pause)
    asked = time.perf_counter()
    read = await call("get_page_text")
    done = time.perf_counter()

    return {
        "click_ms": (replied - start) * 1000,
        "read_ms": (done - start) * 1000,
        "call_ms": (done - asked) * 1000,
        # The reply has no page text; a tab title is the only page content in it.
        "in_reply": any(RESULT in t["title"] for t in clicked["browser_state"]["tabs"]),
        "in_read": RESULT in read["text"],
    }


def machine() -> str:
    try:
        chip = subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip()
    except Exception:
        chip = platform.machine()
    return f"{chip}, {platform.system()} {platform.mac_ver()[0] or platform.release()}"


async def main() -> None:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_OUT
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}/"
    rows, version = [], ""
    try:
        build = await start_browser()
        for label, path, *pause in CASES:
            runs = [await one_run(base + path, *pause) for _ in range(RUNS)]
            cells = [label]
            for key in ("click_ms", "read_ms", "call_ms"):
                values = [r[key] for r in runs]
                cells += [f"{statistics.median(values):.0f}", f"{max(values):.0f}"]
            cells += [f"{sum(r[k] for r in runs)}/{RUNS}" for k in ("in_reply", "in_read")]
            rows.append("| " + " | ".join(cells) + " |")
            await call("navigate", url="about:blank")
        version = session_manager._browser.version
    finally:
        STOP.set()
        await session_manager.shutdown()
        server.shutdown()
        server.server_close()

    report = "\n".join([
        f"# Settle measurement (quiet wait {'off' if os.environ.get('ACU_SETTLE') == 'off' else 'on'})",
        "",
        f"- Date: {datetime.datetime.now():%Y-%m-%d %H:%M}",
        f"- Machine: {machine()}",
        f"- Browser: Chromium {version} ({build})",
        "- Mode: headless; `toolset_browser()` called in process (no HTTP hop to the gateway); "
        f"click by ref, then `get_page_text` at once unless the case says otherwise; {RUNS} runs per case",
        "",
        "Times are ms from calling the click; \"Read call\" is the `get_page_text` call alone. "
        "\"Worst\" is the slowest run.",
        "",
        "| Case | Click reply, median | Click reply, worst | Next read done, median | Next read done, worst "
        "| Read call, median | Read call, worst | Result in click reply | Result in next read |",
        "|---|---|---|---|---|---|---|---|---|",
        *rows,
        "",
        "## Limits",
        "",
        "- A click reply carries tab titles and URLs only. These fixtures put the result in the title "
        "so the reply can be checked; a page that does not do that shows nothing in the reply.",
        "- The next read was sent with no model thinking time. A real agent usually has a model turn "
        "between the click and the read (not measured here; typically around a second or more), so a "
        "400 ms result would normally have arrived anyway. Scripted or batched calls do not get that pause.",
        "- Local server, tiny pages. No real flight search was run, so real load times are unknown.",
        "",
    ])
    out.write_text(report)
    print(report)
    print(f"Written to {out}")


if __name__ == "__main__":
    asyncio.run(asyncio.wait_for(main(), 50))
