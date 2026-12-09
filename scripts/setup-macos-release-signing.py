#!/usr/bin/env python3
"""Import only the approved CI Developer ID and notary API key into an ephemeral runner."""
import base64
import os
from pathlib import Path
import secrets
import shlex
import subprocess


def run(stage, args):
    result = subprocess.run(args, capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(f'{stage} failed (exit {result.returncode}); credential output withheld')
    return result.stdout


def main():
    names = ['MACOS_DEVELOPER_ID_P12', 'MACOS_DEVELOPER_ID_PASSWORD', 'APPLE_NOTARY_API_KEY_P8', 'APPLE_API_KEY_ID', 'APPLE_API_ISSUER', 'APPLE_TEAM_ID', 'RUNNER_TEMP', 'GITHUB_ENV']
    missing = [name for name in names if not os.environ.get(name)]
    if missing:
        raise SystemExit('Missing required macOS production signing configuration: ' + ', '.join(missing))
    folder = Path(os.environ['RUNNER_TEMP']) / 'allternit-macos-signing'
    folder.mkdir(mode=0o700, exist_ok=True)
    certificate = folder / 'developer-id.p12'
    api_key = folder / 'notary-key.p8'
    certificate.write_bytes(base64.b64decode(os.environ['MACOS_DEVELOPER_ID_P12'], validate=True))
    api_key.write_bytes(base64.b64decode(os.environ['APPLE_NOTARY_API_KEY_P8'], validate=True))
    for file in (certificate, api_key):
        file.chmod(0o600)
    if b'PRIVATE KEY' not in api_key.read_bytes():
        raise SystemExit('Notary API key is not a PEM private key')
    keychain = folder / 'release.keychain-db'
    password = secrets.token_urlsafe(32)
    print('::add-mask::' + password)
    run('Create temporary signing keychain', ['security', 'create-keychain', '-p', password, str(keychain)])
    run('Configure temporary signing keychain', ['security', 'set-keychain-settings', '-lut', '21600', str(keychain)])
    run('Unlock temporary signing keychain', ['security', 'unlock-keychain', '-p', password, str(keychain)])
    run('Import Developer ID', ['security', 'import', str(certificate), '-k', str(keychain), '-P', os.environ['MACOS_DEVELOPER_ID_PASSWORD'], '-T', '/usr/bin/codesign', '-T', '/usr/bin/security'])
    run('Permit signing tools', ['security', 'set-key-partition-list', '-S', 'apple-tool:,apple:,codesign:', '-s', '-k', password, str(keychain)])
    previous = shlex.split(run('Read keychain search list', ['security', 'list-keychains', '-d', 'user']))
    run('Set temporary keychain search list', ['security', 'list-keychains', '-d', 'user', '-s', str(keychain), *previous])
    identities = run('Verify imported Developer ID', ['security', 'find-identity', '-v', '-p', 'codesigning', str(keychain)])
    expected = 'Developer ID Application: Joseph Cartlidge (' + os.environ['APPLE_TEAM_ID'] + ')'
    if expected not in identities:
        raise SystemExit('Imported identity does not match the approved Developer ID')
    with Path(os.environ['GITHUB_ENV']).open('a') as stream:
        stream.write(f'APPLE_API_KEY={api_key}\nCSC_KEYCHAIN={keychain}\n')
    certificate.unlink()
    print('Developer ID imported into temporary keychain; notary API key configured')


if __name__ == '__main__':
    main()
