#!/bin/sh
# AllternitOS provenance tooling (plan step 31). POSIX sh + openssl (3.x), jq, sha256sum, cargo.
#
#   provenance.sh keygen KEYDIR
#       TEST keys, fresh: Ed25519 update-signing key + Secure Boot PK/KEK/db (RSA-2048 certs).
#       Private files stay in KEYDIR (never committed, never uploaded); KEYDIR/public/ holds
#       the public halves (certs, update-pub.pem, update-pub.key = raw 32 bytes).
#   provenance.sh sbom OUT.json --os-dir DIR --bin-dir DIR [--target vm|pc] [--kconfig F] [--llama F] [--model F] [--firmware DIR]
#                      [--userland-lock F] [--desktop-pin F] [--gizzi-pin F]
#       SPDX 2.3 JSON: kernel (version, tarball sha256, config hash), llama.cpp tag + commit,
#       the GGUF sha256, each Rust binary (sha256) with its resolved crates from Cargo.lock
#       (`cargo tree` per binary, so only crates that binary links).
#       --target pc hashes x86_64-pc.config. --firmware DIR (os/image/firmware/fetch.sh output)
#       adds the linux-firmware tag + tarball sha256 and one package per group (iwlwifi, mt7921,
#       r8169, i915, amdgpu): checksum = sha256 of the group's sorted "sha256 path" lines, the
#       file count in the comment, and the licence as a LicenseRef with its text and sha256 in
#       hasExtractedLicensingInfos.
#       Step 121 (mkimage --desktop): --userland-lock (os/userland/resolve.sh packages.lock) adds
#       a debian-userland package (snapshot, checksum = the lock file) containing one package per
#       lock row (.deb sha256, deb purl, source package, state ok|pruned|replaced; libudev-zero
#       is the upstream tarball). --desktop-pin / --gizzi-pin (os/desktop/DESKTOP, GIZZI) add the
#       released Desktop .deb and the gizzi-code tarball by version, URL and sha256.
#   provenance.sh manifest OUTDIR KEY.pem VERSION UKI SBOM  A-VERITY A-SHA A-BYTES  B-VERITY B-SHA B-BYTES
#       manifest-a.json/.sig and manifest-b.json/.sig. VERITY is root:salt:blocks. The JSON is
#       compact with sorted keys; the Ed25519 signature (raw, 64 bytes) covers those exact bytes.
#   provenance.sh verify PUB.pem MANIFEST.json SIG
#       exit 0 when the signature is good.
#
#   provenance.sh retarget SRC.json KEY.pem OUTPREFIX SHA BYTES
#       CI only: a validly signed copy of a manifest that describes a different image
#       (OUTPREFIX.json/.sig), for the bad-update negative case.
#   provenance.sh enroll VARS_IN VARS_OUT KEYDIR
#       OVMF vars with PK/KEK/db enrolled from the TEST certs and Secure Boot on (virt-fw-vars).
#
#   provenance.sh import-keys KEYDIR | wipe-keys KEYDIR
#       Release (step 150, os-release.yml): production keys from OS_* environment variables
#       into KEYDIR (0600, nothing printed), and shred them afterwards.
#   provenance.sh newer CHANNEL VERSION LATEST_URL
#       exit 0 only when VERSION is greater than the channel's current latest.json version.
#   provenance.sh channel IMGDIR OUTDIR VERSION ASSET_BASE
#       zstd parts (< 2 GiB) of both slots, copied signed manifests, latest.json.
#   provenance.sh attest OUTDIR CHANNEL VERSION
#       SHA256SUMS and provenance.json (commit, workflow run).
#
# Only import-keys reads secrets from the environment. Otherwise nothing here reads a secret. Keys come from keygen, which
# CI runs fresh in every run. Release keys are GitHub environment secrets (import-keys).
set -eu

die() { echo "provenance: $*" >&2; exit 1; }
say() { echo "provenance: $*"; }
sha() { sha256sum "$1" | cut -d' ' -f1; }

