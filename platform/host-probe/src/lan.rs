//! LAN facts for Wake-on-LAN (Control plan D8) and the magic packet.
//!
//! [`cached`] fills `HostSnapshot.lan` (`mac`, `subnet`, `publicIp`) for the
//! interface that carries the default IPv4 route:
//!
//! - Linux: `ip -4 route show default` for the interface, `ip -4 -o addr show
//!   dev <if>` for its address and prefix, `/sys/class/net/<if>/address` for
//!   the MAC.
//! - macOS: `route -n get default` for the interface, `ifconfig <if>` for
//!   `ether`, `inet` and `netmask`.
//! - Windows: one PowerShell line over `Get-NetRoute`, `Get-NetIPAddress` and
//!   `Get-NetAdapter`.
//!
//! The commands run at most once every [`REFRESH`]; a missing tool leaves the
//! fact out. The public IP is never looked up here (no outside call): the
//! runtime passes in what the cloud saw on its last heartbeat
//! ([`set_public_ip`]).
//!
//! [`send_magic_packet`] is what the `wol.send` action runs: 6 x `0xFF` then
//! the target MAC 16 times, over UDP port 9 to the LAN's directed broadcast
//! address and to `255.255.255.255`, sent from this machine's LAN address.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::cmd::{run, COMMAND_TIMEOUT};
use crate::LanInfo;

/// How long one LAN reading is reused.
pub const REFRESH: Duration = Duration::from_secs(300);
/// The Wake-on-LAN port (discard).
pub const WOL_PORT: u16 = 9;
/// Magic packet length: 6 sync bytes plus the MAC 16 times.
pub const MAGIC_LEN: usize = 102;

/// The primary interface as the OS reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Primary {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub mac: Option<[u8; 6]>,
}

impl Primary {
    pub fn subnet(&self) -> String {
        subnet_cidr(self.ip, self.prefix)
    }

    pub fn broadcast(&self) -> Ipv4Addr {
        broadcast_of(self.ip, self.prefix)
    }
}

// ------------------------------------------------------------------ MAC

