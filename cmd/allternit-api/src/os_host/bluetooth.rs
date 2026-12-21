//! Bluetooth over bluez on the system bus (`org.bluez`), plan step 139. Reuses the D-Bus value
//! types from `network` (`IwdObject`, `Prop`, `IwdError`); the bus sits behind [`BluezBus`] so tests
//! use a fake. Until bluez is in the userland (plan step 137a) every call reports `unsupported`.
//!
//! Pairing runs bluez's `Device1.Pair` with no agent of our own, so only "just works" devices pair
//! for now (headsets, mice, keyboards that confirm on their side). PIN or passkey entry needs an
//! agent and is a follow-up.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::http::StatusCode;
use serde::Serialize;

use super::network::{IwdError, IwdObject, Prop, BUS_UNAVAILABLE};

pub const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
pub const IFACE_DEVICE: &str = "org.bluez.Device1";

#[async_trait]
pub trait BluezBus: Send + Sync {
    async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError>;
    async fn start_discovery(&self, adapter: &str) -> Result<(), IwdError>;
    async fn stop_discovery(&self, adapter: &str) -> Result<(), IwdError>;
    async fn pair(&self, device: &str) -> Result<(), IwdError>;
    async fn connect(&self, device: &str) -> Result<(), IwdError>;
    async fn remove(&self, adapter: &str, device: &str) -> Result<(), IwdError>;
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BtDevice {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BtState {
    pub powered: bool,
    pub discovering: bool,
    pub devices: Vec<BtDevice>,
}

#[derive(Debug, PartialEq)]
pub enum BtError {
    NoAdapter,
    NotFound(String),
    InvalidAddress,
    Bus(IwdError),
}

impl From<IwdError> for BtError {
    fn from(e: IwdError) -> Self {
        BtError::Bus(e)
    }
}

fn str_prop<'a>(o: &'a IwdObject, iface: &str, name: &str) -> Option<&'a str> {
    match o.interfaces.get(iface)?.get(name)? {
        Prop::Str(s) => Some(s),
        _ => None,
    }
}

fn bool_prop(o: &IwdObject, iface: &str, name: &str) -> bool {
    matches!(o.interfaces.get(iface).and_then(|i| i.get(name)), Some(Prop::Bool(true)))
}

fn adapter(objs: &[IwdObject]) -> Result<&IwdObject, BtError> {
    let mut a: Vec<&IwdObject> = objs.iter().filter(|o| o.interfaces.contains_key(IFACE_ADAPTER)).collect();
    a.sort_by(|x, y| x.path.cmp(&y.path));
    a.into_iter().next().ok_or(BtError::NoAdapter)
}

/// Devices under `adapter`, named devices first by name, then unnamed by address. An unnamed
/// device shows its address, which is what bluez reports as the alias anyway.
fn devices(objs: &[IwdObject], adapter_path: &str) -> Vec<(String, BtDevice)> {
    let prefix = format!("{adapter_path}/");
    let mut out: Vec<(String, BtDevice)> = objs
        .iter()
        .filter(|o| o.path.starts_with(&prefix) && o.interfaces.contains_key(IFACE_DEVICE))
        .filter_map(|o| {
            let address = str_prop(o, IFACE_DEVICE, "Address")?.to_ascii_uppercase();
            let name = str_prop(o, IFACE_DEVICE, "Alias")
                .or_else(|| str_prop(o, IFACE_DEVICE, "Name"))
                .unwrap_or(&address)
                .to_string();
            Some((
                o.path.clone(),
                BtDevice {
                    address,
                    name,
                    paired: bool_prop(o, IFACE_DEVICE, "Paired"),
                    connected: bool_prop(o, IFACE_DEVICE, "Connected"),
                },
            ))
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |d: &BtDevice| (d.name == d.address, d.name.to_lowercase(), d.address.clone());
        key(&a.1).cmp(&key(&b.1))
    });
    out
}