cmd=${1:-}; [ $# -gt 0 ] && shift

case "$cmd" in
keygen)
  KD=${1:?keygen KEYDIR}
  umask 077
  mkdir -p "$KD/public"
  openssl genpkey -algorithm ED25519 -out "$KD/update-sign.pem" 2>/dev/null
  openssl pkey -in "$KD/update-sign.pem" -pubout -out "$KD/public/update-pub.pem"
  # Raw public key: the last 32 bytes of the 44-byte SubjectPublicKeyInfo DER.
  openssl pkey -in "$KD/update-sign.pem" -pubout -outform DER | tail -c 32 > "$KD/public/update-pub.key"
  [ "$(wc -c < "$KD/public/update-pub.key")" -eq 32 ] || die "raw public key is not 32 bytes"
  for n in PK KEK db; do
    openssl req -new -x509 -newkey rsa:2048 -nodes -sha256 -days 3650 \
      -keyout "$KD/$n.key" -out "$KD/public/$n.crt" \
      -subj "/CN=Allternit TEST $n - do not trust/O=Allternit TEST KEYS" 2>/dev/null
  done
  cat /proc/sys/kernel/random/uuid > "$KD/owner.guid" 2>/dev/null || uuidgen > "$KD/owner.guid"
  cp "$KD/owner.guid" "$KD/public/owner.guid"
  printf 'TEST keys made for one build. They protect nothing and must never be trusted by real hardware.\n' > "$KD/public/TEST-KEYS.txt"
  say "TEST keys in $KD (private halves stay there; public halves in $KD/public)"
  ;;

