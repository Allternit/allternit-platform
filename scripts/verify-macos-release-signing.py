#!/usr/bin/env python3
"""Validate final apps before creating the receipt required by public publication."""
import hashlib
import json
from pathlib import Path
import plistlib
import subprocess

release = Path('surfaces/allternit-desktop/release')
version = json.loads(Path('surfaces/allternit-desktop/package.json').read_text())['version']
apps = []
for arch, directory in [('arm64', 'mac-arm64'), ('x64', 'mac')]:
    app = release / directory / 'Allternit Desktop.app'
    subprocess.run(['codesign', '--verify', '--deep', '--strict', str(app)], check=True)
    signature = subprocess.run(['codesign', '--display', '--verbose=4', str(app)], capture_output=True, text=True, check=True).stderr
    assert 'Authority=Developer ID Application:' in signature
    assert 'TeamIdentifier=MQ85968PQP' in signature.splitlines()
    subprocess.run(['xcrun', 'stapler', 'validate', str(app)], check=True)
    gatekeeper = subprocess.run(['spctl', '--assess', '--type', 'execute', '--verbose=2', str(app)], capture_output=True, text=True, check=True)
    assert 'Notarized Developer ID' in gatekeeper.stderr
    info = plistlib.loads((app/'Contents/Info.plist').read_bytes())
    assert info['CFBundleShortVersionString'] == version
    apps.append({'arch': arch, 'developerID': True, 'notarized': True, 'teamIdentifier': 'MQ85968PQP', 'minimumSystemVersion': info.get('LSMinimumSystemVersion')})
assets = {}
for file in sorted(release.glob('*.dmg')):
    digest = hashlib.sha256()
    with file.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024*1024), b''):
            digest.update(chunk)
    assets[file.name] = digest.hexdigest()
assert len(assets) == 2
receipt = {'version': version, 'apps': apps, 'dmgSha256': assets}
(release/'macos-signing.json').write_text(json.dumps(receipt, indent=2)+'\n')
print(json.dumps(receipt, indent=2))
