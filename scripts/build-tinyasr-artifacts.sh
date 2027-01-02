#!/usr/bin/env bash
# Build TinyASR for the phones and the browser from services/voice/tinyasr-ffi.
# Used by CI (.github/workflows/tinyasr-artifacts.yml) and, until an app pins a published file, by the app builds on
# a Mac: Frameworks/fetch-tinyasr.sh (iOS), scripts/android-check.sh (Android), scripts/install-tinyasr-web.sh (web).
#
# usage: scripts/build-tinyasr-artifacts.sh [--out DIR] [--if-changed|--check] apple|android|wasm ...
#   apple    TinyAsr.xcframework.zip: a static TinyAsr.framework for iOS devices (arm64)
#            and simulators (arm64, x86_64). Needs macOS with Xcode.
#   android  tinyasr-ffi-<version>.aar: arm64-v8a and x86_64, minSdk 26, 16 KB pages.
#            Needs NDK 27.2.12479018 (the one :ondevice uses) and a JDK 17 or later.
#   wasm     tinyasr.wasm (simd128) and tinyasr-relaxed.wasm (plus relaxed-simd), both
#            single-threaded, with their loader tinyasr.mjs and NOTICES.txt (licences).
#            Needs Node 22 or later.
#   DIR      default: target/tinyasr-artifacts. Every file gets a <file>.sha256 beside it.
#   --if-changed  skip a part whose files in DIR were built from the sources as they are now
#   --check       build nothing; fail if a part's files in DIR are missing, damaged or from other sources
# env: ANDROID_NDK_HOME (default: the pinned NDK in $ANDROID_HOME), JAVA_HOME (default: javac on PATH), CARGO_TARGET_DIR
#
# The bytes depend on the machine (compiler host, Xcode), so a sha256 belongs to one build. Never pin the sha256 of a
# local build for a file served from runtime.allternit.com, or the other way round.
set -euo pipefail

NDK_VERSION=27.2.12479018
ANDROID_API=26
IOS_MIN=17.0

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CRATE="$ROOT/services/voice/tinyasr-ffi"
OUT="$ROOT/target/tinyasr-artifacts"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

die() { echo "build-tinyasr-artifacts: $*" >&2; exit 1; }
usage() { sed -n '/^# usage:/,/^# env:/s/^# \{0,1\}//p' "$0"; }

PARTS=()
MODE=build
while [ $# -gt 0 ]; do
  case "$1" in
    --out) [ $# -ge 2 ] || die "--out needs a folder"; OUT="$2"; shift ;;
    --if-changed|--check) MODE="${1#--}" ;;
    apple|android|wasm) PARTS+=("$1") ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; die "unknown argument: $1" ;;
  esac
  shift
done
[ ${#PARTS[@]} -gt 0 ] || { usage >&2; exit 1; }

cd "$ROOT" # rust-toolchain.toml and .cargo/config.toml are read from here
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$CRATE/Cargo.toml" | head -1)"

# One hash of everything the files are built from: paths and contents, so it is the same in every checkout.
SOURCES="$({
  find services/voice/tinyasr-ffi services/voice/vendor/tinyasr -type f ! -name .DS_Store
  printf '%s\n' Cargo.lock Cargo.toml rust-toolchain.toml .cargo/config.toml scripts/build-tinyasr-artifacts.sh
} | LC_ALL=C sort | tr '\n' '\0' | xargs -0 shasum -a 256 | shasum -a 256 | cut -d' ' -f1)"

files_of() { # PART
  case "$1" in
    apple) echo TinyAsr.xcframework.zip ;;
    android) echo "tinyasr-ffi-$VERSION.aar" ;;
    wasm) echo tinyasr.wasm tinyasr-relaxed.wasm tinyasr.mjs NOTICES.txt ;;
  esac
}

