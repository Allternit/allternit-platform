# os/net

Network and time configs for the Allternit OS userland (decision D5). Plan step
128a. Step 128b installs them in `mkimage.sh` (desktop image) and runs the services from
`os/desktop/init.desktop.toml`. Also here: `net-prep` (boot-time dirs and machine id, then exec) and
`dbus-allternit.conf` (D-Bus policy for uid 903). See `os/README.md`, Desktop image.

| File | Installed at | Used by (init service) | What it does |
| --- | --- | --- | --- |
| `dhcpcd.conf` | `/etc/dhcpcd.conf` | `dhcpcd` (`dhcpcd -B -f /etc/dhcpcd.conf`) | Manages every interface except `lo`, IPv4 DHCP plus IPv6 SLAAC. Replaces the stock hook runner with `net-console` via `script`. |
| `net-console` | `/usr/lib/allternit/net-console` (mode 0755) | called by dhcpcd | Prints `net: up iface=<i> addr=<a>` on BOUND/REBOOT/RENEW and `net: down iface=<i>` on RELEASE/EXPIRE; writes `/run/allternit/resolv.conf`. |
| `iwd.conf` | `/etc/iwd/main.conf` | `iwd` (needs `dbus`; env `STATE_DIRECTORY=/state/iwd`) | `EnableNetworkConfiguration=false`, no resolver service. Known networks persist in `/state/iwd`. |
| `chrony.conf` | `/etc/chrony/chrony.conf` | `chronyd` (`chronyd -d`) | Debian NTP pool plus time.cloudflare.com, `makestep 1.0 3`, `rtcsync`, drift file in `/state/chrony`, command socket `/run/chrony/chronyd.sock`. |
| `time-console` | `/usr/lib/allternit/time-console` (mode 0755) | one-shot service after `chronyd` | Waits with `chronyc waitsync`, then prints `time: synced` once. |

## For 128b

- Symlink `/etc/resolv.conf` -> `/run/allternit/resolv.conf`.
- Create at boot: `/run/allternit`, `/run/chrony` (chronyd user), `/state/chrony`, `/state/iwd` (0700).
- Order: `dbus` -> `iwd`; `dhcpcd`; `chronyd` -> `time-console`.
- dhcpcd must stay in the foreground (`-B`) so hook stdout reaches the serial console.
- With multiple interfaces the last lease wins in `resolv.conf`.

Unverified until the os-userland CI job boots it: dhcpcd option/`script` acceptance on the trixie build and `chronyc waitsync` behaviour with the command socket.
