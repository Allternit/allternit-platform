"""The page a login would go to, asked from the bot's own Chrome.

allternit-api (computer_login_page.rs) sends this to a bot's Linux computer and runs it there with
`python3 -I`. It reads one base64 JSON object on stdin:

    {"port": 9310, "types": ["password"]}                                  check
    {"port": 9310, "types": ["password"], "host": "...", "value": "..."}   fill

and prints {"host": ..., "ok": bool, "filled": bool}, or {} when anything is unclear.

The answers come from Chrome's DevTools port. The code below runs in an isolated world, where the
page's own scripts can't change `location`, `document` or the input classes. It runs only in the top
page, so a focused frame counts as no field. The check and the write are one uninterrupted call in
one document: the page can't change between them.
"""

import base64
import http.client
import json
import os
import socket
import struct
import sys

IN_PAGE = """(ask) => {
  if (document.visibilityState !== "visible") return null;
  let field = document.activeElement;
  while (field && field.shadowRoot && field.shadowRoot.activeElement) field = field.shadowRoot.activeElement;
  const ok = location.protocol === "https:" && location.port === "" && field instanceof HTMLInputElement
    && !field.disabled && !field.readOnly && ask.types.includes(field.type)
    && (ask.host === undefined || ask.host === location.hostname);
  if (ok && ask.value !== undefined && ask.host !== undefined) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(field, ask.value);
    field.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, inputType: "insertText" }));
    field.dispatchEvent(new Event("change", { bubbles: true }));
    return { host: location.hostname, ok, filled: true };
  }
  return { host: location.hostname, ok, filled: false };
}"""


class Page:
    """One tab, over its DevTools WebSocket (the guest image has no WebSocket package)."""

    def __init__(self, port, target_id):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=4)
        self.reader = self.sock.makefile("rb")
        self.calls = 0
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (
                f"GET /devtools/page/{target_id} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
            ).encode()
        )
        if b" 101 " not in self.reader.readline():
            raise ConnectionError("no DevTools session")
        while self.reader.readline().strip():
            pass
        frame = self.call("Page.getFrameTree")["frameTree"]["frame"]["id"]
        self.world = self.call("Page.createIsolatedWorld", frameId=frame, worldName="allternit-vault")["executionContextId"]

    def call(self, method, **params):
        self.calls += 1
        data = json.dumps({"id": self.calls, "method": method, "params": params}).encode()
        size = len(data)
        head = bytes([0x81, 0x80 | size]) if size < 126 else b"\x81\xfe" + struct.pack(">H", size) if size < 65536 else b"\x81\xff" + struct.pack(">Q", size)
        mask = os.urandom(4)
        self.sock.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))
        while True:
            reply = json.loads(self.message())
            if reply.get("id") == self.calls:
                return reply["result"]

    def message(self):
        text = b""
        while True:
            first, size = self.read(2)
            if size == 126:
                size = struct.unpack(">H", self.read(2))[0]
            elif size == 127:
                size = struct.unpack(">Q", self.read(8))[0]
            part = self.read(size)
            if first & 0x0F in (0, 1):  # text and its continuations; pings carry nothing to read
                text += part
                if first & 0x80:
                    return text

    def read(self, size):
        data = self.reader.read(size)
        if len(data) != size:
            raise ConnectionError("Chrome closed the session")
        return data

    def ask(self, question):
        expression = f"({IN_PAGE})({json.dumps(question)})"
        reply = self.call("Runtime.evaluate", expression=expression, contextId=self.world, returnByValue=True)
        return reply["result"].get("value")


def main():
    question = json.loads(base64.b64decode(sys.stdin.read()))
    port = int(question.pop("port"))
    listing = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    listing.request("GET", "/json/list")
    tabs = [Page(port, t["id"]) for t in json.load(listing.getresponse()) if t.get("type") == "page"]
    look = {"types": question["types"]}
    in_front = [(tab, seen) for tab in tabs if (seen := tab.ask(look))]
    if len(in_front) != 1:  # two windows showing: which one the bot means is unknown
        return {}
    tab, seen = in_front[0]
    return tab.ask(question) if "value" in question else seen


try:
    answer = main() or {}
except Exception:  # never the error text: it could repeat what was sent
    answer = {}
print(json.dumps(answer))