sbom)
  OUTF=${1:?sbom OUT.json}; shift
  OS_DIR=""; BIN_DIR=""; KCONF=""; LLAMA=""; MODEL=""; ITARGET=vm; FWDIR=""; ULOCK=""; DPIN=""; GPIN=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --os-dir) OS_DIR=$2; shift 2 ;; --bin-dir) BIN_DIR=$2; shift 2 ;;
      --userland-lock) ULOCK=$2; shift 2 ;; --desktop-pin) DPIN=$2; shift 2 ;; --gizzi-pin) GPIN=$2; shift 2 ;;
      --target) ITARGET=$2; shift 2 ;; --firmware) FWDIR=$2; shift 2 ;;
      --kconfig) KCONF=$2; shift 2 ;; --llama) LLAMA=$2; shift 2 ;; --model) MODEL=$2; shift 2 ;;
      *) die "sbom: unknown flag $1" ;;
    esac
  done
  if [ -z "$OS_DIR" ] || [ -z "$BIN_DIR" ]; then
    die "sbom needs --os-dir and --bin-dir"
  fi
  SDE=${SOURCE_DATE_EPOCH:-0}
  CREATED=$(date -u -d "@$SDE" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -r "$SDE" +%Y-%m-%dT%H:%M:%SZ)
  COMMIT=$(git -C "$OS_DIR" rev-parse HEAD 2>/dev/null || echo unknown)
  TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
  : > "$TMP/pkgs"; : > "$TMP/rels"
  # pkg ID NAME VERSION SHA256|- PURL|- COMMENT  -> one SPDX package per line
  pkg() {
    jq -nc --arg id "$1" --arg name "$2" --arg ver "$3" --arg sum "$4" --arg purl "$5" --arg c "$6" '
      {SPDXID:$id, name:$name, versionInfo:$ver, downloadLocation:"NOASSERTION", filesAnalyzed:false,
       licenseConcluded:"NOASSERTION", licenseDeclared:"NOASSERTION", copyrightText:"NOASSERTION"}
      + (if $sum != "-" then {checksums:[{algorithm:"SHA256", checksumValue:$sum}]} else {} end)
      + (if $purl != "-" then {externalRefs:[{referenceCategory:"PACKAGE-MANAGER", referenceType:"purl", referenceLocator:$purl}]} else {} end)
      + (if $c != "" then {comment:$c} else {} end)' >> "$TMP/pkgs"
  }
  rel() { jq -nc --arg a "$1" --arg t "$2" --arg b "$3" '{spdxElementId:$a, relationshipType:$t, relatedSpdxElement:$b}' >> "$TMP/rels"; }

  # shellcheck source=/dev/null  # OS_DIR is supplied by the image builder.
  . "$OS_DIR/image/kernel/VERSION"
  KCFG_SHA=$(sha "$OS_DIR/image/kernel/x86_64-$ITARGET.config")
  KC="config fragment sha256 $KCFG_SHA"
  [ -z "$KCONF" ] || [ ! -f "$KCONF" ] || KC="$KC; final .config sha256 $(sha "$KCONF")"
  pkg SPDXRef-kernel linux-kernel "$KERNEL_VERSION" "$KERNEL_SHA256" "-" "kernel.org tarball sha256; $KC"
  rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-kernel

  : > "$TMP/lics"
  if [ -n "$FWDIR" ]; then
    if ! [ -f "$FWDIR/firmware.list" ] || ! [ -f "$FWDIR/groups.tsv" ]; then
      die "sbom: $FWDIR has no firmware.list / groups.tsv"
    fi
    # shellcheck source=/dev/null  # OS_DIR is supplied by the image builder.
    ( . "$OS_DIR/image/firmware/LINUX_FIRMWARE"
      pkg SPDXRef-linux-firmware linux-firmware "$FW_TAG" "$FW_SHA256" "-" "kernel.org tarball $FW_URL; only the blobs of the groups below are in the image, xz-compressed, byte-identical to this tag before compression" )
    rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-linux-firmware
    while IFS="$(printf '\t')" read -r grp lic licsha cnt bytes; do
      gsum=$(awk -v g="$grp" '$3 == g {print $1 "  " $2}' "$FWDIR/firmware.list" | sha256sum | cut -d' ' -f1)
      lid="LicenseRef-linux-firmware-$grp"
      # shellcheck source=/dev/null  # OS_DIR is supplied by the image builder.
      pkg "SPDXRef-firmware-$grp" "linux-firmware-$grp" "$(. "$OS_DIR/image/firmware/LINUX_FIRMWARE"; echo "$FW_TAG")" "$gsum" "-" "$cnt blobs, $bytes bytes xz-compressed; checksum is sha256 of the sorted 'sha256  path' list; licence file $lic (sha256 $licsha)"
      # licence on the package: declared and concluded are the vendor's redistributable terms
      jq -c --arg id "SPDXRef-firmware-$grp" --arg l "$lid" \
        'if .SPDXID == $id then .licenseDeclared = $l | .licenseConcluded = $l else . end' "$TMP/pkgs" > "$TMP/pkgs.new" && mv "$TMP/pkgs.new" "$TMP/pkgs"
      jq -nc --arg id "$lid" --arg name "$lic" --rawfile text "$FWDIR/licenses/$grp.$lic" \
        '{licenseId:$id, name:$name, extractedText:$text}' >> "$TMP/lics"
      rel SPDXRef-linux-firmware CONTAINS "SPDXRef-firmware-$grp"
    done < "$FWDIR/groups.tsv"
  fi

  # shellcheck source=/dev/null  # OS_DIR is supplied by the image builder.
  . "$OS_DIR/model/LLAMA"
  LSUM="-"; [ -z "$LLAMA" ] || [ ! -f "$LLAMA" ] || LSUM=$(sha "$LLAMA")
  pkg SPDXRef-llama-cpp llama.cpp "$LLAMA_TAG" "$LSUM" "pkg:github/ggml-org/llama.cpp@$LLAMA_TAG" "commit $LLAMA_COMMIT; static llama-server build (checksum is the built binary)"
  rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-llama-cpp

  if [ -n "$MODEL" ]; then
    # shellcheck source=/dev/null  # OS_DIR is supplied by the image builder.
    . "$OS_DIR/model/MODEL"
    pkg SPDXRef-model-gguf "$(basename "$MODEL_URL")" "-" "$(sha "$MODEL")" "-" "GGUF model, url $MODEL_URL"
    rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-model-gguf
  fi

  # Step 121: userland lock rows and the Desktop / gizzi-code pins (pin files are KEY=VALUE, not sourced).
  pin_kv() { sed -n "s/^$2=//p" "$1" | head -n1; }
  # purl versions: percent-encode the characters purl reserves (epoch ':', '+', '/', '~').
  purl_ver() { printf '%s' "$1" | sed -e 's/%/%25/g' -e 's/:/%3A/g' -e 's/+/%2B/g' -e 's|/|%2F|g' -e 's/~/%7E/g'; }
  if [ -n "$ULOCK" ]; then
    [ -s "$ULOCK" ] || die "sbom: no userland lock at $ULOCK"
    USNAP=$(pin_kv "$OS_DIR/userland/PACKAGES" SNAPSHOT); USUITE=$(pin_kv "$OS_DIR/userland/PACKAGES" SUITE)
    pkg SPDXRef-userland debian-userland "$USUITE-$USNAP" "$(sha "$ULOCK")" "-" \
      "Debian $USUITE binaries from snapshot.debian.org/archive/debian/$USNAP (mmdebstrap --variant=extract); checksum is packages.lock; copyright files in /usr/share/licenses/<package>"
    rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-userland
    TAB=$(printf '\t')
    while IFS="$TAB" read -r un uv us udsha ust; do
      [ -n "$un" ] || continue
      DEBID="SPDXRef-deb-$(printf '%s-%s' "$un" "$uv" | tr -c 'A-Za-z0-9.-' '-')"
      if [ "$un" = libudev-zero ]; then
        pkg "$DEBID" "$un" "$uv" "$udsha" "pkg:github/illiliti/libudev-zero@$(purl_ver "$uv")" "upstream tag tarball sha256; built in CI, replaces libudev1's library"
      else
        case "$ust" in
          pruned) UC="source $us; .deb sha256; pruned: its files are removed from the image" ;;
          replaced) UC="source $us; .deb sha256; replaced: its library is swapped for libudev-zero" ;;
          *) UC="source $us; .deb sha256" ;;
        esac
        pkg "$DEBID" "$un" "$uv" "$udsha" "pkg:deb/debian/$un@$(purl_ver "$uv")?arch=amd64" "$UC"
      fi
      rel SPDXRef-userland CONTAINS "$DEBID"
    done < "$ULOCK"
  fi
  if [ -n "$DPIN" ]; then
    [ -f "$DPIN" ] || die "sbom: no Desktop pin at $DPIN"
    DV=$(pin_kv "$DPIN" VERSION)
    pkg SPDXRef-allternit-desktop allternit-desktop "$DV" "$(pin_kv "$DPIN" SHA256)" "pkg:github/Allternit/desktop@$(purl_ver "$DV")" \
      "release asset $(pin_kv "$DPIN" URL) ($(pin_kv "$DPIN" SIZE) bytes), unpacked under /$(pin_kv "$DPIN" INSTALL_DIR); carries the allternit-ai bundle (commit in resources/build-info.json when the release has one) and allternit-api"
    rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-allternit-desktop
  fi
  if [ -n "$GPIN" ]; then
    [ -f "$GPIN" ] || die "sbom: no gizzi-code pin at $GPIN"
    GV=$(pin_kv "$GPIN" VERSION)
    pkg SPDXRef-gizzi-code gizzi-code "$GV" "$(pin_kv "$GPIN" SHA256)" "pkg:github/Allternit/allternit-platform@$(purl_ver "gizzi-code/$GV")" \
      "release asset $(pin_kv "$GPIN" URL) ($(pin_kv "$GPIN" SIZE) bytes), unpacked under /opt/gizzi-code"
    rel SPDXRef-DOCUMENT DESCRIBES SPDXRef-gizzi-code
  fi

  # Rust binaries and the crates each one links, resolved by cargo (Cargo.lock) for the musl target.
  for m in init authority shell update; do
    pname=$(sed -n 's/^name = "\(.*\)"$/\1/p' "$OS_DIR/$m/Cargo.toml" | head -1)
    bname=$(awk '/^\[\[bin\]\]/{b=1;next} b&&/^name = /{gsub(/"/,"",$3);print $3;exit}' "$OS_DIR/$m/Cargo.toml")
    [ -f "$BIN_DIR/$bname" ] || die "sbom: no binary $BIN_DIR/$bname"
    BID="SPDXRef-bin-$bname"
    pkg "$BID" "$bname" "0.1.0" "$(sha "$BIN_DIR/$bname")" "-" "Rust binary from crate $pname, git $COMMIT"
    rel SPDXRef-DOCUMENT DESCRIBES "$BID"
    cargo tree --manifest-path "$OS_DIR/Cargo.toml" -p "$pname" --target x86_64-unknown-linux-musl \
      -e normal --prefix none --locked 2>/dev/null \
      | sed -n 's/^\([A-Za-z0-9_.-][A-Za-z0-9_.-]*\) v\([0-9][^ ]*\).*/\1 \2/p' | sort -u > "$TMP/crates-$bname" \
      || true
    [ -s "$TMP/crates-$bname" ] || cargo tree --manifest-path "$OS_DIR/Cargo.toml" -p "$pname" -e normal --prefix none 2>/dev/null \
      | sed -n 's/^\([A-Za-z0-9_.-][A-Za-z0-9_.-]*\) v\([0-9][^ ]*\).*/\1 \2/p' | sort -u > "$TMP/crates-$bname"
    [ -s "$TMP/crates-$bname" ] || die "sbom: cargo tree gave no crates for $pname"
    while read -r cn cv; do
      [ "$cn" != "$pname" ] || continue
      CSUM=$(awk -v n="$cn" -v v="$cv" '
        /^\[\[package\]\]/{nm="";vr="";ck=""} /^name = /{gsub(/"/,"",$3);nm=$3} /^version = /{gsub(/"/,"",$3);vr=$3}
        /^checksum = /{gsub(/"/,"",$3);ck=$3; if(nm==n&&vr==v){print ck;exit}}' "$OS_DIR/Cargo.lock" 2>/dev/null || true)
      CID="SPDXRef-crate-$(printf '%s-%s' "$cn" "$cv" | tr -c 'A-Za-z0-9.-' '-')"
      grep -q "\"SPDXID\":\"$CID\"" "$TMP/pkgs" || pkg "$CID" "$cn" "$cv" "${CSUM:--}" "pkg:cargo/$cn@$cv" "crates.io checksum from Cargo.lock"
      rel "$BID" DEPENDS_ON "$CID"
    done < "$TMP/crates-$bname"
  done

  jq -n --slurpfile pk "$TMP/pkgs" --slurpfile rl "$TMP/rels" --slurpfile li "$TMP/lics" --arg created "$CREATED" --arg commit "$COMMIT" '
    {spdxVersion:"SPDX-2.3", dataLicense:"CC0-1.0", SPDXID:"SPDXRef-DOCUMENT",
     name:("allternit-os-" + $commit), documentNamespace:("https://allternit.com/spdx/os/" + $commit),
     creationInfo:{created:$created, creators:["Tool: allternit-os-provenance"]},
     packages:$pk, relationships:$rl}
    + (if ($li | length) > 0 then {hasExtractedLicensingInfos:$li} else {} end)' | jq -S . > "$OUTF"
  say "SBOM $OUTF: $(jq '.packages|length' "$OUTF") packages, sha256 $(sha "$OUTF")"
  ;;

manifest)
  OUTD=${1:?manifest OUTDIR}; KEY=${2:?key}; VER=${3:?version}; UKI=${4:?uki}; SBOM=${5:?sbom}
  [ $# -ge 11 ] || die "manifest needs both slots: VERITY SHA BYTES x2"
  shift 5
  [ -f "$KEY" ] || die "no signing key at $KEY"
  mkdir -p "$OUTD"
  USHA=$(sha "$UKI"); SSHA=$(sha "$SBOM")
  for n in a b; do
    VERITY=$1; ISHA=$2; IBYTES=$3; shift 3
    root=${VERITY%%:*}; rest=${VERITY#*:}; salt=${rest%%:*}; blocks=${rest#*:}
    jq -nSc --arg v "$VER" --arg slot "$n" --arg isha "$ISHA" --argjson ib "$IBYTES" --arg root "$root" \
      --arg salt "$salt" --argjson blocks "$blocks" --arg usha "$USHA" --arg ssha "$SSHA" \
      '{schema:1, version:$v, slot:$slot, image_sha256:$isha, image_bytes:$ib, verity_root:$root,
        verity_salt:$salt, data_blocks:$blocks, uki_sha256:$usha, sbom_sha256:$ssha}' \
      | tr -d '\n' > "$OUTD/manifest-$n.json"
    openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$OUTD/manifest-$n.json" -out "$OUTD/manifest-$n.sig"
    [ "$(wc -c < "$OUTD/manifest-$n.sig")" -eq 64 ] || die "signature is not 64 bytes"
  done
  say "signed manifests in $OUTD (version $VER, uki $USHA, sbom $SSHA)"
  ;;

verify)
  PUB=${1:?PUB.pem}; MAN=${2:?manifest}; SIG=${3:?sig}
  openssl pkeyutl -verify -pubin -inkey "$PUB" -rawin -in "$MAN" -sigfile "$SIG" >/dev/null \
    || die "BAD signature on $MAN"
  say "signature ok: $MAN"
  ;;

retarget)
  SRC=${1:?SRC.json}; KEY=${2:?key}; PFX=${3:?outprefix}; ISHA=${4:?sha}; IBYTES=${5:?bytes}
  jq -Sc --arg s "$ISHA" --argjson b "$IBYTES" '.image_sha256=$s | .image_bytes=$b' "$SRC" | tr -d '\n' > "$PFX.json"
  openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$PFX.json" -out "$PFX.sig"
  say "re-signed $PFX.json for sha256 $ISHA"
  ;;

enroll)
  VIN=${1:?VARS_IN}; VOUT=${2:?VARS_OUT}; KD=${3:?KEYDIR}
  command -v virt-fw-vars >/dev/null 2>&1 || die "virt-fw-vars not found (pip install virt-firmware)"
  G=$(cat "$KD/owner.guid")
  virt-fw-vars --input "$VIN" --output "$VOUT" \
    --set-pk "$G" "$KD/public/PK.crt" --add-kek "$G" "$KD/public/KEK.crt" --add-db "$G" "$KD/public/db.crt" \
    --secure-boot
  say "enrolled TEST PK/KEK/db into $VOUT (Secure Boot on)"
  ;;