/// `aa:bb:cc:dd:ee:ff`, `AA-BB-CC-DD-EE-FF` or `aabbccddeeff`. All-zero and
/// broadcast/multicast addresses are refused: no network card has them.
pub fn parse_mac(raw: &str) -> Option<[u8; 6]> {
    let hex: String = raw.trim().chars().filter(|c| !matches!(c, ':' | '-' | '.')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let sep_count = raw.trim().chars().filter(|c| matches!(c, ':' | '-' | '.')).count();
    if sep_count != 0 && sep_count != 5 && sep_count != 2 {
        return None;
    }
    let mut mac = [0u8; 6];
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    if mac == [0; 6] || mac[0] & 0x01 == 1 {
        return None;
    }
    Some(mac)
}

/// Lowercase `aa:bb:cc:dd:ee:ff`.
pub fn format_mac(mac: &[u8; 6]) -> String {
    mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// The Wake-on-LAN magic packet for `mac`.
pub fn magic_packet(mac: &[u8; 6]) -> [u8; MAGIC_LEN] {
    let mut packet = [0xFFu8; MAGIC_LEN];
    for i in 0..16 {
        packet[6 + i * 6..12 + i * 6].copy_from_slice(mac);
    }
    packet
}

// ------------------------------------------------------------------ subnets

fn mask_of(prefix: u8) -> u32 {
    match prefix.min(32) {
        0 => 0,
        p => u32::MAX << (32 - u32::from(p)),
    }
}

/// `192.168.1.0/24` for `192.168.1.23` and 24.
pub fn subnet_cidr(ip: Ipv4Addr, prefix: u8) -> String {
    let net = Ipv4Addr::from(u32::from(ip) & mask_of(prefix));
    format!("{net}/{}", prefix.min(32))
}

/// The directed broadcast address of `ip`'s subnet.
pub fn broadcast_of(ip: Ipv4Addr, prefix: u8) -> Ipv4Addr {
    Ipv4Addr::from(u32::from(ip) | !mask_of(prefix))
}

/// Prefix length of a dotted (`255.255.255.0`) or hex (`0xffffff00`) mask.
pub fn prefix_of_mask(raw: &str) -> Option<u8> {
    let raw = raw.trim();
    let bits = if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        u32::from(raw.parse::<Ipv4Addr>().ok()?)
    };
    let prefix = bits.leading_ones();
    // A real mask is contiguous ones.
    (bits == mask_of(prefix as u8)).then_some(prefix as u8)
}

fn parse_cidr(raw: &str) -> Option<(Ipv4Addr, u8)> {
    let (ip, prefix) = raw.trim().split_once('/')?;
    let prefix: u8 = prefix.trim().parse().ok().filter(|p| *p <= 32)?;
    Some((ip.trim().parse().ok()?, prefix))
}

// ------------------------------------------------------------------ parsers (pure)

/// The interface after `dev` on the first `default` line of `ip -4 route show default`.
pub fn parse_linux_default_dev(route: &str) -> Option<String> {
    route.lines().filter(|l| l.trim_start().starts_with("default")).find_map(|l| {
        let mut words = l.split_whitespace();
        while let Some(w) = words.next() {
            if w == "dev" {
                return words.next().map(str::to_string);
            }
        }
        None
    })
}

/// The first `inet a.b.c.d/nn` of `ip -4 -o addr show dev <if>`.
pub fn parse_linux_inet(addr: &str) -> Option<(Ipv4Addr, u8)> {
    addr.lines().find_map(|l| {
        let mut words = l.split_whitespace();
        while let Some(w) = words.next() {
            if w == "inet" {
                return words.next().and_then(parse_cidr);
            }
        }
        None
    })
}

/// `interface: en0` from `route -n get default`.
pub fn parse_macos_default_if(route: &str) -> Option<String> {
    route.lines().find_map(|l| {
        let (key, value) = l.trim().split_once(':')?;
        (key.trim() == "interface").then(|| value.trim().to_string()).filter(|v| !v.is_empty())
    })
}

/// `ether`, then `inet <ip> netmask <mask>` from `ifconfig <if>`.
pub fn parse_macos_ifconfig(out: &str) -> Option<Primary> {
    let mut mac = None;
    let mut inet = None;
    for line in out.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.first().copied() {
            Some("ether") if mac.is_none() => mac = words.get(1).and_then(|m| parse_mac(m)),
            Some("inet") if inet.is_none() => {
                let ip = words.get(1).and_then(|w| w.parse::<Ipv4Addr>().ok());
                let mask = words.iter().position(|w| *w == "netmask").and_then(|i| words.get(i + 1)).and_then(|m| prefix_of_mask(m));
                if let (Some(ip), Some(prefix)) = (ip, mask) {
                    inet = Some((ip, prefix));
                }
            }
            _ => {}
        }
    }
    let (ip, prefix) = inet?;
    Some(Primary { ip, prefix, mac })
}

/// `192.168.1.23/24 AA-BB-CC-DD-EE-FF` from the Windows PowerShell line.
pub fn parse_windows_line(out: &str) -> Option<Primary> {
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut words = line.split_whitespace();
    let (ip, prefix) = parse_cidr(words.next()?)?;
    let mac = words.next().and_then(parse_mac);
    Some(Primary { ip, prefix, mac })
}

// ------------------------------------------------------------------ collectors

fn stdout_of(program: &str, args: &[&str]) -> Option<String> {
    let out = run(program, args, COMMAND_TIMEOUT).ok()?;
    (out.code == Some(0)).then_some(out.stdout)
}

/// Interface names reach a command line only after this check.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn safe_if_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
}

#[cfg(target_os = "linux")]
fn read_primary() -> Option<Primary> {
    let dev = parse_linux_default_dev(&stdout_of("ip", &["-4", "route", "show", "default"])?)?;
    if !safe_if_name(&dev) {
        return None;
    }
    let (ip, prefix) = parse_linux_inet(&stdout_of("ip", &["-4", "-o", "addr", "show", "dev", dev.as_str()])?)?;
    let mac = std::fs::read_to_string(format!("/sys/class/net/{dev}/address")).ok().and_then(|m| parse_mac(&m));
    Some(Primary { ip, prefix, mac })
}

