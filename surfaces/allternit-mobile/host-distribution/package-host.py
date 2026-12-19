"""Plan or locally sign an Allternit host release. No install, upload or publishing."""
import argparse
import hashlib
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def run(folder, *args, capture=False):
    return subprocess.run(args, cwd=folder, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None,
                          stderr=subprocess.STDOUT if capture else None).stdout


def ios(args, temp):
    folder = ROOT / "ios"
    options = plistlib.loads(args.export_options.read_bytes())
    if options.get("destination", "export") != "export" or not options.get("teamID"):
        raise SystemExit("Use a local export plist with an explicit teamID.")
    if not (folder / "Config/Secrets.xcconfig").is_file():
        raise SystemExit("Configure the iOS signing checkout first.")
    archive = temp / "Allternit.xcarchive"
    run(folder, "xcodegen", "generate")
    run(folder, "xcodebuild", "-project", "Allternit.xcodeproj", "-scheme", "Allternit",
        "-configuration", "Release", "-destination", "generic/platform=iOS",
        "-archivePath", archive, "archive")
    run(folder, "xcodebuild", "-exportArchive", "-archivePath", archive,
        "-exportOptionsPlist", args.export_options, "-exportPath", temp / "export")
    package, = (temp / "export").glob("*.ipa")
    run(temp, "ditto", "-x", "-k", package, temp / "check")
    app, = (temp / "check/Payload").glob("*.app")
    info = plistlib.loads((app / "Info.plist").read_bytes())
    if info["CFBundleIdentifier"] != "com.allternit.mobile":
        raise SystemExit("Unexpected iOS app identity.")
    run(temp, "codesign", "--verify", "--deep", "--strict", app)
    signing = run(temp, "codesign", "-dv", "--verbose=4", app, capture=True)
    if "TeamIdentifier=" + options["teamID"] not in signing.splitlines():
        raise SystemExit("Unexpected signing team.")
    return package


def android(args, temp):
    folder = ROOT / "android"
    if any(not os.getenv("ALLTERNIT_ANDROID_" + key, "").strip()
           for key in ("KEYSTORE", "KEYSTORE_PASSWORD", "KEY_ALIAS", "KEY_PASSWORD")):
        raise SystemExit("The four Android signing variables must be present.")
    wrapper = folder / ("gradlew.bat" if os.name == "nt" else "gradlew")
    target = "Nativeapp" if args.target == "nativeapp" else "Play"
    run(folder, wrapper, ":app:bundle" + target + "Release")
    source, = (folder / "app/build/outputs/bundle" / (args.target + "Release")).glob("*.aab")
    package = temp / "release.aab"
    shutil.copyfile(source, package)
    run(temp, "java", ROOT / "host-distribution/VerifyBundle.java", package, args.cert)
    return package


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=["ios", "nativeapp", "play"])
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--export-options", type=Path)
    parser.add_argument("--cert", help="Android upload certificate SHA-256, hex")
    parser.add_argument("--sign", action="store_true")
    args = parser.parse_args()
    if args.target == "ios" and not args.export_options:
        parser.error("Provide --export-options pointing to a local export plist.")
    if args.export_options:
        args.export_options = args.export_options.absolute()
    if args.target != "ios" and not re.fullmatch("[a-fA-F0-9]{64}", args.cert or ""):
        parser.error("Provide --cert for the release signer.")
    extension = ".ipa" if args.target == "ios" else ".aab"
    target = args.output.absolute() / ("Allternit-" + args.target + extension)
    checksum = Path(str(target) + ".sha256")
    print(f"Allternit shared host {args.target} -> {target}")
    if not args.sign:
        return
    if not target.parent.is_dir() or any(os.path.lexists(p) for p in (target, checksum)):
        parser.error("Choose an existing output directory with no matching release.")
    with tempfile.TemporaryDirectory(dir=target.parent) as folder:
        package = (ios if args.target == "ios" else android)(args, Path(folder))
        with zipfile.ZipFile(package) as archive:
            if archive.testzip() is not None:
                raise SystemExit("Release archive is damaged.")
        digest = hashlib.sha256()
        with package.open("rb") as source, target.open("xb") as dest:
            for chunk in iter(lambda: source.read(1048576), b""):
                digest.update(chunk)
                dest.write(chunk)
        with checksum.open("x", encoding="utf-8") as receipt:
            receipt.write(f"{digest.hexdigest()}  {target.name}\n")


if __name__ == "__main__":
    main()
