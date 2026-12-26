#!/usr/bin/env node
/**
 * Pre-build guard for the Electron packaging pipeline.
 *
 * Fails fast when the resources that electron-builder copies into the
 * packaged app are missing. This catches the common failure mode where
 * `npm run dist` is invoked before `scripts/build-desktop.sh` has staged
 * the Rust API binary, gizzi-code brain, voice service, and platform static
 * export.
 */

const fs = require('fs');
const path = require('path');

const desktopDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(desktopDir, '..', '..');
const resourcesDir = path.join(desktopDir, 'resources');
const connectorCatalogDir = path.join(repoRoot, 'services', 'open-connector', 'catalog', 'apps');

function log(message) {
  process.stdout.write(`[verify-packaged-resources] ${message}\n`);
}

function errorAndExit(message) {
  process.stderr.write(`[verify-packaged-resources] ✗ ${message}\n`);
  process.exit(1);
}

const binaryName = process.platform === 'win32' ? 'allternit-api.exe' : 'allternit-api';
const localEngineName = process.platform === 'win32' ? 'allternit-local-engine.exe' : 'allternit-local-engine';
const gizziName = process.platform === 'win32' ? 'gizzi-code.exe' : 'gizzi-code';
const voiceName = process.platform === 'win32' ? 'allternit-voice-service.exe' : 'allternit-voice-service';
const ttsName = process.platform === 'win32' ? 'allternit-tts.exe' : 'allternit-tts';
const factoryName = process.platform === 'win32' ? 'allternit-factory.exe' : 'allternit-factory';
const hostHelperName = process.platform === 'win32' ? 'allternit-host-helper.exe' : 'allternit-host-helper';

