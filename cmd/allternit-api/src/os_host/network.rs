//! OS host networking: what `GET /api/v1/os/network` reports and what the Wi-Fi routes do (plan
//! step 129, decisions D5 and D7).
//!
//! * Interfaces come from `/sys/class/net` (name, kind, operstate, MAC) plus `getifaddrs(3)` for
//!   the addresses. dhcpcd owns addresses; nothing here changes them.
//! * Wi-Fi association is iwd's job, reached over the D-Bus system bus (`net.connman.iwd`,
//!   `EnableNetworkConfiguration=false`). Everything that talks to the bus sits behind [`IwdBus`],
//!   so the mapping and error logic below is tested against a fake bus. The real bus is
//!   [`ZbusIwd`] (Linux only, zbus with the tokio feature).
//! * A passphrase never leaves this process except to iwd: it is handed to iwd through a D-Bus
//!   agent that exists only for the duration of one `Connect` call, and it is never logged or put
//!   in an error.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{json, Value};

// ── interfaces ──────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IfaceKind {
    Wired,
    Wireless,
    Loopback,
    /// No hardware behind it (bridge, veth, tunnel).
    Virtual,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct NetIface {
    pub name: String,
    pub kind: IfaceKind,
    pub operstate: String,
    pub mac: Option<String>,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// Read every interface under `<sys_root>/class/net`. `addrs` maps interface name to its
/// addresses ([`system_addrs`] in production, a literal in tests).
pub fn read_interfaces(sys_root: &Path, addrs: &HashMap<String, Vec<IpAddr>>) -> Vec<NetIface> {
    let dir = sys_root.join("class/net");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<NetIface> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            // ARPHRD_LOOPBACK is 772.
            let is_loop = name == "lo" || read_trim(&p.join("type")).as_deref() == Some("772");
            let kind = if is_loop {
                IfaceKind::Loopback
            } else if p.join("wireless").exists() || p.join("phy80211").exists() {
                IfaceKind::Wireless
            } else if p.join("device").exists() {
                IfaceKind::Wired
            } else {
                IfaceKind::Virtual
            };
            let mac = read_trim(&p.join("address")).filter(|m| !m.is_empty() && m != "00:00:00:00:00:00");
            let operstate = read_trim(&p.join("operstate")).unwrap_or_else(|| "unknown".into());
            let mut v4 = Vec::new();
            let mut v6 = Vec::new();
            for ip in addrs.get(&name).into_iter().flatten() {
                match ip {
                    IpAddr::V4(a) => v4.push(a.to_string()),
                    IpAddr::V6(a) => v6.push(a.to_string()),
                }
            }
            Some(NetIface { name, kind, operstate, mac, ipv4: v4, ipv6: v6 })
        })
        .collect();
    // Loopback last, the rest by name, so the list is stable between polls.
    out.sort_by(|a, b| (a.kind == IfaceKind::Loopback, &a.name).cmp(&(b.kind == IfaceKind::Loopback, &b.name)));
    out
}

/// Interface addresses from `getifaddrs(3)`.
#[cfg(unix)]
pub fn system_addrs() -> HashMap<String, Vec<IpAddr>> {
    use std::ffi::CStr;
    use std::net::{Ipv4Addr, Ipv6Addr};
    let mut out: HashMap<String, Vec<IpAddr>> = HashMap::new();
    // SAFETY: getifaddrs fills a linked list we only read until freeifaddrs; every pointer is
    // checked for null and the sockaddr casts follow the family tag.
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
                let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                let fam = (*ifa.ifa_addr).sa_family as i32;
                if fam == libc::AF_INET {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    out.entry(name).or_default().push(IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr))));
                } else if fam == libc::AF_INET6 {
                    let sin6 = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    out.entry(name).or_default().push(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)));
                }
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

#[cfg(not(unix))]
pub fn system_addrs() -> HashMap<String, Vec<IpAddr>> {
    HashMap::new()
}

// ── iwd bus abstraction ─────────────────────────────────────────────────────

pub const IFACE_STATION: &str = "net.connman.iwd.Station";
pub const IFACE_DEVICE: &str = "net.connman.iwd.Device";
pub const IFACE_NETWORK: &str = "net.connman.iwd.Network";
pub const IFACE_KNOWN: &str = "net.connman.iwd.KnownNetwork";

/// Error name used when the system bus or iwd is not there at all.
pub const BUS_UNAVAILABLE: &str = "allternit.BusUnavailable";

