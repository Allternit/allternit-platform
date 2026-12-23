#!/usr/bin/env python3
"""Drive the guest screen and keyboard over QMP (plan step 163). python3 stdlib only.

  qmp-drive.py SOCK shot OUT.png [HEAD]   screendump of head HEAD (default 0) as PNG; prints
                                         "<colours> <w>x<h>"
  qmp-drive.py SOCK type TEXT            type TEXT with QMP input-send-event key events (qcodes;
                                         A-Z with shift). Never echoes TEXT (it is a passcode).
  qmp-drive.py SOCK key NAME             one key press, NAME a QEMU qcode (ret, tab, esc, ...)

qemu-boot.sh --enforce uses it for the approval-card screendump (d2-approval-card.png) and, with
ENFORCE_UI=1, to type the CI device passcode into the card and press Enter. The card path needs a
Desktop release that shows the os_passcode card for `approval_required` (os/README.md, step 163);
until then the gate is the in-guest probe and the screendump is report only.
"""
import json
import socket
import struct
import sys
import time
import zlib

# Characters QMP can send as one qcode (plus shift for upper case and the shifted symbols).
PLAIN = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789"}
PLAIN.update({" ": "spc", "-": "minus", "=": "equal", ".": "dot", ",": "comma", "/": "slash",
              ";": "semicolon", "'": "apostrophe", "[": "bracket_left", "]": "bracket_right",
              "\\": "backslash", "`": "grave_accent"})
SHIFTED = {"!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8",
           "(": "9", ")": "0", "_": "minus", "+": "equal", ":": "semicolon", '"': "apostrophe",
           "<": "comma", ">": "dot", "?": "slash", "{": "bracket_left", "}": "bracket_right",
           "|": "backslash", "~": "grave_accent"}


def keys_for(ch):
    """(qcode, shift) for one character, or None when QMP cannot type it."""
    if ch in PLAIN:
        return PLAIN[ch], False
    if "A" <= ch <= "Z":
        return ch.lower(), True
    if ch in SHIFTED:
        return SHIFTED[ch], True
    return None


class Qmp:
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.settimeout(30)
        self.s.connect(path)
        self.f = self.s.makefile("rwb")
        json.loads(self.f.readline())  # greeting
        self.run("qmp_capabilities")

    def run(self, execute, arguments=None):
        m = {"execute": execute}
        if arguments:
            m["arguments"] = arguments
        self.f.write((json.dumps(m) + "\n").encode())
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                sys.exit("qmp: connection closed")
            r = json.loads(line)
            if "event" in r:
                continue
            if "error" in r:
                sys.exit("qmp: %s failed: %s" % (execute, r["error"].get("desc", r["error"])))
            return r.get("return")

    def keys(self, qcodes, down):
        ev = [{"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": q}}} for q in qcodes]
        self.run("input-send-event", {"events": ev})

    def press(self, qcode, shift=False):
        held = ["shift"] if shift else []
        self.keys(held + [qcode], True)
        time.sleep(0.03)
        self.keys([qcode] + held, False)
        time.sleep(0.03)

    def close(self):
        self.s.close()


def read_ppm(path):
    data = open(path, "rb").read()
    tok, i = [], 0
    while len(tok) < 4:
        while data[i:i + 1].isspace():
            i += 1
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        tok.append(data[i:j])
        i = j
    i += 1
    if tok[0] != b"P6" or int(tok[3]) != 255:
        sys.exit("not an 8-bit P6 ppm: %s" % path)
    w, h = int(tok[1]), int(tok[2])
    return w, h, data[i:i + w * h * 3]


def write_png(w, h, px, out):
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + px[y * w * 3:(y + 1) * w * 3] for y in range(h))
    with open(out, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def main(argv):
    if len(argv) < 3:
        sys.exit(__doc__)
    sock, cmd, rest = argv[1], argv[2], argv[3:]
    if cmd == "shot" and rest:
        out = rest[0]
        ppm = out[:-4] + ".ppm" if out.endswith(".png") else out + ".ppm"
        q = Qmp(sock)
        args = {"filename": ppm}
        if len(rest) > 1:
            args["head"] = int(rest[1])
        q.run("screendump", args)
        q.close()
        w, h, px = read_ppm(ppm)
        write_png(w, h, px, out)
        print("%d %dx%d" % (len({px[k:k + 3] for k in range(0, len(px), 3)}), w, h))
    elif cmd == "type" and rest:
        text = rest[0]
        plan = [keys_for(c) for c in text]
        if any(k is None for k in plan):
            sys.exit("qmp-drive: a character in the text has no qcode")
        q = Qmp(sock)
        for qcode, shift in plan:
            q.press(qcode, shift)
        q.close()
        print("typed %d keys" % len(plan))
    elif cmd == "key" and rest:
        q = Qmp(sock)
        q.press(rest[0])
        q.close()
        print("pressed %s" % rest[0])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv)