const required = [
  {
    path: path.join(resourcesDir, 'bin', binaryName),
    label: 'Rust API binary (allternit-api)',
    buildStep: 'scripts/build-desktop.sh (or npm run stage:api-binary)',
  },
  {
    path: path.join(resourcesDir, 'bin', localEngineName),
    label: 'Local engine binary (allternit-local-engine)',
    buildStep: 'scripts/build-desktop.sh (or npm run stage:local-engine)',
  },
  {
    path: path.join(resourcesDir, 'bin', gizziName),
    label: 'Gizzi Code brain binary (gizzi-code)',
    buildStep: 'scripts/build-desktop.sh',
  },
  {
    path: path.join(resourcesDir, 'bin', voiceName),
    label: 'Voice service binary (allternit-voice-service, Rust + sherpa-onnx)',
    buildStep: 'scripts/build-desktop.sh',
  },
  {
    path: path.join(resourcesDir, 'bin', ttsName),
    label: 'TTS program (allternit-tts, GPL-3.0, started by the voice service)',
    buildStep: 'scripts/build-desktop.sh',
  },
  {
    path: path.join(resourcesDir, 'bin', factoryName),
    label: 'allternit-factory (the Allternit Factory engine and its pane engine: terminals, agent panes; Desktop runs it, gizzi finds it next to itself)',
    buildStep: 'npm run prepare:factory',
  },
  {
    // host_probe::elevation::bundled_helper() looks for it next to allternit-api;
    // without it /v1/host/elevation/setup answers 503 helper_missing.
    path: path.join(resourcesDir, 'bin', hostHelperName),
    label: 'allternit-host-helper (Computers console: the one root helper the setup sheet installs after an OS admin prompt; the runtime finds it next to allternit-api)',
    buildStep: 'npm run prepare:host-helper',
  },
  ...(process.platform === 'darwin' && process.env.ALLTERNIT_SKIP_APP_HELPER !== '1'
    ? [
        {
          // app-launchers.ts copies it into each installed app's own .app (own Dock tile).
          path: path.join(desktopDir, 'native', 'app-helper', 'build', 'AllternitAppHelper'),
          label: 'AllternitAppHelper (installed apps: one native Dock app per app, plan v3 lane 38)',
          buildStep: 'npm run prepare:app-helper',
        },
      ]
    : []),
  ...(process.platform === 'darwin'
    ? [
        {
          // dock-spot.ts runs it to find our Dock icon, where the pet stands.
          path: path.join(desktopDir, 'native', 'dock-spot', 'build', 'DockSpot'),
          label: 'DockSpot (finds our Dock icon for the desktop pet)',
          buildStep: 'npm run prepare:dock-spot',
        },
      ]
    : []),
  ...(process.platform === 'win32'
    ? []
    : [
        {
          path: path.join(resourcesDir, 'bin', 'allternit-files-mount'),
          label: 'allternit-files-mount (Files drive: gizzi files mount, FUSE on Linux / WebDAV on macOS, and uploads over 4 MiB; gizzi finds it next to itself)',
          buildStep: 'npm run prepare:files-mount',
        },
      ]),
  {
    path: path.join(resourcesDir, 'bin', process.platform === 'win32' ? 'system-one.exe' : 'system-one'),
    label: 'System One (S1) server binary',
    buildStep: 'npm run prepare:system-one',
  },
  {
    path: path.join(resourcesDir, 'laya', 'serve-laya.sh'),
    label: 'Laya install/serve scripts (S1 laya_bundled backend)',
    buildStep: 'npm run prepare:system-one',
  },
  {
    path: path.join(resourcesDir, 'laya', 'serve-embed.py'),
    label: 'Local embedding server (memory index)',
    buildStep: 'npm run prepare:system-one',
  },
  {
    path: path.join(resourcesDir, 'platform', 'index.html'),
    label: 'Platform static export',
    buildStep: 'npm run prepare:platform-static (or scripts/build-desktop.sh)',
  },
  {
    path: path.join(resourcesDir, 'platform', 'companion.html'),
    label: 'Desktop companion entry',
    buildStep: 'Build the allternit-ai workspace with its companion.html entry, then npm run prepare:platform-static',
  },
  {
    path: path.join(resourcesDir, 'computer-use', 'acu', 'launch.py'),
    label: 'ACU computer-use gateway (launch.py)',
    buildStep: 'npm run prepare:acu-gateway',
  },
  {
    path: path.join(resourcesDir, 'computer-use', 'driver', 'allternit_driver', '__main__.py'),
    label: 'Allternit Driver sidecar (allternit_driver)',
    buildStep: 'npm run prepare:allternit-driver',
  },
  {
    path: path.join(resourcesDir, 'decision-runtime', 'allternit_decisions', '__main__.py'),
    label: 'Decision Runtime scorer sidecar (allternit_decisions)',
    buildStep: 'npm run prepare:allternit-driver',
  },
  {
    path: path.join(resourcesDir, 'computer-use', 'driver', 'arc', 'arc_cua', 'driver.py'),
    label: 'Allternit Driver arc engine (forked arc-driver)',
    buildStep: 'npm run prepare:allternit-driver',
  },
  {
    path: path.join(repoRoot, 'surfaces', 'phone-remote', 'client', 'index.html'),
    label: 'phone-remote viewer (client/index.html)',
    buildStep: 'surfaces/phone-remote/client must ship in extraResources',
  },
  {
    // The screencapture fallback (used when Screen Recording is denied to sc_capture) resizes every frame with this
    // first-party helper; it was missing from the extraResources filter, so the packaged fallback sent full-resolution frames.
    path: path.join(repoRoot, 'surfaces', 'phone-remote', 'server', 'capture', 'resize_jpeg.swift'),
    label: 'phone-remote resize helper source (capture/resize_jpeg.swift)',
    buildStep: 'surfaces/allternit-desktop/package.json extraResources phone-remote/server filter must list capture/resize_jpeg.swift',
  },
  // NOTE: the compiled sc_capture helper is deliberately NOT hard-required
  // here — it is a gitignored runtime artifact (capture.mjs swiftc-builds it
  // on first launch) and no CI step produces it. Requiring it would red the
  // release workflow. extraResources ships the prebuilt binary when present.
];

let failed = false;

const allowMissingApi = process.env.ALLTERNIT_ALLOW_MISSING_API === '1';
const allowMissingLocalEngine = process.env.ALLTERNIT_ALLOW_MISSING_LOCAL_ENGINE === '1';