/// A D-Bus property value, reduced to what we read.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Str(String),
    Bool(bool),
    Path(String),
    Other,
}

/// One object from `GetManagedObjects`: interface name -> property name -> value.
#[derive(Clone, Debug, Default)]
pub struct IwdObject {
    pub path: String,
    pub interfaces: HashMap<String, HashMap<String, Prop>>,
}

impl IwdObject {
    fn prop(&self, iface: &str, name: &str) -> Option<&Prop> {
        self.interfaces.get(iface)?.get(name)
    }
    fn str_prop(&self, iface: &str, name: &str) -> Option<&str> {
        match self.prop(iface, name)? {
            Prop::Str(s) => Some(s),
            _ => None,
        }
    }
    fn bool_prop(&self, iface: &str, name: &str) -> Option<bool> {
        match self.prop(iface, name)? {
            Prop::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn path_prop(&self, iface: &str, name: &str) -> Option<&str> {
        match self.prop(iface, name)? {
            Prop::Path(s) => Some(s),
            _ => None,
        }
    }
    fn has(&self, iface: &str) -> bool {
        self.interfaces.contains_key(iface)
    }
}

/// A D-Bus error: iwd's (`net.connman.iwd.Failed`) or ours.
#[derive(Clone, Debug, PartialEq)]
pub struct IwdError {
    pub name: String,
    pub message: String,
}

impl IwdError {
    pub fn new(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self { name: name.into(), message: message.into() }
    }
}

/// The calls the Wi-Fi routes need from iwd. The paths are D-Bus object paths from
/// [`IwdBus::managed_objects`].
#[async_trait]
pub trait IwdBus: Send + Sync {
    async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError>;
    /// `Station.GetOrderedNetworks`: network path and signal in 100 * dBm, strongest first.
    async fn ordered_networks(&self, station: &str) -> Result<Vec<(String, i16)>, IwdError>;
    async fn scan(&self, station: &str) -> Result<(), IwdError>;
    /// `Network.Connect`. With a passphrase, a D-Bus agent answers iwd's request for it.
    async fn connect(&self, network: &str, passphrase: Option<&str>) -> Result<(), IwdError>;
    async fn forget(&self, known_network: &str) -> Result<(), IwdError>;
}

// ── Wi-Fi logic ─────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// `open`, `psk` or `8021x` (iwd's network type).
    pub security: String,
    pub signal_dbm: i32,
    pub connected: bool,
    /// iwd has saved credentials for it.
    pub known: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct WifiStatus {
    pub device: String,
    pub powered: bool,
    pub state: String,
    pub scanning: bool,
    pub connected: Option<WifiConnected>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct WifiConnected {
    pub ssid: String,
    pub security: String,
}

#[derive(Debug, PartialEq)]
pub enum WifiError {
    /// iwd runs but has no Wi-Fi station (no adapter, or rfkill).
    NoDevice,
    /// No visible or saved network with that name.
    NotFound(String),
    PassphraseRequired,
    InvalidPassphrase(&'static str),
    Unsupported(&'static str),
    Bus(IwdError),
}

impl From<IwdError> for WifiError {
    fn from(e: IwdError) -> Self {
        WifiError::Bus(e)
    }
}

fn station(objs: &[IwdObject]) -> Result<&IwdObject, WifiError> {
    objs.iter().find(|o| o.has(IFACE_STATION)).ok_or(WifiError::NoDevice)
}

fn network_name<'a>(objs: &'a [IwdObject], path: &str) -> Option<(&'a str, &'a str)> {
    let o = objs.iter().find(|o| o.path == path)?;
    Some((o.str_prop(IFACE_NETWORK, "Name")?, o.str_prop(IFACE_NETWORK, "Type").unwrap_or("psk")))
}

/// Current Wi-Fi state, or [`WifiError::NoDevice`].
pub async fn wifi_status(bus: &dyn IwdBus) -> Result<WifiStatus, WifiError> {
    let objs = bus.managed_objects().await?;
    let st = station(&objs)?;
    let connected = st
        .path_prop(IFACE_STATION, "ConnectedNetwork")
        .and_then(|p| network_name(&objs, p))
        .map(|(ssid, sec)| WifiConnected { ssid: ssid.to_string(), security: sec.to_string() });
    Ok(WifiStatus {
        device: st.str_prop(IFACE_DEVICE, "Name").unwrap_or("").to_string(),
        powered: st.bool_prop(IFACE_DEVICE, "Powered").unwrap_or(true),
        state: st.str_prop(IFACE_STATION, "State").unwrap_or("unknown").to_string(),
        scanning: st.bool_prop(IFACE_STATION, "Scanning").unwrap_or(false),
        connected,
    })
}

/// Ask iwd to scan. A scan already running is a success: the caller polls the list either way.
pub async fn wifi_scan(bus: &dyn IwdBus) -> Result<(), WifiError> {
    let objs = bus.managed_objects().await?;
    let st = station(&objs)?;
    match bus.scan(&st.path).await {
        Ok(()) => Ok(()),
        Err(e) if e.name.ends_with(".InProgress") || e.name.ends_with(".Busy") => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// The scan results, strongest first, joined with each network's saved/connected state.
pub async fn wifi_networks(bus: &dyn IwdBus) -> Result<Vec<WifiNetwork>, WifiError> {
    let objs = bus.managed_objects().await?;
    let st = station(&objs)?;
    let ordered = bus.ordered_networks(&st.path).await?;
    Ok(ordered
        .into_iter()
        .filter_map(|(path, sig)| {
            let o = objs.iter().find(|o| o.path == path)?;
            let ssid = o.str_prop(IFACE_NETWORK, "Name")?.to_string();
            if ssid.is_empty() {
                return None;
            }
            Some(WifiNetwork {
                ssid,
                security: o.str_prop(IFACE_NETWORK, "Type").unwrap_or("psk").to_string(),
                signal_dbm: i32::from(sig) / 100,
                connected: o.bool_prop(IFACE_NETWORK, "Connected").unwrap_or(false),
                known: o.path_prop(IFACE_NETWORK, "KnownNetwork").is_some(),
            })
        })
        .collect())
}

/// WPA-PSK passphrase: 8 to 63 printable ASCII characters, or exactly 64 hex digits.
pub fn check_psk_passphrase(p: &str) -> Result<(), &'static str> {
    if p.len() == 64 {
        return if p.chars().all(|c| c.is_ascii_hexdigit()) { Ok(()) } else { Err("a 64-character key must be hex digits") };
    }
    if p.len() < 8 || p.len() > 63 {
        return Err("the passphrase must be 8 to 63 characters");
    }
    if !p.chars().all(|c| (' '..='~').contains(&c)) {
        return Err("the passphrase must be printable ASCII");
    }
    Ok(())
}

/// Join `ssid`. Open networks and ones iwd already knows need no passphrase; a new secured
/// network does.
pub async fn wifi_connect(bus: &dyn IwdBus, ssid: &str, passphrase: Option<&str>) -> Result<(), WifiError> {
    let nets = wifi_networks(bus).await?;
    // The same name can be visible as several types; the list is strongest first.
    let net = nets.iter().find(|n| n.ssid == ssid).ok_or_else(|| WifiError::NotFound(ssid.to_string()))?;
    let objs = bus.managed_objects().await?;
    let st = station(&objs)?;
    let path = bus
        .ordered_networks(&st.path)
        .await?
        .into_iter()
        .find(|(p, _)| network_name(&objs, p).is_some_and(|(n, t)| n == ssid && t == net.security))
        .map(|(p, _)| p)
        .ok_or_else(|| WifiError::NotFound(ssid.to_string()))?;
    let pass = match net.security.as_str() {
        "open" => None,
        "psk" => match passphrase.filter(|p| !p.is_empty()) {
            Some(p) => {
                check_psk_passphrase(p).map_err(WifiError::InvalidPassphrase)?;
                Some(p)
            }
            None if net.known => None,
            None => return Err(WifiError::PassphraseRequired),
        },
        _ => return Err(WifiError::Unsupported("only open and passphrase (PSK) networks can be joined here")),
    };
    bus.connect(&path, pass).await.map_err(Into::into)
}

/// Forget every saved profile for `ssid`.
pub async fn wifi_forget(bus: &dyn IwdBus, ssid: &str) -> Result<(), WifiError> {
    let objs = bus.managed_objects().await?;
    let known: Vec<&IwdObject> = objs.iter().filter(|o| o.has(IFACE_KNOWN) && o.str_prop(IFACE_KNOWN, "Name") == Some(ssid)).collect();
    if known.is_empty() {
        return Err(WifiError::NotFound(ssid.to_string()));
    }
    for k in known {
        bus.forget(&k.path).await?;
    }
    Ok(())
}

/// HTTP status, stable code and a message that never contains a passphrase.
pub fn http_error(e: &WifiError) -> (StatusCode, &'static str, String) {
    match e {
        WifiError::NoDevice => (StatusCode::NOT_FOUND, "no_wifi_device", "No Wi-Fi adapter is available.".into()),
        WifiError::NotFound(s) => (StatusCode::NOT_FOUND, "network_not_found", format!("No network named {s:?} is visible or saved. Scan and retry.")),
        WifiError::PassphraseRequired => (StatusCode::UNPROCESSABLE_ENTITY, "passphrase_required", "This network needs a passphrase.".into()),
        WifiError::InvalidPassphrase(m) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_passphrase", (*m).into()),
        WifiError::Unsupported(m) => (StatusCode::UNPROCESSABLE_ENTITY, "unsupported_network", (*m).into()),
        WifiError::Bus(b) => {
            let n = b.name.as_str();
            if n == BUS_UNAVAILABLE || n.ends_with("ServiceUnknown") || n.ends_with("NoServer") {
                (StatusCode::SERVICE_UNAVAILABLE, "wifi_unavailable", "The Wi-Fi service (iwd) is not running.".into())
            } else if n.ends_with("AccessDenied") {
                (StatusCode::FORBIDDEN, "wifi_denied", "The system bus policy does not let this user manage Wi-Fi.".into())
            } else if n.ends_with("iwd.AlreadyConnected") {
                (StatusCode::CONFLICT, "already_connected", "Already connected to this network.".into())
            } else if n.ends_with("iwd.InProgress") || n.ends_with("iwd.Busy") {
                (StatusCode::CONFLICT, "busy", "Wi-Fi is busy with another operation. Retry in a moment.".into())
            } else if n.ends_with("iwd.Aborted") {
                (StatusCode::CONFLICT, "aborted", "The connection attempt was cancelled.".into())
            } else if n.ends_with("iwd.NotFound") {
                (StatusCode::NOT_FOUND, "network_not_found", "iwd no longer sees that network. Scan and retry.".into())
            } else if n.ends_with("iwd.NotSupported") || n.ends_with("iwd.NotConfigured") {
                (StatusCode::UNPROCESSABLE_ENTITY, "unsupported_network", "iwd cannot join this network without more configuration.".into())
            } else if n.ends_with("Agent.Error.Canceled") || n.ends_with("iwd.NoAgent") {
                (StatusCode::UNPROCESSABLE_ENTITY, "passphrase_required", "This network needs a passphrase.".into())
            } else if n.ends_with("iwd.Failed") {
                (StatusCode::BAD_GATEWAY, "connect_failed", "Could not join the network. The passphrase may be wrong or the signal too weak.".into())
            } else {
                (StatusCode::BAD_GATEWAY, "wifi_error", "The Wi-Fi service returned an error.".into())
            }
        }
    }
}

/// The body of `GET /api/v1/os/network`. Wi-Fi trouble never hides the wired state: it shows up
/// as `wifi.available: false` with a reason code.
pub async fn network_report(sys_root: &Path, addrs: &HashMap<String, Vec<IpAddr>>, bus: &dyn IwdBus) -> Value {
    let interfaces = read_interfaces(sys_root, addrs);
    let has_wireless = interfaces.iter().any(|i| i.kind == IfaceKind::Wireless);
    let wifi = match wifi_status(bus).await {
        Ok(s) => json!({ "available": true, "status": s }),
        Err(e) => {
            let (_, code, _) = http_error(&e);
            json!({ "available": false, "reason": code, "adapter_present": has_wireless })
        }
    };
    json!({ "interfaces": interfaces, "wifi": wifi })
}

// ── the real bus ────────────────────────────────────────────────────────────

/// The system-bus implementation. Off Linux there is no iwd; every call reports
/// [`BUS_UNAVAILABLE`].
pub fn system_bus() -> Arc<dyn IwdBus> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(ZbusIwd::new())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Arc::new(NoIwd)
    }
}

#[cfg(not(target_os = "linux"))]
struct NoIwd;

#[cfg(not(target_os = "linux"))]
#[async_trait]
impl IwdBus for NoIwd {
    async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, "iwd is Linux only"))
    }
    async fn ordered_networks(&self, _: &str) -> Result<Vec<(String, i16)>, IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, "iwd is Linux only"))
    }
    async fn scan(&self, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, "iwd is Linux only"))
    }
    async fn connect(&self, _: &str, _: Option<&str>) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, "iwd is Linux only"))
    }
    async fn forget(&self, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, "iwd is Linux only"))
    }
}