pub fn valid_address(a: &str) -> bool {
    let parts: Vec<&str> = a.split(':').collect();
    parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

pub async fn state(bus: &dyn BluezBus) -> Result<BtState, BtError> {
    let objs = bus.managed_objects().await?;
    let a = adapter(&objs)?;
    Ok(BtState {
        powered: bool_prop(a, IFACE_ADAPTER, "Powered"),
        discovering: bool_prop(a, IFACE_ADAPTER, "Discovering"),
        devices: devices(&objs, &a.path).into_iter().map(|(_, d)| d).collect(),
    })
}

/// Starts discovery and stops it again after `stop_after`.
pub async fn scan(bus: Arc<dyn BluezBus>, stop_after: Duration) -> Result<(), BtError> {
    let objs = bus.managed_objects().await?;
    let path = adapter(&objs)?.path.clone();
    match bus.start_discovery(&path).await {
        Ok(()) => {}
        // Already scanning is fine.
        Err(e) if e.name.ends_with("InProgress") => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    tokio::spawn(async move {
        tokio::time::sleep(stop_after).await;
        let _ = bus.stop_discovery(&path).await;
    });
    Ok(())
}

fn find<'a>(objs: &'a [IwdObject], address: &str) -> Result<(&'a IwdObject, String), BtError> {
    if !valid_address(address) {
        return Err(BtError::InvalidAddress);
    }
    let a = adapter(objs)?;
    let want = address.to_ascii_uppercase();
    devices(objs, &a.path)
        .into_iter()
        .find(|(_, d)| d.address == want)
        .map(|(p, _)| (a, p))
        .ok_or_else(|| BtError::NotFound(want))
}

pub async fn pair(bus: &dyn BluezBus, address: &str, timeout: Duration) -> Result<(), BtError> {
    let objs = bus.managed_objects().await?;
    let (_, path) = find(&objs, address)?;
    match tokio::time::timeout(timeout, bus.pair(&path)).await {
        Err(_) => return Err(BtError::Bus(IwdError::new("allternit.Timeout", "pairing timed out"))),
        Ok(Err(e)) if e.name.ends_with("AlreadyExists") => {}
        Ok(r) => r?,
    }
    // Connecting is best effort: a keyboard that paired but is asleep still counts as paired.
    let _ = bus.connect(&path).await;
    Ok(())
}

pub async fn remove(bus: &dyn BluezBus, address: &str) -> Result<(), BtError> {
    let objs = bus.managed_objects().await?;
    let (a, path) = find(&objs, address)?;
    let ap = a.path.clone();
    bus.remove(&ap, &path).await?;
    Ok(())
}

/// True when the bus or bluez is not there at all.
pub fn is_unsupported(e: &BtError) -> bool {
    match e {
        BtError::NoAdapter => true,
        BtError::Bus(b) => b.name == BUS_UNAVAILABLE || b.name.ends_with("ServiceUnknown") || b.name.ends_with("NoServer"),
        _ => false,
    }
}

pub fn http_error(e: &BtError) -> (StatusCode, &'static str, String) {
    if is_unsupported(e) {
        return (StatusCode::NOT_IMPLEMENTED, "unsupported", "Bluetooth is not available on this device.".into());
    }
    match e {
        BtError::InvalidAddress => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_address", "address must look like AA:BB:CC:DD:EE:FF".into()),
        BtError::NotFound(a) => (StatusCode::NOT_FOUND, "device_not_found", format!("No device {a} is known. Scan and retry.")),
        BtError::NoAdapter => (StatusCode::NOT_IMPLEMENTED, "unsupported", "Bluetooth is not available on this device.".into()),
        BtError::Bus(b) => {
            let n = b.name.as_str();
            if n.ends_with("AccessDenied") || n.ends_with("NotPermitted") {
                (StatusCode::FORBIDDEN, "bluetooth_denied", "The system bus policy does not let this user manage Bluetooth.".into())
            } else if n.ends_with("Timeout") || n.ends_with("AuthenticationTimeout") {
                (StatusCode::GATEWAY_TIMEOUT, "pair_timeout", "The device did not answer in time.".into())
            } else if n.ends_with("InProgress") || n.ends_with("Busy") {
                (StatusCode::CONFLICT, "busy", "Bluetooth is busy with another operation. Retry in a moment.".into())
            } else if n.contains("Authentication") || n.ends_with("ConnectionAttemptFailed") {
                (StatusCode::BAD_GATEWAY, "pair_failed", "The device refused to pair.".into())
            } else if n.ends_with("DoesNotExist") || n.ends_with("NotAvailable") {
                (StatusCode::NOT_FOUND, "device_not_found", "bluez no longer sees that device. Scan and retry.".into())
            } else {
                (StatusCode::BAD_GATEWAY, "bluetooth_error", "The Bluetooth service returned an error.".into())
            }
        }
    }
}

// ── the real bus ────────────────────────────────────────────────────────────

pub fn system_bus() -> Arc<dyn BluezBus> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(zbus_bluez::ZbusBluez)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Arc::new(NoBluez)
    }
}

