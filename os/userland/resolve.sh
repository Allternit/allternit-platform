#!/bin/bash
# AllternitOS userland resolver (plan step 117, D3). CI only: needs root, mmdebstrap, dpkg-deb,
# gcc/make, curl. Not meant for the Mac.
#
#   resolve.sh OUTDIR
#     OUTDIR/tree/            the userland tree (goes into the system slot)
#     OUTDIR/packages.lock    TSV: name version source sha256 state   (state: ok | pruned | replaced)
#     OUTDIR/sizes.txt        size per top dir and per /usr subdir
#     OUTDIR/denylist.txt     deny-list result; the script exits 1 when anything is found
#
# Why --variant=extract: it unpacks the .debs (and their Depends, resolved by apt against the
# snapshot) with dpkg-deb semantics and runs no maintainer scripts. custom/essential variants
# bootstrap dpkg, apt, perl-base and debconf into the tree as essential packages, which D3 forbids.
# The debs stay in the apt cache until we move them out after extraction; the lock is built
# from those exact files, so every row is a .deb sha256 of what was unpacked.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:?usage: resolve.sh OUTDIR}
PKGFILE=${PACKAGES_FILE:-$HERE/PACKAGES}
[ "$(id -u)" = 0 ] || { echo "resolve.sh: run as root (mmdebstrap --mode=root)" >&2; exit 2; }

kv() { sed -n "s/^$1=//p" "$PKGFILE" | head -n1; }
SNAPSHOT=$(kv SNAPSHOT); SUITE=$(kv SUITE); ARCH=$(kv ARCH)
ZV=$(kv LIBUDEV_ZERO_VERSION); ZURL=$(kv LIBUDEV_ZERO_URL); ZSHA=$(kv LIBUDEV_ZERO_SHA256)
PKGS=$(awk '$1=="pkg"{print $2}' "$PKGFILE" | paste -sd, -)
PRUNE=$(awk '$1=="prune"{print $2}' "$PKGFILE")
if [ -z "$SNAPSHOT" ] || [ -z "$PKGS" ]; then
  echo "resolve.sh: bad PACKAGES" >&2; exit 2
fi

rm -rf "$OUT"; mkdir -p "$OUT/debs" "$OUT/work"
TREE=$OUT/tree
APTOUT=$OUT/work/sources.list
echo "deb [check-valid-until=no] https://snapshot.debian.org/archive/debian/$SNAPSHOT/ $SUITE main" > "$APTOUT"

# Ubuntu 24.04 ships a pre-trixie archive keyring. Verify Debian's pinned
# package before extracting only its public archive keys into the build area.
# https://packages.debian.org/trixie/all/debian-archive-keyring/download
KEY_DEB=$OUT/work/debian-archive-keyring.deb
curl -fsSL --retry 5 -o "$KEY_DEB" https://deb.debian.org/debian/pool/main/d/debian-archive-keyring/debian-archive-keyring_2025.1_all.deb
echo "9ea7778e443144ca490668737a8ab22dd3e748bb99e805e22ec055abeb3c7fac  $KEY_DEB" | sha256sum -c -
dpkg-deb -x "$KEY_DEB" "$OUT/work/keys"
KEYRING=$OUT/work/trixie.gpg
install -m 0644 "$OUT/work/keys/usr/share/keyrings/debian-archive-keyring.gpg" "$KEYRING"

# 1. resolve + unpack
mmdebstrap --mode=root --keyring="$KEYRING" --variant=extract --architectures="$ARCH" \
  --aptopt='Acquire::Check-Valid-Until "false"' \
  --aptopt='APT::Install-Recommends "false"' \
  --aptopt='Acquire::Retries "5"' \
  --include="$PKGS" \
  --skip=cleanup/apt/cache \
  "$SUITE" "$TREE" "$APTOUT"
