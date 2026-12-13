#!/usr/bin/env node
/**
 * Builds the Windows device host (native/device-win, native-mac step 17) into
 * resources/device-win/ for electron-builder's win extraResources:
 *
 *   resources/device-win/AllternitDeviceHost.exe    self-contained single file
 *   resources/device-win/AllternitDeviceHost.msix   sparse identity package (signed builds only)
 *
 * Windows only; a no-op on macOS and Linux.
 *
 * Publisher: the sparse package's Publisher, the exe's embedded <msix publisher>
 * and the signing certificate subject MUST be the same string. It comes from
 * WIN_DEVICE_PUBLISHER, else "CN=" + build.win.signtoolOptions.publisherName in
 * package.json. That default is UNVERIFIED against the real certificate (Gate
 * G-W: Windows builds ship unsigned until the certificate exists).
 *
 * Signing: when WIN_CSC_LINK (a .pfx path or base64, as electron-builder takes
 * it) is set, the .msix is packed with makeappx and signed with signtool. With
 * no certificate the .msix is left out: Windows refuses an unsigned package, and
 * Desktop then reports every capability as needs_setup.
 */
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..');
const SRC = path.join(ROOT, 'native', 'device-win');
const OUT = path.join(ROOT, 'resources', 'device-win');

if (process.platform !== 'win32') {
  console.log('[device-win] not Windows: skipped');
  process.exit(0);
}

function publisher() {
  if (process.env.WIN_DEVICE_PUBLISHER) return process.env.WIN_DEVICE_PUBLISHER;
  const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
  const name = pkg.build?.win?.signtoolOptions?.publisherName;
  if (!name) throw new Error('[device-win] no WIN_DEVICE_PUBLISHER and no build.win.signtoolOptions.publisherName');
  return `CN=${name}`;
}

const xmlAttr = (s) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');

/** Latest Windows SDK tool (makeappx.exe / signtool.exe), x64. */
function sdkTool(name) {
  const base = path.join(process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)', 'Windows Kits', '10', 'bin');
  const versions = fs.existsSync(base) ? fs.readdirSync(base).filter((v) => /^10\./.test(v)).sort().reverse() : [];
  for (const v of versions) {
    const p = path.join(base, v, 'x64', name);
    if (fs.existsSync(p)) return p;
  }
  throw new Error(`[device-win] ${name} not found under ${base}`);
}

function certFile() {
  const link = process.env.WIN_CSC_LINK || '';
  if (!link) return null;
  if (fs.existsSync(link)) return link;
  const file = path.join(os.tmpdir(), `allternit-device-win-${process.pid}.pfx`);
  fs.writeFileSync(file, Buffer.from(link, 'base64'));
  return file;
}

const pub = publisher();
const stage = fs.mkdtempSync(path.join(os.tmpdir(), 'allternit-device-win-'));
try {
  // 1. The exe, with the embedded manifest naming the publisher.
  const manifest = path.join(stage, 'app.manifest');
  fs.writeFileSync(manifest, fs.readFileSync(path.join(SRC, 'app.manifest'), 'utf8').replace(/publisher="[^"]*"/, `publisher="${xmlAttr(pub)}"`));
  fs.rmSync(OUT, { recursive: true, force: true });
  fs.mkdirSync(OUT, { recursive: true });
  execFileSync('dotnet', ['publish', path.join(SRC, 'AllternitDeviceHost.csproj'), '-c', 'Release', '-r', 'win-x64', '--self-contained', 'true', `-p:ApplicationManifest=${manifest}`, '-o', OUT], { stdio: 'inherit' });
  if (!fs.existsSync(path.join(OUT, 'AllternitDeviceHost.exe'))) throw new Error('[device-win] AllternitDeviceHost.exe was not produced');
  for (const f of fs.readdirSync(OUT)) if (f.endsWith('.pdb')) fs.rmSync(path.join(OUT, f));

  // 2. The sparse package, signed, when a certificate is available.
  const cert = certFile();
  if (!cert) {
    console.log('[device-win] no WIN_CSC_LINK: sparse package not built (unsigned build; capabilities will report needs_setup)');
  } else {
    const pkgDir = path.join(stage, 'package');
    fs.cpSync(path.join(SRC, 'package'), pkgDir, { recursive: true });
    const appx = path.join(pkgDir, 'AppxManifest.xml');
    fs.writeFileSync(appx, fs.readFileSync(appx, 'utf8').replace(/(<Identity [^>]*Publisher=")[^"]*"/, `$1${xmlAttr(pub)}"`));
    const msix = path.join(OUT, 'AllternitDeviceHost.msix');
    execFileSync(sdkTool('makeappx.exe'), ['pack', '/d', pkgDir, '/p', msix, '/nv', '/o'], { stdio: 'inherit' });
    const args = ['sign', '/fd', 'SHA256', '/f', cert];
    if (process.env.WIN_CSC_KEY_PASSWORD) args.push('/p', process.env.WIN_CSC_KEY_PASSWORD);
    execFileSync(sdkTool('signtool.exe'), [...args, msix], { stdio: 'inherit' });
    if (cert !== process.env.WIN_CSC_LINK) fs.rmSync(cert, { force: true });
  }
  console.log(`[device-win] built into ${OUT} (publisher ${pub})`);
} finally {
  fs.rmSync(stage, { recursive: true, force: true });
}