import-keys)
  # Release keys from the environment (GitHub environment secrets) into KEYDIR, files 0600, in
  # the layout keygen makes. Nothing is printed: no key text, no hash of it. Public halves are
  # derived from the private ones. Needs OS_UPDATE_SIGN_KEY, OS_SB_PK_KEY, OS_SB_PK_CRT,
  # OS_SB_KEK_KEY, OS_SB_KEK_CRT, OS_SB_DB_KEY, OS_SB_DB_CRT (PEM text).
  KD=${1:?import-keys KEYDIR}
  umask 077
  mkdir -p "$KD/public"
  put() { # VAR FILE
    eval "v=\${$1:-}"
    [ -n "$v" ] || die "secret $1 is not set (environment os-release, see os/provenance/README.md)"
    printf '%s\n' "$v" > "$2"
  }
  put OS_UPDATE_SIGN_KEY "$KD/update-sign.pem"
  put OS_SB_PK_KEY "$KD/PK.key";   put OS_SB_PK_CRT "$KD/public/PK.crt"
  put OS_SB_KEK_KEY "$KD/KEK.key"; put OS_SB_KEK_CRT "$KD/public/KEK.crt"
  put OS_SB_DB_KEY "$KD/db.key";   put OS_SB_DB_CRT "$KD/public/db.crt"
  openssl pkey -in "$KD/update-sign.pem" -noout -text 2>/dev/null | head -n1 | grep -qi 'ED25519' \
    || die "OS_UPDATE_SIGN_KEY is not an Ed25519 private key"
  openssl pkey -in "$KD/update-sign.pem" -pubout -out "$KD/public/update-pub.pem"
  openssl pkey -in "$KD/update-sign.pem" -pubout -outform DER | tail -c 32 > "$KD/public/update-pub.key"
  [ "$(wc -c < "$KD/public/update-pub.key")" -eq 32 ] || die "raw public key is not 32 bytes"
  # Each Secure Boot key must match its certificate (public key halves equal).
  for n in PK KEK db; do
    a=$(openssl pkey -in "$KD/$n.key" -pubout -outform DER 2>/dev/null | sha256sum | cut -d' ' -f1)
    b=$(openssl x509 -in "$KD/public/$n.crt" -pubkey -noout 2>/dev/null | openssl pkey -pubin -outform DER 2>/dev/null | sha256sum | cut -d' ' -f1)
    [ "$a" = "$b" ] || die "$n key does not match its certificate"
  done
  sha256sum "$KD/public/PK.crt" | cut -c1-32 | sed 's/\(........\)\(....\)\(....\)\(....\)\(....\)/\1-\2-\3-\4-\5/' > "$KD/owner.guid"
  cp "$KD/owner.guid" "$KD/public/owner.guid"
  say "release keys imported into $KD (private files 0600; nothing printed)"
  ;;

