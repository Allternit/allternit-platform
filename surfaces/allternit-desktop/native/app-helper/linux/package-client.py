"""Preview a Linux account-app launcher. Only --sign produces a Debian package."""
import argparse
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for option in ("slug", "name", "version", "maintainer", "fingerprint"):
        cli.add_argument("--" + option, required=True)
    cli.add_argument("--icon", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--sign", action="store_true")
    args = cli.parse_args()
    for value, pattern in (
        (args.slug, r"[a-z0-9][a-z0-9-]{0,61}[a-z0-9]"),
        (args.name, r"[\w][\w .&'()-]{0,59}"),
        (args.version, r"[0-9]+\.[0-9]+\.[0-9]+"),
        (args.maintainer, r"[\w .-]+ <[\w.+-]+@[\w.-]+>"),
        (args.fingerprint, r"(?:[\da-fA-F]{40}|[\da-fA-F]{64})"),
    ):
        if not re.fullmatch(pattern, value):
            cli.error("Review slug, display name, three-part version, maintainer and full signing fingerprint.")
    if args.icon.stat().st_size > 2_000_000 or not args.icon.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"):
        cli.error("Supply approved PNG artwork up to 2 MB.")
    package = "allternit-" + args.slug
    url = "https://ai.allternit.com/app/" + args.slug
    dest = args.output.resolve() / f"{package}_{args.version}_all.deb"
    print(args.name, url, dest, args.maintainer, args.fingerprint, sep="\n")
    if not args.sign:
        return
    dest.parent.mkdir(parents=True, exist_ok=True)
    if any(dest.parent.iterdir()):
        cli.error("Choose an empty output directory.")
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp) / "root"
        for directory in ("DEBIAN", "usr/share/applications", "usr/share/pixmaps"):
            (root / directory).mkdir(parents=True)
        (root / "DEBIAN/control").write_text(
            f"Package: {package}\nVersion: {args.version}\nArchitecture: all\n"
            f"Maintainer: {args.maintainer}\nDepends: xdg-utils\nSection: web\n"
            f"Priority: optional\nDescription: Open {args.name} in the Allternit account workspace\n"
        )
        (root / f"usr/share/applications/{package}.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName={args.name}\nIcon={package}\n"
            f"Exec=xdg-open {url}\nTerminal=false\nCategories=Network;\n"
        )
        shutil.copyfile(args.icon, root / f"usr/share/pixmaps/{package}.png")
        staged = Path(temp) / dest.name
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", root, staged], check=True)
        sig = staged.with_suffix(".deb.asc")
        subprocess.run(["gpg", "--batch", "--local-user", args.fingerprint,
                        "--armor", "--detach-sign", "--output", sig, staged], check=True)
        subprocess.run(["gpg", "--verify", sig, staged], check=True)
        checksum = hashlib.sha256(staged.read_bytes()).hexdigest()
        for path in (staged, sig):
            shutil.copyfile(path, dest.parent / path.name)
        dest.with_suffix(".deb.sha256").write_text(f"{checksum}  {dest.name}\n")


if __name__ == "__main__":
    main()
