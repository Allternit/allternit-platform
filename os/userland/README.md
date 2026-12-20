# os/userland

Pinned Debian 13 (trixie) binary set for the AllternitOS slot (plan D3).

- `PACKAGES`: snapshot.debian.org timestamp, package list, prune list, libudev-zero pin.
- `resolve.sh OUTDIR`: CI-only (root, mmdebstrap). Builds the tree, `packages.lock`
  (name, version, source package, .deb sha256, state), `sizes.txt`, `denylist.txt`.
  Fails when dpkg, apt, perl or systemd binaries remain.
- `packages.lock`: committed from the first green `os-userland` run's artifact.

Licences: every package's `copyright` file is kept at `/usr/share/licenses/<pkg>/`.
libudev-zero (not in Debian 13) is built from a pinned upstream tag over libudev1's library.

Step 137a added: mesa-vulkan-drivers, libvulkan1, bluez (bluetoothd only), alsa-utils (`amixer`),
and `prune udev` in case alsa-utils or bluez pull it. `packages.lock` is not hand-edited: the
os-userland CI job writes it (resolve.sh) and uploads it as an artifact; commit that artifact.