wipe-keys)
  KD=${1:?wipe-keys KEYDIR}
  [ -d "$KD" ] || exit 0
  find "$KD" -type f ! -path "$KD/public/*" -exec sh -c 'shred -u "$@" 2>/dev/null || rm -f "$@"' sh {} +
  rm -rf "$KD"
  say "private key files shredded"
  ;;

newer)
  # newer CHANNEL VERSION LATEST_URL: the channel's current latest.json must be older than VERSION.
  CH=${1:?newer CHANNEL}; VER=${2:?VERSION}; URL=${3:?LATEST_URL}
  case "$VER" in ''|*[!0-9]*) die "version must be an integer, got '$VER'" ;; esac
  TMPF="${TMPDIR:-/tmp}/latest-cur.$$"
  CODE=$(curl -sL -o "$TMPF" -w '%{http_code}' "$URL" || true)
  case "$CODE" in
    404) say "channel $CH has no latest.json yet ($URL): first release, version $VER accepted"; rm -f "$TMPF"; exit 0 ;;
    200) ;;
    *) rm -f "$TMPF"; die "could not read $URL (HTTP $CODE): refusing to guess the current version" ;;
  esac
  CUR=$(jq -r '.version | tostring | ltrimstr("v")' "$TMPF" 2>/dev/null || true)
  rm -f "$TMPF"
  case "$CUR" in ''|*[!0-9]*) die "current latest.json version '$CUR' is not an integer" ;; esac
  [ "$VER" -gt "$CUR" ] || die "version $VER is not greater than the current $CH version $CUR (rollback refused)"
  say "channel $CH is at $CUR; $VER accepted"
  ;;