#[cfg(target_os = "macos")]
fn read_primary() -> Option<Primary> {
    let dev = parse_macos_default_if(&stdout_of("route", &["-n", "get", "default"])?)?;
    if !safe_if_name(&dev) {
        return None;
    }
    parse_macos_ifconfig(&stdout_of("ifconfig", &[dev.as_str()])?)
}

#[cfg(target_os = "windows")]
const WINDOWS_LAN_SCRIPT: &str = "$r = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | Sort-Object RouteMetric, InterfaceMetric | Select-Object -First 1; \
if ($r) { $a = Get-NetIPAddress -InterfaceIndex $r.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1; \
$n = Get-NetAdapter -InterfaceIndex $r.ifIndex -ErrorAction SilentlyContinue; \
if ($a) { \"$($a.IPAddress)/$($a.PrefixLength) $($n.MacAddress)\" } }";

#[cfg(target_os = "windows")]
fn read_primary() -> Option<Primary> {
    parse_windows_line(&stdout_of("powershell", &["-NoProfile", "-NonInteractive", "-Command", WINDOWS_LAN_SCRIPT])?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn read_primary() -> Option<Primary> {
    None
}

struct Cache {
    at: Option<Instant>,
    primary: Option<Primary>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache { at: None, primary: None }))
}

fn public_ip_slot() -> &'static Mutex<Option<String>> {
    static PUBLIC: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    PUBLIC.get_or_init(|| Mutex::new(None))
}

/// The primary interface, read again once [`REFRESH`] has passed. Blocking.
pub fn primary() -> Option<Primary> {
    let mut c = cache().lock().unwrap_or_else(|p| p.into_inner());
    if c.at.is_none_or(|at| at.elapsed() >= REFRESH) {
        c.primary = read_primary();
        c.at = Some(Instant::now());
    }
    c.primary.clone()
}

/// The public IP the cloud saw on this runtime's last heartbeat. `None` or
/// something that is not an IP clears it.
pub fn set_public_ip(ip: Option<&str>) {
    let clean = ip.map(str::trim).filter(|ip| ip.parse::<std::net::IpAddr>().is_ok()).map(str::to_string);
    *public_ip_slot().lock().unwrap_or_else(|p| p.into_inner()) = clean;
}

/// `HostSnapshot.lan`, or `None` when nothing is known. Blocking (runs the
/// collector at most once every [`REFRESH`]).
pub fn cached() -> Option<LanInfo> {
    let primary = primary();
    let public_ip = public_ip_slot().lock().unwrap_or_else(|p| p.into_inner()).clone();
    let info = LanInfo {
        mac: primary.as_ref().and_then(|p| p.mac.as_ref()).map(format_mac),
        subnet: primary.as_ref().map(Primary::subnet),
        public_ip,
    };
    (info != LanInfo::default()).then_some(info)
}

// ------------------------------------------------------------------ sending

/// Where one magic packet goes: the LAN's directed broadcast (when this
/// machine's LAN is known) and the limited broadcast, both on port 9.
pub fn wol_destinations(primary: Option<&Primary>) -> Vec<SocketAddrV4> {
    let mut out = Vec::new();
    if let Some(p) = primary.filter(|p| p.prefix < 31) {
        out.push(SocketAddrV4::new(p.broadcast(), WOL_PORT));
    }
    out.push(SocketAddrV4::new(Ipv4Addr::BROADCAST, WOL_PORT));
    out
}