#[cfg(not(target_os = "linux"))]
struct NoBluez;

#[cfg(not(target_os = "linux"))]
#[async_trait]
impl BluezBus for NoBluez {
    async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, "no system bus on this platform"))
    }
    async fn start_discovery(&self, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, ""))
    }
    async fn stop_discovery(&self, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, ""))
    }
    async fn pair(&self, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, ""))
    }
    async fn connect(&self, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, ""))
    }
    async fn remove(&self, _: &str, _: &str) -> Result<(), IwdError> {
        Err(IwdError::new(BUS_UNAVAILABLE, ""))
    }
}

#[cfg(target_os = "linux")]
mod zbus_bluez {
    use super::*;
    use std::collections::HashMap;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
    use zbus::Connection;

    const SERVICE: &str = "org.bluez";

    type Managed = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

    pub struct ZbusBluez;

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

    async fn call(path: &str, iface: &str, method: &str) -> Result<(), IwdError> {
        let conn = Connection::system().await.map_err(map_err)?;
        conn.call_method(Some(SERVICE), path, Some(iface), method, &()).await.map_err(map_err)?;
        Ok(())
    }

    #[async_trait]
    impl BluezBus for ZbusBluez {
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

        async fn start_discovery(&self, adapter: &str) -> Result<(), IwdError> {
            call(adapter, IFACE_ADAPTER, "StartDiscovery").await
        }

        async fn stop_discovery(&self, adapter: &str) -> Result<(), IwdError> {
            call(adapter, IFACE_ADAPTER, "StopDiscovery").await
        }

        async fn pair(&self, device: &str) -> Result<(), IwdError> {
            call(device, IFACE_DEVICE, "Pair").await
        }

        async fn connect(&self, device: &str) -> Result<(), IwdError> {
            call(device, IFACE_DEVICE, "Connect").await
        }