for (const item of required) {
  if (fs.existsSync(item.path)) {
    log(`✓ ${item.label}: ${item.path}`);
    continue;
  }
  const isApi = item.path.endsWith(binaryName);
  if (isApi && allowMissingApi) {
    process.stderr.write(
      `[verify-packaged-resources] ⚠ Missing ${item.label} (allowed by ALLTERNIT_ALLOW_MISSING_API=1)\n` +
      `    Expected at: ${item.path}\n` +
      `    Packaged app will fail closed at boot until a native CI/OS build stages this binary.\n`
    );
    continue;
  }
  const isLocalEngine = item.path.endsWith(localEngineName);
  if (isLocalEngine && allowMissingLocalEngine) {
    process.stderr.write(
      `[verify-packaged-resources] ⚠ Missing ${item.label} (allowed by ALLTERNIT_ALLOW_MISSING_LOCAL_ENGINE=1)\n` +
      `    Expected at: ${item.path}\n` +
      `    Model Lab telemetry will show "Unavailable" until a native CI/OS build stages this binary.\n`
    );
    continue;
  }
  failed = true;
  process.stderr.write(
    `[verify-packaged-resources] ✗ Missing ${item.label}\n` +
    `    Expected at: ${item.path}\n` +
    `    Build it with: ${item.buildStep}\n`
  );
}

// phone-remote's screencapture fallback needs its resize helper inside the app (the filter once left it out).
{
  const pkg = JSON.parse(fs.readFileSync(path.join(desktopDir, 'package.json'), 'utf8'));
  const pr = ((pkg.build && pkg.build.extraResources) || []).find((e) => e && e.to === 'phone-remote/server');
  // Source only: the tracked resize_jpeg binary is arm64; capture.mjs compiles the source into the user cache per machine.
  for (const need of ['capture/resize_jpeg.swift']) {
    if (pr && Array.isArray(pr.filter) && !pr.filter.includes(need)) {
      failed = true;
      process.stderr.write(`[verify-packaged-resources] ✗ phone-remote/server extraResources filter is missing ${need}\n`);
    } else log(`✓ phone-remote/server ships ${need}`);
  }
}