/// Send the magic packet for `mac` from this machine's LAN address. Returns
/// the addresses it went to. No root is needed (port 9 is only a
/// destination).
pub fn send_magic_packet(mac: &[u8; 6]) -> Result<Vec<SocketAddrV4>, String> {
    let primary = primary();
    let from = primary.as_ref().map(|p| p.ip).unwrap_or(Ipv4Addr::UNSPECIFIED);
    let socket = UdpSocket::bind(SocketAddrV4::new(from, 0))
        .or_else(|_| UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)))
        .map_err(|e| format!("could not open a UDP socket: {e}"))?;
    socket.set_broadcast(true).map_err(|e| format!("could not enable broadcast: {e}"))?;
    let packet = magic_packet(mac);
    let mut sent = Vec::new();
    let mut last_error = None;
    for to in wol_destinations(primary.as_ref()) {
        match socket.send_to(&packet, to) {
            Ok(n) if n == MAGIC_LEN => sent.push(to),
            Ok(n) => last_error = Some(format!("{to}: only {n} of {MAGIC_LEN} bytes went out")),
            Err(e) => last_error = Some(format!("{to}: {e}")),
        }
    }
    if sent.is_empty() {
        return Err(last_error.unwrap_or_else(|| "no address to send to".into()));
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The magic packet is 6 x 0xFF followed by the MAC 16 times (102 bytes).
    #[test]
    fn magic_packet_bytes() {
        let mac = parse_mac("AA-BB-CC-DD-EE-0F").unwrap();
        assert_eq!(mac, [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x0f]);
        let p = magic_packet(&mac);
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(&p[6 + i * 6..12 + i * 6], &mac, "repeat {i}");
        }
        assert_eq!(format_mac(&mac), "aa:bb:cc:dd:ee:0f");
        assert_eq!(parse_mac("aabbccddee0f"), Some(mac));
        for bad in ["", "aa:bb:cc:dd:ee", "aa:bb:cc:dd:ee:ff:00", "zz:bb:cc:dd:ee:ff", "00:00:00:00:00:00", "ff:ff:ff:ff:ff:ff", "01:00:5e:00:00:01", "aa:bbcc:dd:ee:ff"] {
            assert_eq!(parse_mac(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn subnets_broadcasts_and_os_output() {
        let ip: Ipv4Addr = "192.168.1.23".parse().unwrap();
        assert_eq!(subnet_cidr(ip, 24), "192.168.1.0/24");
        assert_eq!(broadcast_of(ip, 24), Ipv4Addr::new(192, 168, 1, 255));
        assert_eq!(broadcast_of("10.0.5.9".parse().unwrap(), 20), Ipv4Addr::new(10, 0, 15, 255));
        assert_eq!(prefix_of_mask("0xffffff00"), Some(24));
        assert_eq!(prefix_of_mask("255.255.240.0"), Some(20));
        assert_eq!(prefix_of_mask("255.0.255.0"), None);

        let route = "default via 192.168.1.1 dev wlp2s0 proto dhcp src 192.168.1.23 metric 600\n";
        assert_eq!(parse_linux_default_dev(route).as_deref(), Some("wlp2s0"));
        let addr = "3: wlp2s0    inet 192.168.1.23/24 brd 192.168.1.255 scope global dynamic noprefixroute wlp2s0\\       valid_lft 80000sec";
        assert_eq!(parse_linux_inet(addr), Some((ip, 24)));

        let mac_route = "   route to: default\ndestination: default\n    gateway: 192.168.1.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING>\n";
        assert_eq!(parse_macos_default_if(mac_route).as_deref(), Some("en0"));
        let ifconfig = "en0: flags=8863<UP,BROADCAST> mtu 1500\n\toptions=6460<TSO4>\n\tether 3c:22:fb:01:02:03\n\tinet6 fe80::1%en0 prefixlen 64 scopeid 0x6\n\tinet 192.168.1.23 netmask 0xffffff00 broadcast 192.168.1.255\n";
        let p = parse_macos_ifconfig(ifconfig).unwrap();
        assert_eq!((p.ip, p.prefix, p.mac), (ip, 24, Some([0x3c, 0x22, 0xfb, 1, 2, 3])));
        assert_eq!(p.subnet(), "192.168.1.0/24");

        let win = parse_windows_line("\r\n192.168.1.23/24 3C-22-FB-01-02-03\r\n").unwrap();
        assert_eq!(win, p);
        assert_eq!(
            wol_destinations(Some(&p)),
            vec![SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 255), 9), SocketAddrV4::new(Ipv4Addr::BROADCAST, 9)]
        );
        assert_eq!(wol_destinations(None), vec![SocketAddrV4::new(Ipv4Addr::BROADCAST, 9)]);
    }
}