channel)
  # channel IMGDIR OUTDIR VERSION ASSET_BASE: the static channel from a built image.
  #   OUTDIR gets system-{a,b}.img.zst.NNN (each part < 2 GiB), manifest-{a,b}.json/.sig copied
  #   from IMGDIR/provenance, the SBOM, public keys, and latest.json (slots.a / slots.b). URLs in
  #   latest.json are ASSET_BASE/<file> (absolute, so the same file works from the moving
  #   pointer release). Every slot image is checked against its signed manifest first.
  IMGD=${1:?channel IMGDIR}; OUTD=${2:?OUTDIR}; VER=${3:?VERSION}; ABASE=${4:?ASSET_BASE}
  case "$VER" in ''|*[!0-9]*) die "version must be an integer" ;; esac
  for t in zstd split jq sha256sum dd; do command -v "$t" >/dev/null 2>&1 || die "channel needs $t"; done
  [ -f "$IMGD/boot.env" ] || die "no boot.env in $IMGD (not a UKI image build)"
  # shellcheck disable=SC1091
  . "$IMGD/boot.env"
  PD="$IMGD/provenance"
  PARTSZ=1073741824   # 1 GiB, well under the 2 GiB the updater accepts
  mkdir -p "$OUTD"
  for n in a b; do
    [ "$(jq -r .version "$PD/manifest-$n.json")" = "$VER" ] \
      || die "manifest-$n.json has version $(jq -r .version "$PD/manifest-$n.json"), the image was not built with --version $VER"
    case $n in a) OFF=$SYS_A_OFF_MB ;; b) OFF=$SYS_B_OFF_MB ;; esac
    IMG="$OUTD/system-$n.img.tmp"
    dd if="$DISK" of="$IMG" bs=1M skip="$OFF" count="$SLOT_MB" 2>/dev/null
    truncate -s "$(jq -r .image_bytes "$PD/manifest-$n.json")" "$IMG"
    [ "$(sha "$IMG")" = "$(jq -r .image_sha256 "$PD/manifest-$n.json")" ] || die "slot $n on the disk does not match manifest-$n.json"
    zstd -q -c -19 --long=27 "$IMG" | split -b "$PARTSZ" -d -a 3 - "$OUTD/system-$n.img.zst." || die "zstd/split failed for slot $n"
    rm -f "$IMG"
    cp "$PD/manifest-$n.json" "$PD/manifest-$n.sig" "$OUTD/"
  done
  cp "$PD/sbom.spdx.json" "$OUTD/"
  mkdir -p "$OUTD/public"; cp "$PD"/*.crt "$PD"/update-pub.* "$PD/owner.guid" "$OUTD/public/" 2>/dev/null || true
  SLOTS='{}'
  for n in a b; do
    PARTS='[]'
    for f in "$OUTD"/system-"$n".img.zst.*; do
      sz=$(wc -c < "$f" | tr -d ' ')
      [ "$sz" -lt 2147483648 ] || die "part $f is $sz bytes, not under 2 GiB"
      PARTS=$(printf '%s' "$PARTS" | jq -c --arg u "$ABASE/$(basename "$f")" --arg h "$(sha "$f")" --argjson s "$sz" '. + [{url:$u, sha256:$h, size:$s}]')
    done
    SLOTS=$(printf '%s' "$SLOTS" | jq -c --arg n "$n" --arg m "$ABASE/manifest-$n.json" --arg g "$ABASE/manifest-$n.sig" --argjson p "$PARTS" \
      '. + {($n): {manifest_url:$m, sig_url:$g, parts:$p}}')
  done
  jq -nSc --argjson v "$VER" --argjson s "$SLOTS" '{version:$v, slots:$s}' > "$OUTD/latest.json"
  jq -e '.slots.a.parts[0].url and .slots.b.parts[0].url and (.version|type=="number")' "$OUTD/latest.json" >/dev/null || die "latest.json is malformed"
  say "channel in $OUTD: $(find "$OUTD" -name 'system-*.img.zst.*' | wc -l | tr -d ' ') parts, latest.json version $VER"
  ;;

attest)
  # attest OUTDIR CHANNEL VERSION: SHA256SUMS + provenance.json (sha256 of every artifact, git
  # commit, workflow run). Reads GITHUB_SHA / GITHUB_RUN_ID / GITHUB_REPOSITORY / GITHUB_SERVER_URL
  # and DRY_RUN from the environment.
  OUTD=${1:?attest OUTDIR}; CHN=${2:?CHANNEL}; VER=${3:?VERSION}
  cd "$OUTD"
  rm -f SHA256SUMS provenance.json
  find . -type f ! -name SHA256SUMS ! -name provenance.json | sed 's|^\./||' | LC_ALL=C sort | xargs sha256sum > ../sums.$$
  mv ../sums.$$ SHA256SUMS
  jq -nS --arg ch "$CHN" --argjson v "$VER" --arg commit "${GITHUB_SHA:-$(git rev-parse HEAD 2>/dev/null || echo unknown)}" \
    --arg run "${GITHUB_RUN_ID:-local}" --arg repo "${GITHUB_REPOSITORY:-}" \
    --arg url "${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-}/actions/runs/${GITHUB_RUN_ID:-0}" \
    --arg dry "${DRY_RUN:-true}" --rawfile sums SHA256SUMS \
    '{channel:$ch, version:$v, git_commit:$commit, workflow_run_id:$run, workflow_run_url:$url, repository:$repo,
      dry_run:($dry=="true"),
      artifacts:($sums | split("\n") | map(select(length>0) | capture("^(?<sha256>[0-9a-f]{64})  (?<name>.+)$")))}' > provenance.json
  say "SHA256SUMS ($(wc -l < SHA256SUMS | tr -d ' ') files) and provenance.json in $OUTD"
  ;;

*) sed -n '2,45p' "$0"; exit 2 ;;
esac
