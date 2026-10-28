use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use serde::Deserialize;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::time::timeout;
use tracing::{debug, info, warn};

use super::client::AlpacaClient;
use super::types::{AlpacaError, ConfiguredDevice};

const DISCOVERY_PORT: u16 = 32227;
const DISCOVERY_MSG: &[u8] = b"alpacadiscovery1";
const ALPACA_PORT: u16 = 32323;
const HOTSPOT_IP: &str = "10.0.0.1";

#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    pub ip: String,
    pub port: u16,
    pub label: String,
    pub devices: Vec<ConfiguredDevice>,
    pub via: &'static str,
}

#[derive(Deserialize)]
struct DiscoveryReply {
    #[serde(rename = "AlpacaPort")]
    alpaca_port: Option<u16>,
}

/// Découverte : UDP 32227 (broadcast + multicast) puis sonde HTTP `10.0.0.1:32323`.
/// L’appelant peut aussi passer une IP mémorisée à sondée en plus.
pub async fn discover(extra_ip: Option<&str>) -> Vec<DiscoveredDevice> {
    let mut found: Vec<DiscoveredDevice> = Vec::new();

    match timeout(Duration::from_millis(2200), udp_discovery()).await {
        Ok(Ok(list)) => {
            for d in list {
                merge(&mut found, d);
            }
        }
        Ok(Err(err)) => warn!("Découverte UDP : {err}"),
        Err(_) => debug!("Découverte UDP : délai dépassé (fréquent sur SeeStar S30 Pro)"),
    }

    for (ip, via) in extra_probe_targets(extra_ip) {
        match probe_http(&ip, ALPACA_PORT).await {
            Ok(d) => {
                let mut d = d;
                d.via = via;
                merge(&mut found, d);
            }
            Err(err) => debug!("Sonde {ip}:{ALPACA_PORT} ({via}) : {err}"),
        }
    }

    info!("Découverte : {} appareil(s)", found.len());
    found
}

fn extra_probe_targets(extra_ip: Option<&str>) -> Vec<(String, &'static str)> {
    let mut out = vec![(HOTSPOT_IP.to_string(), "sonde hotspot 10.0.0.1")];
    if let Some(ip) = extra_ip {
        let ip = ip.trim();
        if !ip.is_empty() && ip != HOTSPOT_IP {
            out.push((ip.to_string(), "dernière IP connue"));
        }
    }
    out
}

pub async fn probe_http(ip: &str, port: u16) -> Result<DiscoveredDevice, AlpacaError> {
    let client = AlpacaClient::new(ip, port)?;
    let devices = client.configured_devices().await?;
    let desc = client.server_description().await.ok();
    let name = desc
        .as_ref()
        .map(|d| d.server_name.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.device_type.eq_ignore_ascii_case("telescope"))
                .map(|d| d.device_name.clone())
        })
        .unwrap_or_else(|| format!("Alpaca {ip}"));
    Ok(DiscoveredDevice {
        ip: ip.to_string(),
        port,
        label: name,
        devices,
        via: "HTTP /management",
    })
}

async fn udp_discovery() -> Result<Vec<DiscoveredDevice>, AlpacaError> {
    tokio::task::spawn_blocking(udp_discovery_blocking)
        .await
        .map_err(|e| AlpacaError::Other(format!("tâche UDP : {e}")))?
}

fn udp_discovery_blocking() -> Result<Vec<DiscoveredDevice>, AlpacaError> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|e| AlpacaError::Other(format!("socket UDP : {e}")))?;
    socket
        .set_reuse_address(true)
        .map_err(|e| AlpacaError::Other(e.to_string()))?;
    socket
        .set_broadcast(true)
        .map_err(|e| AlpacaError::Other(e.to_string()))?;
    socket
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|e| AlpacaError::Other(e.to_string()))?;
    socket
        .bind(&SocketAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).into())
        .map_err(|e| AlpacaError::Other(format!("bind UDP : {e}")))?;

    let targets = [
        SocketAddr::from(SocketAddrV4::new(Ipv4Addr::BROADCAST, DISCOVERY_PORT)),
        SocketAddr::from(SocketAddrV4::new(
            Ipv4Addr::new(239, 255, 255, 250),
            DISCOVERY_PORT,
        )),
    ];
    for t in targets {
        let _ = socket.send_to(DISCOVERY_MSG, &t.into());
    }

    let socket: std::net::UdpSocket = socket.into();
    let deadline = Instant::now() + Duration::from_millis(1800);
    let mut buf = [0u8; 1024];
    let mut found = Vec::new();
    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, addr)) => {
                let payload = String::from_utf8_lossy(&buf[..n]);
                let json = payload.trim().trim_end_matches('\0');
                let port = serde_json::from_str::<DiscoveryReply>(json)
                    .ok()
                    .and_then(|r| r.alpaca_port)
                    .unwrap_or(ALPACA_PORT);
                let ip = match addr {
                    SocketAddr::V4(v4) => v4.ip().to_string(),
                    SocketAddr::V6(v6) => v6.ip().to_string(),
                };
                if found.iter().any(|(i, p): &(String, u16)| i == &ip && *p == port) {
                    continue;
                }
                found.push((ip, port));
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(err) => {
                debug!("recv UDP : {err}");
                break;
            }
        }
    }

    Ok(found
        .into_iter()
        .map(|(ip, port)| DiscoveredDevice {
            ip,
            port,
            label: "Alpaca (UDP)".into(),
            devices: Vec::new(),
            via: "UDP 32227",
        })
        .collect())
}

fn merge(list: &mut Vec<DiscoveredDevice>, device: DiscoveredDevice) {
    if let Some(existing) = list
        .iter_mut()
        .find(|d| d.ip == device.ip && d.port == device.port)
    {
        if existing.devices.is_empty() && !device.devices.is_empty() {
            existing.devices = device.devices;
            existing.label = device.label;
            existing.via = device.via;
        }
        return;
    }
    list.push(device);
}