mv "$TREE"/var/cache/apt/archives/*.deb "$OUT/debs/"

# 2. lock rows from the debs; harvest licences before docs are stripped
LOCK=$OUT/packages.lock
: > "$LOCK"
mkdir -p "$TREE/usr/share/licenses"
for deb in "$OUT"/debs/*.deb; do
  name=$(dpkg-deb -f "$deb" Package)
  ver=$(dpkg-deb -f "$deb" Version)
  src=$(dpkg-deb -f "$deb" Source | awk '{print $1}'); src=${src:-$name}
  sha=$(sha256sum "$deb" | cut -d' ' -f1)
  state=ok
  if printf '%s\n' "$PRUNE" | grep -qx "$name"; then
    state=pruned
    # delete this package's files (not directories), then skip its licences
    dpkg-deb --fsys-tarfile "$deb" | tar -t | grep -v '/$' | sed 's|^\./||' | while IFS= read -r f; do
      rm -f "$TREE/$f"
    done
  else
    lic=$TREE/usr/share/licenses/$name
    tmp=$(mktemp -d)
    dpkg-deb --fsys-tarfile "$deb" | tar -x -C "$tmp" --wildcards './usr/share/doc/*/copyright' 2>/dev/null || true
    n=0
    for c in "$tmp"/usr/share/doc/*/copyright; do
      [ -f "$c" ] || continue
      mkdir -p "$lic"; cp "$c" "$lic/copyright"; n=$((n+1)); break
    done
    # doc dir symlinked to another package: no own file, the sibling's copyright ships instead
    [ "$n" -gt 0 ] || echo "note: $name has no own copyright file (symlinked doc dir)" >&2
    rm -rf "$tmp"
  fi
  printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$ver" "$src" "$sha" "$state" >> "$LOCK"
done

# 3. libudev-zero replaces libudev1's library (D4)
ZT=$OUT/work/libudev-zero.tgz
curl -fsSL --retry 5 -o "$ZT" "$ZURL"
echo "$ZSHA  $ZT" | sha256sum -c -
mkdir -p "$OUT/work/z"; tar -xzf "$ZT" -C "$OUT/work/z" --strip-components=1
make -C "$OUT/work/z" -j"$(nproc)" libudev.so.1 CFLAGS="-O2 -fPIC -fstack-protector-strong -D_FORTIFY_SOURCE=2" >/dev/null
LIBDIR=$TREE/usr/lib/x86_64-linux-gnu
rm -f "$LIBDIR"/libudev.so.1 "$LIBDIR"/libudev.so.1.*
install -m 0755 "$OUT/work/z/libudev.so.1" "$LIBDIR/libudev.so.1"
mkdir -p "$TREE/usr/share/licenses/libudev-zero"
cp "$OUT/work/z/LICENSE" "$TREE/usr/share/licenses/libudev-zero/copyright"
awk -F'\t' 'BEGIN{OFS="\t"} $1=="libudev1"{$5="replaced"}1' "$LOCK" > "$LOCK.tmp" && mv "$LOCK.tmp" "$LOCK"
printf 'libudev-zero\t%s\tlibudev-zero\t%s\tok\n' "$ZV" "$ZSHA" >> "$LOCK"
LC_ALL=C sort -o "$LOCK" "$LOCK"

# 4. strip docs, man, info, locales (licences live under /usr/share/licenses)
rm -rf "$TREE"/usr/share/doc "$TREE"/usr/share/man "$TREE"/usr/share/info \
       "$TREE"/usr/share/locale "$TREE"/usr/share/lintian "$TREE"/usr/share/bash-completion \
       "$TREE"/usr/share/doc-base "$TREE"/var/cache/apt "$TREE"/var/lib/apt "$TREE"/var/lib/dpkg
# keep ICU/NSS/terminfo/zoneinfo/fonts/xkb data; only message catalogues are dropped

# Extract mode skips base-files setup. Supply the merged-/usr paths before chroot.
for dir in bin sbin lib lib64; do
  if [ ! -e "$TREE/$dir" ] && [ ! -L "$TREE/$dir" ]; then
    ln -s "usr/$dir" "$TREE/$dir"
  fi
done
mkdir -p "$TREE/usr/lib64"
loader=ld-linux-x86-64.so.2
if [ ! -L "$TREE/usr/lib64/$loader" ] && [ ! -e "$TREE/usr/lib64/$loader" ]; then
  ln -s "../lib/x86_64-linux-gnu/$loader" "$TREE/usr/lib64/$loader"
fi

# 5. font cache, inside the tree so it matches the tree's fontconfig
# Extract mode does not run the mawk post-install alternatives hook.
[ -x "$TREE/usr/bin/awk" ] || ln -sf mawk "$TREE/usr/bin/awk"
chroot "$TREE" /usr/bin/dash -ec 'printf "ready\n" | awk "{print}" | sed s/ready/ok/ | grep -qx ok'

if [ -x "$TREE/usr/bin/fc-cache" ]; then
  chroot "$TREE" /usr/bin/fc-cache -f -s
else
  echo "resolve.sh: fc-cache missing from tree" >&2; exit 1
fi

# The usual dpkg trigger is absent in extract mode.
chroot "$TREE" /usr/bin/glib-compile-schemas /usr/share/glib-2.0/schemas
test -s "$TREE/usr/share/glib-2.0/schemas/gschemas.compiled"

# 6. reports
shopt -s nullglob
{
  echo "# KiB per top dir"; du -sk "$TREE"/* "$TREE"/.[!.]* 2>/dev/null | sed "s|$TREE||" | sort -rn
  echo; echo "# KiB per /usr subdir"; du -sk "$TREE"/usr/* | sed "s|$TREE||" | sort -rn
  echo; echo "# total KiB"; du -sk "$TREE" | cut -f1
} > "$OUT/sizes.txt"

# 7. deny list: dpkg, apt, perl, systemd binaries (libsystemd0 and other libraries are allowed)
DENY=$OUT/denylist.txt
: > "$DENY"
find "$TREE" \( -type f -o -type l \) \( \
    -name dpkg -o -name 'dpkg-*' -o -name apt -o -name 'apt-*' \
    -o -name perl -o -name 'perl[0-9]*' -o -name systemd -o -name 'systemd-*' \
    -o -name systemctl -o -name journalctl -o -name udevadm -o -name systemd-udevd \) \
  -not -path '*/share/*' -not -name '*.so*' -print | sed "s|$TREE||" >> "$DENY"
[ ! -e "$TREE/var/lib/dpkg" ] || echo "/var/lib/dpkg" >> "$DENY"
if [ -s "$DENY" ]; then
  echo "DENY-LIST FAIL:" >&2; cat "$DENY" >&2; exit 1
fi
echo "deny-list: none of dpkg, apt, perl, systemd found" > "$DENY"
echo "userland ok: $(wc -l < "$LOCK") lock rows, $(du -sk "$TREE" | cut -f1) KiB"
