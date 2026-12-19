"""Stage an approved Mac client from the existing universal AppHelper.

Print the plan by default. Signing and Apple submission require separate flags.
"""
import argparse
import hashlib
import json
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
    parser.add_argument("--notarize-profile", help="Apple notarytool keychain profile. Prints a plan unless --submit is also present.")
    parser.add_argument("--submit", action="store_true", help="Submit this signed build to Apple and verify the stapled release")
    args = parser.parse_args()
    if args.submit and (not args.sign or not args.notarize_profile):
        parser.error("--submit requires --sign and --notarize-profile")
    if args.notarize_profile and args.notarize_profile.startswith("-"):
        parser.error("Invalid keychain profile")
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
    archive = args.output / f"{args.slug}-{args.version}-{args.build}.zip"
    checksum = archive.with_suffix(".zip.sha256")
    if args.notarize_profile:
        print(f"Apple notarization with keychain profile {args.notarize_profile}\n{archive}\n{checksum}")
    if not args.sign:
        return
    if not args.output.is_dir() or target.exists() or target.is_symlink():
        parser.error("Select an existing output directory with no matching client")
    if args.submit and any(p.exists() or p.is_symlink() for p in (archive, checksum)):
        parser.error("Choose an output folder without this archive or checksum")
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
        if args.submit:
            submission = pathlib.Path(folder) / "apple.zip"
            release = pathlib.Path(folder) / archive.name
            def package(destination):
                subprocess.run(["/usr/bin/ditto", "-c", "-k", "--keepParent", str(app), str(destination)], check=True)
            package(submission)
            result = subprocess.run(["/usr/bin/xcrun", "notarytool", "submit", str(submission),
                                     "--keychain-profile", args.notarize_profile, "--wait", "--output-format", "json"],
                                    check=True, text=True, stdout=subprocess.PIPE)
            receipt = json.loads(result.stdout)
            print(f"Apple submission {receipt.get('id')} {receipt.get('status')}")
            if receipt.get("status") != "Accepted":
                raise SystemExit("Apple did not accept the client. No distribution archive produced.")
            for action in ("staple", "validate"):
                subprocess.run(["/usr/bin/xcrun", "stapler", action, str(app)], check=True)
            subprocess.run(["/usr/sbin/spctl", "--assess", "--type", "execute", "--verbose", str(app)], check=True)
            package(release)
            digest = hashlib.sha256()
            with release.open("rb") as source:
                for chunk in iter(lambda: source.read(1048576), b""):
                    digest.update(chunk)
            with checksum.open("x", encoding="utf-8") as output:
                output.write(f"{digest.hexdigest()}  {archive.name}\n")
            release.rename(archive)
        app.rename(target)


if __name__ == "__main__":
    main()