#[cfg(target_os = "linux")]
pub use zbus_iwd::ZbusIwd;

#[cfg(target_os = "linux")]
mod zbus_iwd {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
    use zbus::Connection;

    const SERVICE: &str = "net.connman.iwd";
    const AGENT_MANAGER_PATH: &str = "/net/connman/iwd";
    const AGENT_MANAGER_IFACE: &str = "net.connman.iwd.AgentManager";
    const AGENT_PATH: &str = "/org/allternit/iwd_agent";

    type Managed = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

    /// Answers iwd's passphrase request. Registered only while one `Connect` is in flight.
    struct PassphraseAgent {
        passphrase: Arc<StdMutex<Option<String>>>,
    }

    #[zbus::interface(name = "net.connman.iwd.Agent")]
    impl PassphraseAgent {
        fn release(&self) {}

        fn request_passphrase(&self, _network: ObjectPath<'_>) -> zbus::fdo::Result<String> {
            match self.passphrase.lock().ok().and_then(|g| g.clone()) {
                Some(p) => Ok(p),
                None => Err(zbus::fdo::Error::Failed("no passphrase supplied".into())),
            }
        }

        fn cancel(&self, _reason: &str) {}
    }

    pub struct ZbusIwd {
        /// One agent path, so one passphrase connect at a time.
        agent_lock: tokio::sync::Mutex<()>,
    }