        async fn remove(&self, adapter: &str, device: &str) -> Result<(), IwdError> {
            let conn = Connection::system().await.map_err(map_err)?;
            let dev = ObjectPath::try_from(device).map_err(|e| map_err(e.into()))?;
            conn.call_method(Some(SERVICE), adapter, Some(IFACE_ADAPTER), "RemoveDevice", &dev).await.map_err(map_err)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn obj(path: &str, iface: &str, props: &[(&str, Prop)]) -> IwdObject {
        let mut interfaces = HashMap::new();
        interfaces.insert(iface.to_string(), props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect());
        IwdObject { path: path.into(), interfaces }
    }

    fn s(v: &str) -> Prop {
        Prop::Str(v.into())
    }

    fn world() -> Vec<IwdObject> {
        vec![
            obj("/org/bluez/hci0", IFACE_ADAPTER, &[("Powered", Prop::Bool(true)), ("Discovering", Prop::Bool(false))]),
            obj("/org/bluez/hci0/dev_11", IFACE_DEVICE, &[("Address", s("11:22:33:44:55:66")), ("Alias", s("Zed Buds")), ("Paired", Prop::Bool(true)), ("Connected", Prop::Bool(true))]),
            obj("/org/bluez/hci0/dev_AA", IFACE_DEVICE, &[("Address", s("aa:bb:cc:dd:ee:ff")), ("Name", s("Arc Mouse"))]),
            obj("/org/bluez/hci0/dev_00", IFACE_DEVICE, &[("Address", s("00:00:00:00:00:01"))]),
            obj("/org/bluez/hci1/dev_99", IFACE_DEVICE, &[("Address", s("99:99:99:99:99:99"))]),
            obj("/org/bluez", "org.bluez.AgentManager1", &[]),
        ]
    }

    #[derive(Default)]
    struct FakeBluez {
        objs: Vec<IwdObject>,
        calls: Mutex<Vec<String>>,
        pair_err: Option<IwdError>,
        down: bool,
    }

    #[async_trait]
    impl BluezBus for FakeBluez {
        async fn managed_objects(&self) -> Result<Vec<IwdObject>, IwdError> {
            if self.down {
                return Err(IwdError::new(BUS_UNAVAILABLE, "no bus"));
            }
            Ok(self.objs.clone())
        }
        async fn start_discovery(&self, a: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("start {a}"));
            Ok(())
        }
        async fn stop_discovery(&self, a: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("stop {a}"));
            Ok(())
        }
        async fn pair(&self, d: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("pair {d}"));
            self.pair_err.clone().map_or(Ok(()), Err)
        }
        async fn connect(&self, d: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("connect {d}"));
            Ok(())
        }
        async fn remove(&self, a: &str, d: &str) -> Result<(), IwdError> {
            self.calls.lock().unwrap().push(format!("remove {a} {d}"));
            Ok(())
        }
    }

    fn fake() -> FakeBluez {
        FakeBluez { objs: world(), ..Default::default() }
    }

    #[tokio::test]
    async fn devices_map_from_managed_objects() {
        let st = state(&fake()).await.unwrap();
        assert!(st.powered && !st.discovering);
        let names: Vec<_> = st.devices.iter().map(|d| (d.name.as_str(), d.address.as_str(), d.paired, d.connected)).collect();
        assert_eq!(
            names,
            vec![
                ("Arc Mouse", "AA:BB:CC:DD:EE:FF", false, false),
                ("Zed Buds", "11:22:33:44:55:66", true, true),
                ("00:00:00:00:00:01", "00:00:00:00:00:01", false, false),
            ]
        );
    }

    #[tokio::test]
    async fn missing_bluez_or_adapter_is_unsupported() {
        let down = FakeBluez { down: true, ..Default::default() };
        let e = state(&down).await.unwrap_err();
        assert!(is_unsupported(&e));
        assert_eq!(http_error(&e).1, "unsupported");
        let none = FakeBluez::default();
        assert_eq!(state(&none).await.unwrap_err(), BtError::NoAdapter);
        assert_eq!(http_error(&BtError::NoAdapter).0, StatusCode::NOT_IMPLEMENTED);
    }

    #[tokio::test]
    async fn pair_finds_the_device_case_insensitively_then_connects() {
        let f = fake();
        pair(&f, "aa:bb:cc:dd:ee:ff", Duration::from_secs(1)).await.unwrap();
        assert_eq!(*f.calls.lock().unwrap(), vec!["pair /org/bluez/hci0/dev_AA", "connect /org/bluez/hci0/dev_AA"]);
        assert_eq!(pair(&f, "zz", Duration::from_secs(1)).await, Err(BtError::InvalidAddress));
        assert_eq!(pair(&f, "99:99:99:99:99:99", Duration::from_secs(1)).await, Err(BtError::NotFound("99:99:99:99:99:99".into())));
    }

    #[tokio::test]
    async fn pair_errors_map_and_already_paired_is_ok() {
        let mut f = fake();
        f.pair_err = Some(IwdError::new("org.bluez.Error.AuthenticationFailed", ""));
        let e = pair(&f, "11:22:33:44:55:66", Duration::from_secs(1)).await.unwrap_err();
        assert_eq!(http_error(&e).1, "pair_failed");
        f.pair_err = Some(IwdError::new("org.bluez.Error.AlreadyExists", ""));
        assert_eq!(pair(&f, "11:22:33:44:55:66", Duration::from_secs(1)).await, Ok(()));
        f.pair_err = Some(IwdError::new("org.bluez.Error.AuthenticationTimeout", ""));
        let e = pair(&f, "11:22:33:44:55:66", Duration::from_secs(1)).await.unwrap_err();
        assert_eq!(http_error(&e).1, "pair_timeout");
    }

    #[tokio::test]
    async fn remove_calls_the_adapter_with_the_device_path() {
        let f = fake();
        remove(&f, "11:22:33:44:55:66").await.unwrap();
        assert_eq!(*f.calls.lock().unwrap(), vec!["remove /org/bluez/hci0 /org/bluez/hci0/dev_11"]);
    }

    #[tokio::test]
    async fn scan_starts_then_stops_discovery() {
        let f = Arc::new(fake());
        scan(f.clone(), Duration::from_millis(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(*f.calls.lock().unwrap(), vec!["start /org/bluez/hci0", "stop /org/bluez/hci0"]);
    }

    #[test]
    fn address_check() {
        assert!(valid_address("AA:bb:00:11:22:33"));
        assert!(!valid_address("AA:bb:00:11:22"));
        assert!(!valid_address("GG:bb:00:11:22:33"));
        assert!(!valid_address("aabbccddeeff"));
    }
}
