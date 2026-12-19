"""Stage an approved Mac client from the existing universal AppHelper.

Print the plan by default. Never upload, notarize or change the app audience.
"""
import argparse
import pathlib
import plistlib
import re
import shutil
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--slug", required=True)
    parser.add_argument("--name", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--build", required=True, type=int)
    parser.add_argument("--identity", required=True)
    parser.add_argument("--icon", type=pathlib.Path, required=True)
    parser.add_argument("--output", type=pathlib.Path, required=True)
    parser.add_argument("--sign", action="store_true")
    args = parser.parse_args()
    if not re.fullmatch("[a-z][a-z0-9]{0,15}", args.slug):
        parser.error("Invalid app launcher slug")
    if (not args.name.strip() or args.name.startswith(".") or len(args.name) > 64
            or not args.name.isprintable() or any(c in args.name for c in "/:")):
        parser.error("Invalid application name")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.version) or args.build < 1:
        parser.error("Supply a three-part version and positive build number")
    if not args.identity.startswith("Developer ID Application: "):
        parser.error("Use a Developer ID Application signing identity")
    if args.icon.suffix.lower() != ".icns":
        parser.error("Supply a reviewed .icns file")
    helper = pathlib.Path(__file__).resolve().parent / "build" / "AllternitAppHelper"
    url = f"https://{args.slug}.allternitusercontent.com/"
    target = args.output / (args.name + ".app")
    bundle_id = "com.allternit.client." + args.slug
    print(f"{bundle_id} {args.version} ({args.build})\n{url}\n{helper}\n{target}\n{args.identity}")
    if not args.sign:
        return
    if not args.output.is_dir() or target.exists() or target.is_symlink():
        parser.error("Select an existing output directory with no matching client")
    if not helper.is_file() or helper.stat().st_mtime < pathlib.Path(__file__).with_name("AppHelper.swift").stat().st_mtime:
        parser.error("A current AppHelper build is required")
    subprocess.run(["/usr/bin/lipo", str(helper), "-verify_arch", "arm64", "x86_64"], check=True)
    with tempfile.TemporaryDirectory(dir=args.output) as folder:
        app = pathlib.Path(folder) / target.name
        contents = app / "Contents"
        (contents / "MacOS").mkdir(parents=True)
        (contents / "Resources").mkdir()
        shutil.copyfile(args.icon, contents / "Resources" / "AppIcon.icns")
        shutil.copy2(helper, contents / "MacOS" / helper.name)
        info = dict(CFBundleIdentifier=bundle_id, CFBundleName=args.name,
                    CFBundleDisplayName=args.name, CFBundleExecutable=helper.name,
                    CFBundlePackageType="APPL", CFBundleShortVersionString=args.version,
                    CFBundleVersion=str(args.build), CFBundleIconFile="AppIcon",
                    LSMinimumSystemVersion="12.0", NSHighResolutionCapable=True,
                    AllternitAppSlug=args.slug, AllternitAppURL=url, AllternitStandalone=True)
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        subprocess.run(["/usr/bin/codesign", "--options", "runtime", "--timestamp",
                        "--sign", args.identity, str(app)], check=True)
        subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--verbose=2", str(app)], check=True)
        app.rename(target)


if __name__ == "__main__":
    main()
