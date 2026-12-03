#!/usr/bin/env python3
"""Count distinct style values in CSS, SCSS, TSX and JSX files under a path.

Read-only: it reads files and prints a table. It writes nothing.

Usage:
    python3 count_styles.py PATH [--top N]

Counts colors (hex, rgb/rgba, hsl/hsla), font sizes, spacing values
(margin, padding, gap in px or rem) and border radii. Counts come from simple
pattern matching, so dynamic and generated values are not seen.
"""
import argparse
import os
import re
import sys
from collections import Counter

EXTS = {".css", ".scss", ".tsx", ".jsx"}
SKIP_DIRS = {"node_modules", ".git", "dist", "build", ".next", "target", "vendor"}

HEX = re.compile(r"#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})\b")
FUNC = re.compile(r"\b(?:rgba?|hsla?)\([^)]*\)", re.I)
FONT_SIZE = re.compile(r"font-?[sS]ize\s*:\s*['\"]?(-?[\d.]+(?:px|rem|em))")
SPACING = re.compile(
    r"\b(?:margin|padding|gap|row-gap|column-gap)(?:-(?:top|right|bottom|left|inline|block)(?:-(?:start|end))?)?"
    r"\s*:\s*['\"]?([^;'\"}\n]+)"
)
LEN = re.compile(r"(?<![\w.#-])(-?\d*\.?\d+)(px|rem)\b")
RADIUS = re.compile(r"border-?[rR]adius\s*:\s*['\"]?([^;'\"}\n]+)")


def norm_color(s):
    s = s.lower().replace(" ", "")
    if s.startswith("#") and len(s) == 4:
        s = "#" + "".join(c * 2 for c in s[1:])
    return s


def norm_len(num, unit):
    n = float(num)
    return f"{int(n) if n == int(n) else n}{unit}"


def scan_file(path, counters):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            text = f.read()
    except OSError:
        return False
    for m in HEX.finditer(text):
        counters["color"][norm_color(m.group())] += 1
    for m in FUNC.finditer(text):
        counters["color"][norm_color(m.group())] += 1
    for m in FONT_SIZE.finditer(text):
        counters["font size"][norm_len(re.match(r"-?[\d.]+", m.group(1)).group(), re.search(r"[a-z]+$", m.group(1)).group())] += 1
    for m in SPACING.finditer(text):
        for n, u in LEN.findall(m.group(1)):
            counters["spacing"][norm_len(n, u)] += 1
    for m in RADIUS.finditer(text):
        for n, u in LEN.findall(m.group(1)):
            counters["radius"][norm_len(n, u)] += 1
    return True


def main():
    ap = argparse.ArgumentParser(description="Count distinct colors, font sizes, spacing and radii (read-only).")
    ap.add_argument("path", help="file or folder to scan")
    ap.add_argument("--top", type=int, default=12, help="rows to show per group (default 12)")
    args = ap.parse_args()

    counters = {k: Counter() for k in ("color", "font size", "spacing", "radius")}
    files = 0
    if os.path.isfile(args.path):
        files += scan_file(args.path, counters)
    else:
        for root, dirs, names in os.walk(args.path):
            dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
            for n in names:
                if os.path.splitext(n)[1].lower() in EXTS:
                    files += scan_file(os.path.join(root, n), counters)

    print(f"Scanned {files} files under {args.path}")
    print(f"{'group':<10} {'distinct':>8} {'uses':>7}  top values (value x count)")
    print("-" * 78)
    for group, c in counters.items():
        top = ", ".join(f"{v} x{n}" for v, n in c.most_common(args.top))
        print(f"{group:<10} {len(c):>8} {sum(c.values()):>7}  {top}")
    print("\nCounts are from pattern matching: dynamic, generated and token-based values are not seen.")


if __name__ == "__main__":
    sys.exit(main())