# DIR/.<part>.sources holds SOURCES of the build that wrote the part's files (a dot file: CI does not upload it).
is_current() { # PART
  local f
  [ "$(cat "$OUT/.$1.sources" 2>/dev/null)" = "$SOURCES" ] || return 1
  for f in $(files_of "$1"); do
    (cd "$OUT" && shasum -a 256 -c "$f.sha256") >/dev/null 2>&1 || return 1
  done
}

# .cargo/config.toml builds release for size and with panic = "abort". Recognition needs speed, and the library
# catches panics at its edge, which only works when they unwind (the `dist` feature refuses a build without it).
export CARGO_PROFILE_RELEASE_OPT_LEVEL=3
export CARGO_PROFILE_RELEASE_LTO=fat
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_PANIC=unwind
export CARGO_INCREMENTAL=0

# build TARGET CRATE_TYPE FEATURES [RUSTC_FLAG ...]
build() {
  local target="$1" kind="$2" features="$3" flags flag
  shift 3
  # no local paths in what we publish; \x1f separates, so folders with spaces work
  flags="--remap-path-prefix=$ROOT=."$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
  for flag in "$@"; do flags+=$'\x1f'"$flag"; done
  CARGO_ENCODED_RUSTFLAGS="$flags" CARGO_TARGET_DIR="$TARGET_DIR" cargo rustc --locked --release \
    -p tinyasr-ffi --lib --features "$features" --target "$target" --crate-type "$kind"
}

need_targets() {
  local installed t
  installed="$(rustup target list --installed)"
  for t in "$@"; do
    grep -qx "$t" <<<"$installed" || die "missing Rust target: run 'rustup target add $t' in $ROOT"
  done
}

# notices FILE TARGET FEATURES: the licence text that ships with a library. Fails unless it names every crate that
# is linked in, at its exact version, so a dependency update cannot ship without its notice.
notices() {
  local list="$CRATE/THIRD-PARTY-NOTICES.txt" license="$ROOT/services/voice/vendor/tinyasr/LICENSE" crates name version
  grep -q 'Permission is hereby granted' "$list" || die "missing or incomplete: $list"
  grep -q 'Apache License' "$license" || die "missing or incomplete: $license"
  crates="$(cargo tree --locked -p tinyasr-ffi --features "$3" --target "$2" -e normal,no-proc-macro \
    --prefix none --format '{p}')"
  grep -q '^tinyasr v' <<<"$crates" || die "cannot list the linked crates"
  while read -r name version _; do
    [ "$name" = tinyasr-ffi ] || grep -qF -- "- $name ${version#v}: " "$list" ||
      die "$name ${version#v} is linked in but has no notice in $list"
  done <<<"$crates"
  cat "$list" "$license" >"$1"
}

# The same bytes for the same inputs: fixed times, sorted names, no extra attributes.
zip_dir() { # DIR ZIP
  rm -f "$2"
  find "$1" -exec env TZ=UTC touch -h -t 202001010000 {} +
  (cd "$1" && find . -type f | LC_ALL=C sort | TZ=UTC zip -q -X "$2" -@)
}

publish() { # FILE ...: a sha256 beside each
  local f
  for f in "$@"; do
    (cd "$OUT" && shasum -a 256 "$f" | tee "$f.sha256")
  done
}