// A staged file only ships if an extraResources filter lets it through:
// resources/laya once filtered "*.sh" only, so serve-embed.py was staged,
// passed the check above, and was silently left out of the app.
{
  const pkg = JSON.parse(fs.readFileSync(path.join(desktopDir, 'package.json'), 'utf8'));
  const entries = (pkg.build && pkg.build.extraResources) || [];
  const globToRegex = (glob) =>
    new RegExp('^' + glob.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*\*\//g, '(?:.*/)?').replace(/\*/g, '[^/]*') + '$');
  for (const item of required) {
    const rel = path.relative(resourcesDir, item.path).split(path.sep).join('/');
    if (rel.startsWith('..') || !fs.existsSync(item.path)) continue;
    const entry = entries.find((e) => typeof e === 'object' && rel.startsWith(String(e.from).replace(/^resources\//, '')));
    if (!entry || !Array.isArray(entry.filter)) continue;
    const inside = rel.slice(String(entry.from).replace(/^resources\//, '').length);
    if (!entry.filter.some((f) => globToRegex(f).test(inside))) {
      failed = true;
      process.stderr.write(
        `[verify-packaged-resources] ✗ ${item.label} is staged but excluded from the app\n` +
        `    package.json build.extraResources "${entry.from}" filter ${JSON.stringify(entry.filter)} does not match "${inside}"\n`
      );
    }
  }
}

if (process.platform === 'darwin') {
  const hostArch = process.arch === 'arm64' ? 'arm64' : 'x64';
  const lumeArchs = process.env.ALLTERNIT_LUME_ARCHS
    ? process.env.ALLTERNIT_LUME_ARCHS.split(/[,\s]+/).filter(Boolean)
    : [hostArch];
  for (const arch of lumeArchs) {
    const launcher = path.join(resourcesDir, 'lume', arch, 'lume');
    const realBin = path.join(resourcesDir, 'lume', arch, 'lume.app', 'Contents', 'MacOS', 'lume');
    const launcherOk = fs.existsSync(launcher);
    let realOk = false;
    try {
      realOk = fs.existsSync(realBin) && fs.statSync(realBin).size > 1024 * 1024;
    } catch {
      realOk = false;
    }
    if (launcherOk && realOk) {
      log(`✓ Lume ${arch} (${fs.statSync(realBin).size} bytes) (${realBin})`);
    } else {
      failed = true;
      process.stderr.write(
        `[verify-packaged-resources] ✗ Missing Lume ${arch} (launcher + lume.app Mach-O)\n` +
        `    Expected launcher: ${launcher}\n` +
        `    Expected binary:   ${realBin} (>1MB)\n` +
        '    Build it with: npm run prepare:lume\n'
      );
    }
  }
}

// macOS Keychain addon: reads the Safe Storage password off the main thread so
// a Keychain prompt can't freeze the app. One universal file serves both the
// arm64 and x64 builds, and it only ships if the mac extraResources entry
// copies it to Contents/Resources/native/keychain/keychain.node.
if (process.platform === 'darwin') {
  const addonPath = path.join(desktopDir, 'native', 'keychain', 'build', 'keychain.node');
  const needArchs = ['arm64', 'x86_64'];
  let archs = [];
  if (fs.existsSync(addonPath)) {
    try {
      archs = require('child_process')
        .execFileSync('lipo', ['-archs', addonPath], { encoding: 'utf8' })
        .trim()
        .split(/\s+/);
    } catch {
      archs = [];
    }
  }
  if (!fs.existsSync(addonPath)) {
    failed = true;
    process.stderr.write(
      `[verify-packaged-resources] ✗ Missing macOS Keychain addon (keychain.node)\n` +
      `    Expected at: ${addonPath}\n` +
      '    Build it with: npm run prepare:keychain-addon\n'
    );
  } else if (!needArchs.every((a) => archs.includes(a))) {
    failed = true;
    process.stderr.write(
      `[verify-packaged-resources] ✗ Keychain addon has archs "${archs.join(' ')}", needs ${needArchs.join(' + ')}\n` +
      '    Rebuild it with: npm run prepare:keychain-addon\n'
    );
  } else {
    log(`✓ Keychain addon (${archs.join(' ')}) (${addonPath})`);
  }
  const pkg = JSON.parse(fs.readFileSync(path.join(desktopDir, 'package.json'), 'utf8'));
  const macEntries = (pkg.build && pkg.build.mac && pkg.build.mac.extraResources) || [];
  const shipped = macEntries.some(
    (e) => e && e.from === 'native/keychain/build/keychain.node' && e.to === 'native/keychain/keychain.node'
  );
  if (!shipped) {
    failed = true;
    process.stderr.write(
      '[verify-packaged-resources] ✗ package.json build.mac.extraResources does not ship native/keychain/build/keychain.node → native/keychain/keychain.node\n'
    );
  } else {
    log('✓ mac extraResources ships native/keychain/keychain.node');
  }
}

const catalogFiles = fs.existsSync(connectorCatalogDir)
  ? fs.readdirSync(connectorCatalogDir).filter((name) => name.endsWith('.json'))
  : [];
if (catalogFiles.length === 0) {
  failed = true;
  process.stderr.write(
    `[verify-packaged-resources] ✗ Missing connector sidecar catalog\n` +
    `    Expected JSON files in: ${connectorCatalogDir}\n` +
    `    Build it with: npm run prepare:connector-catalog\n`
  );
} else {
  log(`✓ Connector sidecar catalog: ${catalogFiles.length} providers (${connectorCatalogDir})`);
}

// The voice sidecar must be the Rust binary, not the PyInstaller-packaged
// Python tree that predates the voice-cleanup. Stale copies of the old
// bootloader can survive in resources/bin (copied from an old checkout) —
// it crashes at boot on older macOS (pyexpat built for a newer SDK) and
// Voice Mode silently dies.
function isPyInstallerBootloader(filePath) {
  // One-file PyInstaller bootchains embed these marker strings; the Rust
  // binary never does. Scan the first 64 MB — markers live in the early
  // LOAD segments.
  const handle = fs.openSync(filePath, 'r');
  try {
    const size = Math.min(fs.fstatSync(handle).size, 64 * 1024 * 1024);
    const buf = Buffer.alloc(size);
    fs.readSync(handle, buf, 0, size, 0);
    const text = buf.toString('latin1');
    return text.includes('_MEIPASS') || text.includes('pyi_rth') || text.includes('PyInstaller');
  } finally {
    fs.closeSync(handle);
  }
}

const voicePath = path.join(resourcesDir, 'bin', voiceName);
if (fs.existsSync(voicePath) && isPyInstallerBootloader(voicePath)) {
  failed = true;
  process.stderr.write(
    `[verify-packaged-resources] ✗ ${voicePath} is the PRE-CLEANUP PyInstaller voice binary, not the Rust voice-service.\n` +
    `    It crashes at boot (pyexpat SDK mismatch) and Voice Mode will not start.\n` +
    '    Rebuild it with: cargo build --release -p voice-service && cp target/release/voice-service ' +
    path.join('surfaces', 'allternit-desktop', 'resources', 'bin', voiceName) + '\n'
  );
} else if (fs.existsSync(voicePath)) {
  log(`✓ Voice service binary is not a PyInstaller bootloader (${voicePath})`);
}

// The connector sidecar ships as a single esbuild bundle — no src/ tree, no
// node_modules copy (that silently-empty copy is what crash-looped the
// sidecar before the bundle existed). The bundle must exist and carry the
// runtime markers prepare-connector-sidecar.cjs checks for.
const connectorBundlePath = path.join(
  resourcesDir, 'connector-sidecar', 'dist', 'server.mjs'
);
const connectorBundleMarkers = ['allternitAnnounce', 'connect server listening', 'node:sqlite'];
if (!fs.existsSync(connectorBundlePath)) {
  failed = true;
  process.stderr.write(
    `[verify-packaged-resources] ✗ Connector sidecar bundle missing\n` +
    `    Expected at: ${connectorBundlePath}\n` +
    '    Build it with: npm run prepare:connector-sidecar\n'
  );
} else {
  const bundleText = fs.readFileSync(connectorBundlePath, 'utf8');
  const missingMarkers = connectorBundleMarkers.filter((m) => !bundleText.includes(m));
  if (missingMarkers.length > 0) {
    failed = true;
    process.stderr.write(
      `[verify-packaged-resources] ✗ Connector sidecar bundle is missing runtime markers: ${missingMarkers.join(', ')}\n` +
      `    The bundle is stale or was built from the wrong entry point.\n` +
      '    Rebuild it with: npm run prepare:connector-sidecar\n'
    );
  } else {
    const mb = (fs.statSync(connectorBundlePath).size / 1024 / 1024).toFixed(1);
    log(`✓ Connector sidecar bundle (${mb} MB, markers ok) (${connectorBundlePath})`);
  }
}

// Desktop's own subscription gateway (prepare-subs-gateway.cjs): the entry,
// the adapters it loads, its migrations and Playwright must all be there.
const subsGatewayDir = path.join(resourcesDir, 'subs-gateway');
const subsGatewayRequired = [
  path.join('src', 'main.js'),
  'package.json',
  path.join('adapters', 'chatgpt-android-app', 'aai.js'),
  path.join('adapters', 'chatgpt-web', 'manifest.yaml'),
  path.join('migrations', '0001_init.sql'),
  path.join('node_modules', 'playwright-core', 'package.json'),
  ...(process.platform === 'darwin' ? [path.join('bin', 'ax-bridge')] : []),
];
const subsGatewayMissing = subsGatewayRequired.filter((rel) => !fs.existsSync(path.join(subsGatewayDir, rel)));
if (subsGatewayMissing.length > 0) {
  failed = true;
  process.stderr.write(
    `[verify-packaged-resources] ✗ Subscription gateway bundle incomplete: ${subsGatewayMissing.join(', ')}\n` +
    `    Expected under: ${subsGatewayDir}\n` +
    '    Build it with: npm run prepare:subs-gateway\n'
  );
} else {
  log(`✓ Subscription gateway bundle (${subsGatewayDir})`);
}

if (failed) {
  process.stderr.write(
    '\n[verify-packaged-resources] Packaged resources are incomplete. ' +
    'Run the full staging pipeline first:\n' +
    '    bash scripts/build-desktop.sh\n' +
    'Or, for local development packaging only, see npm run stage:api-binary.\n'
  );
  process.exit(1);
}

log('All packaged resources present.');
