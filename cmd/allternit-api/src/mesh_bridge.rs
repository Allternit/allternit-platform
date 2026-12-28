//! Reaching computers on the Allternit mesh (ACI P4 remote computers).
//!
//! The API can't route to tailnet addresses itself: the mesh runs in
//! userspace (`mesh-node`, tsnet). Desktop main owns the mesh and, on
//! request, starts `mesh-node --reverse <target>`, which listens on a
//! loopback port and dials the tailnet target per connection. This module
//! asks main for that loopback address over a local endpoint
//! (`ALLTERNIT_MESH_BRIDGE_URL`), authenticated with the API's spawn-time
//! desktop secret, which both processes share.

use std::net::Ipv4Addr;
use std::num::NonZeroU16;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Computers on remote machines paired over Fabric Transport.
pub const FABRIC_PROVIDER: &str = "fabric";
/// Where a node exposes its VNC server on the tailnet.
pub const NODE_VNC_PORT: u16 = 5900;

#[derive(Deserialize)]
struct BridgeReply {
    address: String,
}

/// `host:port` must be a tailnet address (100.64.0.0/10) — the bridge only
/// dials the mesh, never arbitrary hosts.
pub fn is_mesh_target(target: &str) -> bool {
    let Some((host, port)) = target.rsplit_once(':') else { return false };
    if port.parse::<u16>().is_err() {
        return false;
    }
    host.parse::<Ipv4Addr>().is_ok_and(is_mesh_ip)
}

fn is_mesh_ip(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..=127).contains(&b)
}

/// The bridge's base URL and the secret it asks for.
fn bridge() -> Option<(String, String)> {
    let base = std::env::var("ALLTERNIT_MESH_BRIDGE_URL").ok().filter(|s| !s.is_empty())?;
    let secret = std::env::var("ALLTERNIT_DESKTOP_ACCESS_TOKEN").unwrap_or_default();
    Some((base.trim_end_matches('/').to_string(), secret))
}

/// This Mac's own screen node on the mesh (`ws.direct` in view status).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenAddress {
    host: Ipv4Addr,
    port: NonZeroU16,
}

/// Where Desktop's screen node answers now. `None` while it is not up.
pub(crate) async fn screen_address() -> Option<ScreenAddress> {
    let (base, secret) = bridge()?;
    let reply = crate::computer_ws::stream::loopback_client()?
        .get(format!("{base}/mesh/screen"))
        .header("x-allternit-desktop-access-token", secret)
        // View status waits for this. The limit covers the body too.
        .timeout(Duration::from_millis(300))
        .send()
        .await
        .ok()?;
    if reply.status().as_u16() != 200 {
        return None;
    }
    parse_screen_address(&reply.bytes().await.ok()?)
}

pub(crate) fn parse_screen_address(body: &[u8]) -> Option<ScreenAddress> {
    serde_json::from_slice::<ScreenAddress>(body).ok().filter(|address| is_mesh_ip(address.host))
}

/// A loopback `127.0.0.1:port` that reaches `target` on the mesh.
pub async fn loopback_for(target: &str) -> Result<String, String> {
    if !is_mesh_target(target) {
        return Err(format!("{target} is not a mesh address"));
    }
    let (base, secret) = bridge().ok_or("the mesh isn't available here (no mesh bridge)")?;
    let reply = crate::net_client::client()
        .post(format!("{base}/mesh/tcp"))
        .header("x-allternit-desktop-access-token", secret)
        .json(&serde_json::json!({ "target": target }))
        .timeout(Duration::from_secs(90))
        .send()
        .await
        .map_err(|e| format!("mesh bridge unreachable: {e}"))?;
    if !reply.status().is_success() {
        let status = reply.status();
        let body = reply.text().await.unwrap_or_default();
        return Err(format!("mesh bridge returned {status}: {}", body.chars().take(200).collect::<String>()));
    }
    let BridgeReply { address } = reply.json().await.map_err(|e| format!("bad mesh bridge reply: {e}"))?;
    Ok(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tailnet_targets() {
        assert!(is_mesh_target("100.64.0.7:5900"));
        assert!(is_mesh_target("100.127.255.1:5900"));
        assert!(!is_mesh_target("100.128.0.1:5900"));
        assert!(!is_mesh_target("10.0.0.5:5900"));
        assert!(!is_mesh_target("example.com:5900"));
        assert!(!is_mesh_target("100.64.0.7"));
    }

    #[test]
    fn a_screen_address_is_a_mesh_ip_and_a_real_port() {
        assert!(parse_screen_address(br#"{"host":"100.64.0.7","port":8478}"#).is_some());
        for refused in [
            r#"{"host":"127.0.0.1","port":8478}"#,
            r#"{"host":"100.128.0.1","port":8478}"#,
            r#"{"host":"mac.example.com","port":8478}"#,
            r#"{"host":"100.64.0.7","port":0}"#,
            r#"{"host":"100.64.0.7","port":70000}"#,
            r#"{"host":"100.64.0.7"}"#,
        ] {
            assert_eq!(parse_screen_address(refused.as_bytes()), None, "{refused}");
        }
    }
}