apple() {
  [ "$(uname)" = Darwin ] || die "apple needs macOS"
  need_targets aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
  export IPHONEOS_DEPLOYMENT_TARGET="$IOS_MIN"
  local t fw platform lib
  for t in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do build "$t" staticlib dist; done

  # Framework bundles, not a bare library with headers: Xcode copies bare headers into one shared folder, where a
  # second module.modulemap (libgit2.xcframework has one) is a build error.
  for platform in iPhoneOS iPhoneSimulator; do
    fw="$WORK/$platform/TinyAsr.framework"
    mkdir -p "$fw/Headers" "$fw/Modules"
    cp "$CRATE/include/tinyasr_ffi.h" "$fw/Headers/"
    cp "$ROOT/services/voice/vendor/tinyasr/LICENSE" "$fw/"
    printf 'framework module TinyAsr {\n  header "tinyasr_ffi.h"\n  export *\n}\n' >"$fw/Modules/module.modulemap"
    cat >"$fw/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>TinyAsr</string>
  <key>CFBundleIdentifier</key><string>com.allternit.tinyasr</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>TinyAsr</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$platform</string></array>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>MinimumOSVersion</key><string>$IOS_MIN</string>
</dict>
</plist>
PLIST
    plutil -lint -s "$fw/Info.plist"
  done
  lib=release/libtinyasr_ffi.a
  cp "$TARGET_DIR/aarch64-apple-ios/$lib" "$WORK/iPhoneOS/TinyAsr.framework/TinyAsr"
  lipo -create "$TARGET_DIR/aarch64-apple-ios-sim/$lib" "$TARGET_DIR/x86_64-apple-ios/$lib" \
    -output "$WORK/iPhoneSimulator/TinyAsr.framework/TinyAsr"

  mkdir "$WORK/xc"
  xcodebuild -create-xcframework -framework "$WORK/iPhoneOS/TinyAsr.framework" \
    -framework "$WORK/iPhoneSimulator/TinyAsr.framework" -output "$WORK/xc/TinyAsr.xcframework"

  # Link and run nothing: a C file that uses the module must compile and link for both platforms.
  printf '@import TinyAsr;\nint main(void) { char *o; return tasr_session_push(0, 0, 0, &o) + tasr_vad_step(0, 0, 512, 0); }\n' >"$WORK/use.m"
  xcrun --sdk iphoneos clang -fmodules -target "arm64-apple-ios$IOS_MIN" \
    -F "$WORK/iPhoneOS" -framework TinyAsr "$WORK/use.m" -o "$WORK/use-device"
  xcrun --sdk iphonesimulator clang -fmodules -target "arm64-apple-ios$IOS_MIN-simulator" \
    -F "$WORK/iPhoneSimulator" -framework TinyAsr "$WORK/use.m" -o "$WORK/use-sim"

  zip_dir "$WORK/xc" "$OUT/TinyAsr.xcframework.zip"
  publish TinyAsr.xcframework.zip
}