    impl ZbusIwd {
        pub fn new() -> Self {
            Self { agent_lock: tokio::sync::Mutex::new(()) }
        }
    }

    fn map_err(e: zbus::Error) -> IwdError {
        if let zbus::Error::MethodError(name, desc, _) = &e {
            return IwdError::new(name.as_str(), desc.clone().unwrap_or_default());
        }
        let s = e.to_string();
        let gone = ["ServiceUnknown", "not provided by any", "No such file", "Connection refused", "NameHasNoOwner"]
            .iter()
            .any(|m| s.contains(m));
        IwdError::new(if gone { BUS_UNAVAILABLE } else { "allternit.BusError" }, s)
    }

    fn prop(v: &OwnedValue) -> Prop {
        match &**v {
            Value::Str(s) => Prop::Str(s.to_string()),
            Value::Bool(b) => Prop::Bool(*b),
            Value::ObjectPath(p) => Prop::Path(p.to_string()),
            _ => Prop::Other,
        }
    }

    #[async_trait]
    impl IwdBus for ZbusIwd {
        async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError> {
            let conn = Connection::system().await.map_err(map_err)?;
            let msg = conn
                .call_method(Some(SERVICE), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
                .await
                .map_err(map_err)?;
            let managed: Managed = msg.body().deserialize().map_err(map_err)?;
            Ok(managed
                .into_iter()
                .map(|(path, ifaces)| IwdObject {
                    path: path.to_string(),
                    interfaces: ifaces
                        .into_iter()
                        .map(|(i, props)| (i, props.iter().map(|(k, v)| (k.clone(), prop(v))).collect()))
                        .collect(),
                })
                .collect())
        }

        async fn ordered_networks(&self, station: &str) -> Result<Vec<(String, i16)>, IwdError> {
            let conn = Connection::system().await.map_err(map_err)?;
            let msg = conn
                .call_method(Some(SERVICE), station, Some(IFACE_STATION), "GetOrderedNetworks", &())
                .await
                .map_err(map_err)?;
            let v: Vec<(OwnedObjectPath, i16)> = msg.body().deserialize().map_err(map_err)?;
            Ok(v.into_iter().map(|(p, s)| (p.to_string(), s)).collect())
        }

        async fn scan(&self, station: &str) -> Result<(), IwdError> {
            let conn = Connection::system().await.map_err(map_err)?;
            conn.call_method(Some(SERVICE), station, Some(IFACE_STATION), "Scan", &()).await.map_err(map_err)?;
            Ok(())
        }

        async fn connect(&self, network: &str, passphrase: Option<&str>) -> Result<(), IwdError> {
            let conn = Connection::system().await.map_err(map_err)?;
            let _one_at_a_time = self.agent_lock.lock().await;
            let agent_path = ObjectPath::try_from(AGENT_PATH).map_err(|e| map_err(e.into()))?;
            if let Some(p) = passphrase {
                let agent = PassphraseAgent { passphrase: Arc::new(StdMutex::new(Some(p.to_string()))) };
                conn.object_server().at(AGENT_PATH, agent).await.map_err(map_err)?;
                if let Err(e) = conn
                    .call_method(Some(SERVICE), AGENT_MANAGER_PATH, Some(AGENT_MANAGER_IFACE), "RegisterAgent", &agent_path)
                    .await
                {
                    let _ = conn.object_server().remove::<PassphraseAgent, _>(AGENT_PATH).await;
                    return Err(map_err(e));
                }
            }
            let res = conn.call_method(Some(SERVICE), network, Some(IFACE_NETWORK), "Connect", &()).await;
            if passphrase.is_some() {
                let _ = conn
                    .call_method(Some(SERVICE), AGENT_MANAGER_PATH, Some(AGENT_MANAGER_IFACE), "UnregisterAgent", &agent_path)
                    .await;
                let _ = conn.object_server().remove::<PassphraseAgent, _>(AGENT_PATH).await;
            }
            res.map(|_| ()).map_err(map_err)
        }

        async fn forget(&self, known_network: &str) -> Result<(), IwdError> {
            let conn = Connection::system().await.map_err(map_err)?;
            conn.call_method(Some(SERVICE), known_network, Some(IFACE_KNOWN), "Forget", &()).await.map_err(map_err)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn props(list: &[(&str, Prop)]) -> HashMap<String, Prop> {
        list.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }
    fn s(v: &str) -> Prop {
        Prop::Str(v.into())
    }
    fn p(v: &str) -> Prop {
        Prop::Path(v.into())
    }

    const STA: &str = "/net/connman/iwd/0/3";

    fn net_obj(path: &str, name: &str, ty: &str, connected: bool, known: Option<&str>) -> IwdObject {
        let mut pr = vec![("Name", s(name)), ("Type", s(ty)), ("Connected", Prop::Bool(connected)), ("Device", p(STA))];
        if let Some(k) = known {
            pr.push(("KnownNetwork", p(k)));
        }
        IwdObject { path: path.into(), interfaces: HashMap::from([(IFACE_NETWORK.to_string(), props(&pr))]) }
    }

    fn known_obj(path: &str, name: &str) -> IwdObject {
        IwdObject { path: path.into(), interfaces: HashMap::from([(IFACE_KNOWN.to_string(), props(&[("Name", s(name)), ("Type", s("psk"))]))]) }
    }

    fn world() -> Vec<IwdObject> {
        let sta = IwdObject {
            path: STA.into(),
            interfaces: HashMap::from([
                (IFACE_DEVICE.to_string(), props(&[("Name", s("wlan0")), ("Powered", Prop::Bool(true))])),
                (
                    IFACE_STATION.to_string(),
                    props(&[("State", s("connected")), ("Scanning", Prop::Bool(false)), ("ConnectedNetwork", p("/n/home"))]),
                ),
            ]),
        };
        vec![
            sta,
            net_obj("/n/home", "Home", "psk", true, Some("/k/home")),
            net_obj("/n/cafe", "Cafe", "open", false, None),
            net_obj("/n/new", "Neighbour", "psk", false, None),
            net_obj("/n/corp", "Corp", "8021x", false, None),
            net_obj("/n/hidden", "", "psk", false, None),
            known_obj("/k/home", "Home"),
            known_obj("/k/old", "OldPlace"),
        ]
    }

    #[derive(Default)]
    struct FakeIwd {
        objects: Vec<IwdObject>,
        ordered: Vec<(String, i16)>,
        calls: Mutex<Vec<String>>,
        connect_err: Option<IwdError>,
        scan_err: Option<IwdError>,
    }

    #[async_trait]
    impl IwdBus for FakeIwd {
        async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError> {
            Ok(self.objects.clone())
        }
        async fn ordered_networks(&self, station: &str) -> Result<Vec<(String, i16)>, IwdError> {
            assert_eq!(station, STA);
            Ok(self.ordered.clone())
        }
        async fn scan(&self, station: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("scan {station}"));
            self.scan_err.clone().map_or(Ok(()), Err)
        }
        async fn connect(&self, network: &str, passphrase: Option<&str>) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("connect {network} pass={}", passphrase.is_some()));
            self.connect_err.clone().map_or(Ok(()), Err)
        }
        async fn forget(&self, known: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("forget {known}"));
            Ok(())
        }
    }

    fn fake() -> FakeIwd {
        FakeIwd {
            objects: world(),
            ordered: vec![
                ("/n/home".into(), -4100),
                ("/n/cafe".into(), -6350),
                ("/n/new".into(), -7000),
                ("/n/corp".into(), -7200),
                ("/n/hidden".into(), -8000),
            ],
            ..Default::default()
        }
    }

    // sysfs

    fn mk(root: &Path, name: &str, files: &[(&str, &str)], dirs: &[&str]) {
        let d = root.join("class/net").join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, c) in files {
            std::fs::write(d.join(f), c).unwrap();
        }
        for sub in dirs {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
    }

    #[test]
    fn reads_interfaces_from_a_fake_sysfs() {
        let t = tempfile::tempdir().unwrap();
        mk(t.path(), "lo", &[("type", "772\n"), ("operstate", "unknown\n"), ("address", "00:00:00:00:00:00\n")], &[]);
        mk(t.path(), "eth0", &[("type", "1\n"), ("operstate", "up\n"), ("address", "52:54:00:12:34:56\n")], &["device"]);
        mk(t.path(), "wlan0", &[("operstate", "down\n"), ("address", "aa:bb:cc:dd:ee:ff\n")], &["device", "wireless"]);
        mk(t.path(), "br0", &[("operstate", "up\n"), ("address", "")], &[]);
        let addrs = HashMap::from([
            ("eth0".to_string(), vec!["10.0.2.15".parse().unwrap(), "fe80::5054:ff:fe12:3456".parse().unwrap()]),
            ("lo".to_string(), vec!["127.0.0.1".parse().unwrap()]),
        ]);
        let ifs = read_interfaces(t.path(), &addrs);
        let names: Vec<_> = ifs.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["br0", "eth0", "wlan0", "lo"], "loopback last, others by name");
        let eth = &ifs[1];
        assert_eq!((eth.kind, eth.operstate.as_str(), eth.mac.as_deref()), (IfaceKind::Wired, "up", Some("52:54:00:12:34:56")));
        assert_eq!(eth.ipv4, ["10.0.2.15"]);
        assert_eq!(eth.ipv6, ["fe80::5054:ff:fe12:3456"]);
        assert_eq!(ifs[2].kind, IfaceKind::Wireless);
        assert_eq!(ifs[0].kind, IfaceKind::Virtual);
        assert_eq!(ifs[0].mac, None, "empty address is no MAC");
        assert_eq!(ifs[3].kind, IfaceKind::Loopback);
        assert_eq!(ifs[3].mac, None, "all-zero MAC is no MAC");
        assert!(read_interfaces(&t.path().join("missing"), &addrs).is_empty());
    }

    // wifi

    #[tokio::test]
    async fn status_names_the_connected_network() {
        let st = wifi_status(&fake()).await.unwrap();
        assert_eq!(st.device, "wlan0");
        assert_eq!(st.state, "connected");
        assert_eq!(st.connected, Some(WifiConnected { ssid: "Home".into(), security: "psk".into() }));
    }

    #[tokio::test]
    async fn no_station_is_no_device() {
        let mut f = fake();
        f.objects.retain(|o| o.path != STA);
        assert_eq!(wifi_status(&f).await.unwrap_err(), WifiError::NoDevice);
        let report = network_report(Path::new("/nonexistent"), &HashMap::new(), &f).await;
        assert_eq!(report["wifi"]["available"], false);
        assert_eq!(report["wifi"]["reason"], "no_wifi_device");
    }

    #[tokio::test]
    async fn scan_results_map_to_networks_in_signal_order() {
        let nets = wifi_networks(&fake()).await.unwrap();
        let view: Vec<_> = nets.iter().map(|n| (n.ssid.as_str(), n.security.as_str(), n.signal_dbm, n.connected, n.known)).collect();
        assert_eq!(
            view,
            [
                ("Home", "psk", -41, true, true),
                ("Cafe", "open", -63, false, false),
                ("Neighbour", "psk", -70, false, false),
                ("Corp", "8021x", -72, false, false),
            ],
            "hidden (empty-name) entries are dropped"
        );
    }

    #[tokio::test]
    async fn scan_in_progress_is_not_an_error() {
        let mut f = fake();
        f.scan_err = Some(IwdError::new("net.connman.iwd.InProgress", "Operation already in progress"));
        wifi_scan(&f).await.unwrap();
        f.scan_err = Some(IwdError::new("net.connman.iwd.Failed", "Operation failed"));
        assert!(matches!(wifi_scan(&f).await, Err(WifiError::Bus(_))));
    }

    #[tokio::test]
    async fn connect_hands_the_passphrase_to_the_agent_only_for_secured_new_networks() {
        let f = fake();
        wifi_connect(&f, "Neighbour", Some("correct horse")).await.unwrap();
        wifi_connect(&f, "Cafe", Some("ignored on open")).await.unwrap();
        wifi_connect(&f, "Home", None).await.unwrap();
        assert_eq!(
            *f.calls.lock().unwrap(),
            ["connect /n/new pass=true", "connect /n/cafe pass=false", "connect /n/home pass=false"]
        );
    }

    #[tokio::test]
    async fn connect_refuses_before_touching_the_bus() {
        let f = fake();
        assert_eq!(wifi_connect(&f, "Neighbour", None).await.unwrap_err(), WifiError::PassphraseRequired);
        assert!(matches!(wifi_connect(&f, "Neighbour", Some("short")).await, Err(WifiError::InvalidPassphrase(_))));
        assert!(matches!(wifi_connect(&f, "Corp", Some("whatever123")).await, Err(WifiError::Unsupported(_))));
        assert_eq!(wifi_connect(&f, "Nowhere", None).await.unwrap_err(), WifiError::NotFound("Nowhere".into()));
        assert!(f.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn passphrase_rules() {
        assert!(check_psk_passphrase("12345678").is_ok());
        assert!(check_psk_passphrase(&"a".repeat(63)).is_ok());
        assert!(check_psk_passphrase(&"a".repeat(64)).is_ok());
        assert!(check_psk_passphrase(&"g".repeat(64)).is_err());
        assert!(check_psk_passphrase(&"a".repeat(65)).is_err());
        assert!(check_psk_passphrase("pässwörd1").is_err());
    }

    #[tokio::test]
    async fn connect_errors_map_to_http_without_the_passphrase() {
        let cases = [
            ("net.connman.iwd.Failed", StatusCode::BAD_GATEWAY, "connect_failed"),
            ("net.connman.iwd.AlreadyConnected", StatusCode::CONFLICT, "already_connected"),
            ("net.connman.iwd.InProgress", StatusCode::CONFLICT, "busy"),
            ("net.connman.iwd.Aborted", StatusCode::CONFLICT, "aborted"),
            ("net.connman.iwd.NotFound", StatusCode::NOT_FOUND, "network_not_found"),
            ("net.connman.iwd.NoAgent", StatusCode::UNPROCESSABLE_ENTITY, "passphrase_required"),
            ("org.freedesktop.DBus.Error.ServiceUnknown", StatusCode::SERVICE_UNAVAILABLE, "wifi_unavailable"),
            (BUS_UNAVAILABLE, StatusCode::SERVICE_UNAVAILABLE, "wifi_unavailable"),
            ("org.freedesktop.DBus.Error.AccessDenied", StatusCode::FORBIDDEN, "wifi_denied"),
            ("something.else", StatusCode::BAD_GATEWAY, "wifi_error"),
        ];
        for (name, status, code) in cases {
            let mut f = fake();
            f.connect_err = Some(IwdError::new(name, "raw iwd text with correct horse in it"));
            let err = wifi_connect(&f, "Neighbour", Some("correct horse")).await.unwrap_err();
            let (st, c, msg) = http_error(&err);
            assert_eq!((st, c), (status, code), "{name}");
            assert!(!msg.contains("correct horse"), "message must not echo bus text or the passphrase");
        }
    }

    #[tokio::test]
    async fn forget_removes_every_saved_profile_with_that_name() {
        let mut f = fake();
        f.objects.push(known_obj("/k/home_open", "Home"));
        wifi_forget(&f, "Home").await.unwrap();
        let mut calls = f.calls.lock().unwrap().clone();
        calls.sort();
        assert_eq!(calls, ["forget /k/home", "forget /k/home_open"]);
        assert_eq!(wifi_forget(&f, "Cafe").await.unwrap_err(), WifiError::NotFound("Cafe".into()));
    }
}
