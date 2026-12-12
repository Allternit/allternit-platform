#!/usr/bin/env python3
"""Linux sandbox adapter: probe INPUT OUTPUT; frame INPUT MS OUTPUT; audio INPUT START_MS DURATION_MS OUTPUT.
Requires operator-installed bubblewrap, ffmpeg, ffprobe. No network, writable host
paths or shell interpolation. Rust caller owns a private temporary directory.
"""
import json
import os
import resource
import re
import shutil
import subprocess
import sys


def main():
    action = sys.argv[1]
    source = os.path.realpath(sys.argv[2])
    dest = os.path.realpath(sys.argv[-1])
    if action not in ("probe", "frame", "audio", "pdf-probe", "pdf-page") or os.path.dirname(source) != os.path.dirname(dest):
        raise ValueError("invalid media operation")
    bwrap = shutil.which("bwrap")
    program = shutil.which({"probe": "ffprobe", "frame": "ffmpeg", "audio": "ffmpeg", "pdf-probe": "pdfinfo", "pdf-page": "pdftoppm"}[action])
    if not bwrap or not program:
        raise ValueError("sandbox or decoder unavailable")
    resource.setrlimit(resource.RLIMIT_CPU, (15, 15))
    resource.setrlimit(resource.RLIMIT_AS, (768 * 1024**2, 768 * 1024**2))
    resource.setrlimit(resource.RLIMIT_FSIZE, (8 * 1024**2, 8 * 1024**2))
    resource.setrlimit(resource.RLIMIT_NOFILE, (64, 64))
    args = [bwrap, "--die-with-parent", "--unshare-all", "--new-session", "--ro-bind", "/usr", "/usr"]
    for path in ("/lib", "/lib64", "/bin"):
        if os.path.exists(path):
            args += ["--ro-bind", path, path]
    args += ["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--dir", "/work",
             "--ro-bind", source, "/work/source", "--bind", os.path.dirname(dest), "/output"]
    if action == "pdf-probe":
        output = subprocess.run(args + [program, "/work/source"], capture_output=True, timeout=18, check=True).stdout
        if len(output) > 65536:
            raise ValueError("PDF metadata too large")
        counts = re.findall(rb"(?m)^Pages:\s+(\d+)\s*$", output)
        if len(counts) != 1 or not 0 < int(counts[0]) <= 4:
            raise ValueError("PDF must contain one to four pages")
        print(json.dumps({"pages": int(counts[0])}))
    elif action == "pdf-page":
        page = int(sys.argv[3])
        if not 1 <= page <= 4:
            raise ValueError("invalid PDF page")
        args += [program, "-f", str(page), "-l", str(page), "-scale-to", "2048", "-singlefile", "-jpeg", "/work/source", "/output/" + os.path.basename(dest)]
        subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=18, check=True)
        os.replace(dest + ".jpg", dest)
    elif action == "probe":
        args += [program, "-v", "error", "-protocol_whitelist", "file", "-format_whitelist", "mov,matroska,webm", "-show_entries",
                 "format=duration,format_name:stream=codec_type,width,height", "-of", "json", "/work/source"]
        output = subprocess.run(args, capture_output=True, timeout=18, check=True).stdout
        if len(output) > 65536:
            raise ValueError("probe too large")
        data = json.loads(output)
        formats = set(data["format"]["format_name"].split(","))
        if not formats.intersection({"mov", "mp4", "matroska", "webm"}):
            raise ValueError("container is not allowed")
        duration = float(data["format"]["duration"])
        if not 0 < duration <= 120 or not any(s.get("codec_type") == "video" for s in data["streams"]):
            raise ValueError("invalid video")
        if any(s.get("width", 0) * s.get("height", 0) > 24000000 for s in data["streams"]):
            raise ValueError("video dimensions too large")
        print(json.dumps({"durationMs": round(duration * 1000)}))
    else:
        args += [program, "-nostdin", "-v", "error", "-threads", "1", "-protocol_whitelist", "file", "-format_whitelist", "mov,matroska,webm", "-i", "/work/source"]
        if action == "frame":
            at = int(sys.argv[3])
            if not 0 <= at <= 120000:
                raise ValueError("invalid timestamp")
            args += ["-ss", str(at / 1000), "-frames:v", "1", "-vf", "scale=2048:2048:force_original_aspect_ratio=decrease", "-f", "image2", "-vcodec", "mjpeg"]
        else:
            start_ms, duration_ms = int(sys.argv[3]), int(sys.argv[4])
            if not 0 <= start_ms < 120000 or not 0 < duration_ms <= 120000 or start_ms + duration_ms > 120500:
                raise ValueError("invalid audio interval")
            args += ["-ss", str(start_ms / 1000), "-t", str(duration_ms / 1000), "-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-f", "wav"]
        args += ["-y", "/output/" + os.path.basename(dest)]
        subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=18, check=True)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit(1)