android() {
  need_targets aarch64-linux-android x86_64-linux-android
  [ -z "${JAVA_HOME:-}" ] || PATH="$JAVA_HOME/bin:$PATH"
  javac -version >/dev/null 2>&1 || die "android needs a JDK (17 or later) on PATH or in JAVA_HOME"
  local ndk="${ANDROID_NDK_HOME:-${ANDROID_HOME:-$HOME/Library/Android/sdk}/ndk/$NDK_VERSION}" bin aar="$WORK/aar" t abi so
  grep -qs "^Pkg.Revision = $NDK_VERSION\$" "$ndk/source.properties" ||
    die "NDK $NDK_VERSION not found at $ndk (sdkmanager --install 'ndk;$NDK_VERSION', or set ANDROID_NDK_HOME)"
  bin="$ndk/toolchains/llvm/prebuilt/$(uname | tr '[:upper:]' '[:lower:]')-x86_64/bin"
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/aarch64-linux-android$ANDROID_API-clang"
  export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$bin/x86_64-linux-android$ANDROID_API-clang"

  mkdir -p "$aar" "$WORK/classes"
  for t in aarch64-linux-android x86_64-linux-android; do
    case "$t" in aarch64*) abi=arm64-v8a ;; *) abi=x86_64 ;; esac
    # 16 KB pages: Google Play requires them, and NDK 27 does not default to them
    build "$t" cdylib dist,jni -Clink-arg=-Wl,-z,max-page-size=16384 -Clink-arg=-Wl,-soname,libtinyasr_ffi.so
    mkdir -p "$aar/jni/$abi"
    so="$aar/jni/$abi/libtinyasr_ffi.so"
    cp "$TARGET_DIR/$t/release/libtinyasr_ffi.so" "$so"
    # every native method of Native.java has its export, and the load segments are 16 KB aligned
    sed -n 's/^ *static native [^ ]* \([A-Za-z]*\)(.*/Java_com_allternit_tinyasr_Native_\1/p' \
      "$CRATE/android/java/com/allternit/tinyasr/Native.java" | sort >"$WORK/wanted"
    "$bin/llvm-nm" -D --defined-only "$so" | awk '{print $NF}' | grep '^Java_' | sort >"$WORK/exported"
    [ -s "$WORK/wanted" ] || die "no native methods found in Native.java"
    diff "$WORK/wanted" "$WORK/exported" || die "$abi: JNI exports do not match Native.java"
    "$bin/llvm-readelf" -lW "$so" | awk '$1 == "LOAD" { n++; if ($NF != "0x4000") bad = 1 } END { exit bad || !n }' ||
      die "$abi: not 16 KB aligned"
  done

  javac --release 17 -Xlint:all -Werror -d "$WORK/classes" "$CRATE"/android/java/com/allternit/tinyasr/*.java
  zip_dir "$WORK/classes" "$aar/classes.jar"
  cp "$CRATE/android/AndroidManifest.xml" "$CRATE/android/proguard.txt" "$aar/"
  : >"$aar/R.txt"
  # An asset under our own name: assets of libraries are merged into the app, and unlike META-INF/LICENSE no other
  # library has this path. The app can read it with AssetManager.
  mkdir -p "$aar/assets/licenses"
  for t in aarch64-linux-android x86_64-linux-android; do
    notices "$aar/assets/licenses/tinyasr-ffi.txt" "$t" dist,jni
  done
  zip_dir "$aar" "$OUT/tinyasr-ffi-$VERSION.aar"
  unzip -p "$OUT/tinyasr-ffi-$VERSION.aar" assets/licenses/tinyasr-ffi.txt |
    cmp - "$aar/assets/licenses/tinyasr-ffi.txt" || die "the AAR does not have its licence notices"
  publish "tinyasr-ffi-$VERSION.aar"
}

wasm() {
  need_targets wasm32-unknown-unknown
  command -v node >/dev/null || die "wasm needs Node, to check the files"
  local simd name
  for simd in +simd128 +simd128,+relaxed-simd; do
    case "$simd" in *relaxed*) name=tinyasr-relaxed.wasm ;; *) name=tinyasr.wasm ;; esac
    # this target has no unwinding at all
    CARGO_PROFILE_RELEASE_PANIC=abort build wasm32-unknown-unknown cdylib dist "-Ctarget-feature=$simd"
    cp "$TARGET_DIR/wasm32-unknown-unknown/release/tinyasr_ffi.wasm" "$OUT/$name"
    node "$CRATE/web/smoke.mjs" "$OUT/$name"
  done
  # the two must not be the same build
  ! cmp -s "$OUT/tinyasr.wasm" "$OUT/tinyasr-relaxed.wasm" || die "both wasm files are identical"
  cp "$CRATE/web/tinyasr.mjs" "$OUT/"
  grep -q 'NOTICES.txt' "$OUT/tinyasr.mjs" || die "tinyasr.mjs does not name its licence notices"
  notices "$OUT/NOTICES.txt" wasm32-unknown-unknown dist
  publish tinyasr.wasm tinyasr-relaxed.wasm tinyasr.mjs NOTICES.txt
}

for part in "${PARTS[@]}"; do
  if [ "$MODE" != build ] && is_current "$part"; then
    echo "== $part: $OUT already has the files built from these sources (${SOURCES:0:12})"
    continue
  fi
  [ "$MODE" != check ] || die "$OUT has no $part files built from these sources; run: $ROOT/scripts/build-tinyasr-artifacts.sh $part"
  echo "== $part: building from these sources (${SOURCES:0:12})"
  rm -f "$OUT/.$part.sources"
  "$part"
  echo "$SOURCES" >"$OUT/.$part.sources"
done
