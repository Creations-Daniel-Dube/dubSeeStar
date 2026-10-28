//! Découverte Alpaca : UDP 32227 par interface, sonde 10.0.0.1, balayage IPv4 /24.
//! Le S30 Pro ne répond souvent pas en UDP ; le listing repose sur HTTP :32323.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use serde::Deserialize;
use socket2::{Domain, Protocol, Socket, Type};
use tracing::{debug, info, warn};

use super::types::{AlpacaError, AlpacaValue, ConfiguredDevice, ServerDescription};

const DISCOVERY_PORT: u16 = 32227;
const DISCOVERY_MSG: &[u8] = b"alpacadiscovery1";
const ALPACA_PORT: u16 = 32323;
const HOTSPOT_IP: &str = "10.0.0.1";
const UDP_LISTEN: Duration = Duration::from_millis(3000);
const HTTP_CONNECT: Duration = Duration::from_millis(350);
const HTTP_TIMEOUT: Duration = Duration::from_millis(900);
const HTTP_CONCURRENCY: usize = 48;
const MAX_SLASH24: usize = 6;

#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    pub ip: String,
    pub port: u16,
    pub label: String,
    pub devices: Vec<ConfiguredDevice>,
    pub via: &'static str,
}

#[derive(Clone, Copy)]
struct LocalV4 {
    ip: Ipv4Addr,
    netmask: Ipv4Addr,
    broadcast: Ipv4Addr,
}

/// Découverte : UDP 32227 (chaque interface IPv4) + sonde `10.0.0.1` + IP fournie
/// + balayage HTTP des /24 locales sur `/management/v1/configureddevices:32323`.
/// Une réponse UDP sans JSON Alpaca compte quand même comme candidat (port 32323).
pub async fn discover(extra_ip: Option<&str>) -> Vec<DiscoveredDevice> {
    let nets = local_ipv4_networks();
    info!(
        "Interfaces IPv4 : {}",
        nets.iter()
            .map(|n| format!("{}/{}", n.ip, prefix_len(n.netmask)))
            .collect::<Vec<_>>()
            .join(", ")
    );

    let mut candidates: BTreeSet<(String, u16)> = BTreeSet::new();
    candidates.insert((HOTSPOT_IP.to_string(), ALPACA_PORT));
    if let Some(ip) = extra_ip.and_then(normalize_ipv4) {
        candidates.insert((ip, ALPACA_PORT));
    }
    for host in slash24_scan_hosts(&nets) {
        candidates.insert((host.to_string(), ALPACA_PORT));
    }

    let nets_udp = nets.clone();
    let udp_task = tokio::task::spawn_blocking(move || udp_discovery_from_interfaces(&nets_udp));

    let http = match probe_http_client() {
        Ok(c) => c,
        Err(err) => {
            warn!("Client HTTP de sonde : {err}");
            return Vec::new();
        }
    };

    let mut found = probe_all(http.clone(), candidates, "balayage HTTP :32323").await;

    match udp_task.await {
        Ok(Ok(udp_hits)) => {
            let extra: BTreeSet<(String, u16)> = udp_hits
                .into_iter()
                .filter(|(ip, port)| !found.iter().any(|d| d.ip == *ip && d.port == *port))
                .collect();
            if !extra.is_empty() {
                let udp_found = probe_all(http, extra, "UDP 32227").await;
                for d in udp_found {
                    merge(&mut found, d);
                }
            }
        }
        Ok(Err(err)) => warn!("Découverte UDP : {err}"),
        Err(err) => warn!("Tâche UDP : {err}"),
    }

    info!("Découverte : {} appareil(s)", found.len());
    found
}

#[allow(dead_code)]
pub async fn probe_http(ip: &str, port: u16) -> Result<DiscoveredDevice, AlpacaError> {
    let http = probe_http_client()?;
    probe_one(&http, ip, port, "HTTP /management").await
}

fn probe_http_client() -> Result<reqwest::Client, AlpacaError> {
    reqwest::Client::builder()
        .connect_timeout(HTTP_CONNECT)
        .timeout(HTTP_TIMEOUT)
        .pool_max_idle_per_host(0)
        .tcp_nodelay(true)
        .no_proxy()
        .build()
        .map_err(|e| AlpacaError::Other(e.to_string()))
}

async fn probe_all(
    http: reqwest::Client,
    candidates: BTreeSet<(String, u16)>,
    via: &'static str,
) -> Vec<DiscoveredDevice> {
    let total = candidates.len();
    debug!("Sonde HTTP de {total} adresse(s) ({via})");
    let mut set = tokio::task::JoinSet::new();
    let mut iter = candidates.into_iter();
    let mut found = Vec::new();

    while set.len() < HTTP_CONCURRENCY {
        let Some((ip, port)) = iter.next() else {
            break;
        };
        spawn_probe(&mut set, http.clone(), ip, port, via);
    }

    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(Ok(device)) => merge(&mut found, device),
            Ok(Err(_)) => {}
            Err(err) => debug!("sondage annulé : {err}"),
        }
        if let Some((ip, port)) = iter.next() {
            spawn_probe(&mut set, http.clone(), ip, port, via);
        }
    }
    found
}

fn spawn_probe(
    set: &mut tokio::task::JoinSet<Result<DiscoveredDevice, AlpacaError>>,
    http: reqwest::Client,
    ip: String,
    port: u16,
    via: &'static str,
) {
    set.spawn(async move { probe_one(&http, &ip, port, via).await });
}

async fn probe_one(
    http: &reqwest::Client,
    ip: &str,
    port: u16,
    via: &'static str,
) -> Result<DiscoveredDevice, AlpacaError> {
    let url = format!("http://{ip}:{port}/management/v1/configureddevices");
    let resp = http
        .get(&url)
        .query(&[("ClientID", "7"), ("ClientTransactionID", "1")])
        .send()
        .await
        .map_err(|e| AlpacaError::Unreachable(e.without_url().to_string()))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| AlpacaError::Unreachable(e.without_url().to_string()))?;
    if !status.is_success() {
        return Err(AlpacaError::Http {
            status: status.as_u16(),
            message: text.chars().take(200).collect(),
        });
    }
    let parsed: AlpacaValue<Vec<ConfiguredDevice>> = serde_json::from_str(&text)
        .map_err(|e| AlpacaError::Decode(e.to_string()))?;
    if parsed.error_number != 0 {
        return Err(AlpacaError::Device {
            code: parsed.error_number,
            message: parsed.error_message,
        });
    }
    let devices = parsed.value;
    let label = server_name(http, ip, port)
        .await
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.device_type.eq_ignore_ascii_case("telescope"))
                .map(|d| d.device_name.clone())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            devices
                .first()
                .map(|d| d.device_name.clone())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| format!("Alpaca {ip}"));
    Ok(DiscoveredDevice {
        ip: ip.to_string(),
        port,
        label,
        devices,
        via,
    })
}

async fn server_name(http: &reqwest::Client, ip: &str, port: u16) -> Option<String> {
    let url = format!("http://{ip}:{port}/management/v1/description");
    let resp = http
        .get(&url)
        .query(&[("ClientID", "7"), ("ClientTransactionID", "2")])
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: AlpacaValue<ServerDescription> = resp.json().await.ok()?;
    if parsed.error_number != 0 {
        return None;
    }
    let name = parsed.value.server_name.trim();
    if name.is_empty() {
        None
    } else if parsed.value.manufacturer_version.trim().is_empty() {
        Some(name.to_string())
    } else {
        Some(format!(
            "{} {}",
            name,
            parsed.value.manufacturer_version.trim()
        ))
    }
}

fn local_ipv4_networks() -> Vec<LocalV4> {
    let mut out = Vec::new();
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return out;
    };
    for iface in ifaces {
        if iface.is_loopback() {
            continue;
        }
        let if_addrs::IfAddr::V4(v4) = iface.addr else {
            continue;
        };
        if v4.ip.is_link_local() || v4.ip.is_unspecified() || v4.ip.is_multicast() {
            continue;
        }
        let broadcast = v4
            .broadcast
            .unwrap_or_else(|| directed_broadcast(v4.ip, v4.netmask));
        out.push(LocalV4 {
            ip: v4.ip,
            netmask: v4.netmask,
            broadcast,
        });
    }
    out
}

fn slash24_scan_hosts(nets: &[LocalV4]) -> Vec<Ipv4Addr> {
    let mut bases: BTreeSet<u32> = BTreeSet::new();
    for net in nets {
        bases.insert(slash24_base(net.ip));
        if bases.len() >= MAX_SLASH24 {
            break;
        }
    }
    let mut hosts = Vec::new();
    for base in bases {
        hosts.extend(slash24_hosts(Ipv4Addr::from(base)));
    }
    hosts
}

fn slash24_base(ip: Ipv4Addr) -> u32 {
    u32::from(ip) & 0xFFFF_FF00
}

/// Hôtes 1–254 du /24 contenant `ip` (exclut .0 et .255).
fn slash24_hosts(ip: Ipv4Addr) -> Vec<Ipv4Addr> {
    let base = slash24_base(ip);
    (1u32..255).map(|n| Ipv4Addr::from(base | n)).collect()
}

fn directed_broadcast(ip: Ipv4Addr, netmask: Ipv4Addr) -> Ipv4Addr {
    let ip_u = u32::from(ip);
    let mask = u32::from(netmask);
    Ipv4Addr::from((ip_u & mask) | !mask)
}

fn prefix_len(netmask: Ipv4Addr) -> u32 {
    u32::from(netmask).count_ones()
}

fn normalize_ipv4(raw: &str) -> Option<String> {
    let stripped = raw
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let host = stripped.split('/').next().unwrap_or(stripped);
    let host = if let Some((h, p)) = host.rsplit_once(':') {
        if p.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            host
        }
    } else {
        host
    };
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => Some(v4.to_string()),
        Ok(IpAddr::V6(_)) => None,
        Err(_) if host.chars().all(|c| c.is_ascii_digit() || c == '.') => Some(host.to_string()),
        Err(_) => None,
    }
}

fn udp_discovery_from_interfaces(nets: &[LocalV4]) -> Result<Vec<(String, u16)>, AlpacaError> {
    let mut sockets: Vec<std::net::UdpSocket> = Vec::new();

    if let Some(s) = bind_udp_probe(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST) {
        sockets.push(s);
    }
    for net in nets {
        if let Some(s) = bind_udp_probe(net.ip, net.broadcast) {
            sockets.push(s);
        }
    }
    if sockets.is_empty() {
        return Err(AlpacaError::Other(
            "aucun socket UDP de découverte n’a pu être ouvert".into(),
        ));
    }

    let multicast = Ipv4Addr::new(239, 255, 255, 250);
    for s in &sockets {
        let _ = s.send_to(DISCOVERY_MSG, (Ipv4Addr::BROADCAST, DISCOVERY_PORT));
        let _ = s.send_to(DISCOVERY_MSG, (multicast, DISCOVERY_PORT));
    }
    for net in nets {
        for s in &sockets {
            let _ = s.send_to(DISCOVERY_MSG, (net.broadcast, DISCOVERY_PORT));
        }
    }
    std::thread::sleep(Duration::from_millis(120));
    for s in &sockets {
        let _ = s.send_to(DISCOVERY_MSG, (Ipv4Addr::BROADCAST, DISCOVERY_PORT));
        for net in nets {
            let _ = s.send_to(DISCOVERY_MSG, (net.broadcast, DISCOVERY_PORT));
        }
    }

    let deadline = Instant::now() + UDP_LISTEN;
    let mut buf = [0u8; 1024];
    let mut found: Vec<(String, u16)> = Vec::new();
    while Instant::now() < deadline {
        let mut any = false;
        for s in &sockets {
            match s.recv_from(&mut buf) {
                Ok((n, addr)) => {
                    any = true;
                    let port = parse_discovery_port(&buf[..n]);
                    let ip = match addr.ip() {
                        IpAddr::V4(v4) => v4.to_string(),
                        IpAddr::V6(_) => continue,
                    };
                    if found.iter().any(|(i, p)| i == &ip && *p == port) {
                        continue;
                    }
                    debug!("UDP 32227 réponse {ip}:{port} ({} octets)", n);
                    found.push((ip, port));
                }
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        || err.kind() == std::io::ErrorKind::TimedOut => {}
                Err(err) => debug!("recv UDP : {err}"),
            }
        }
        if !any {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    Ok(found)
}

fn bind_udp_probe(local: Ipv4Addr, directed_bcast: Ipv4Addr) -> Option<std::net::UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    let _ = socket.set_reuse_address(true);
    let _ = socket.set_broadcast(true);
    let _ = socket.set_nonblocking(true);
    socket
        .bind(&SocketAddr::from(SocketAddrV4::new(local, 0)).into())
        .ok()?;
    let udp: std::net::UdpSocket = socket.into();
    let _ = udp.set_broadcast(true);
    let _ = udp.set_nonblocking(true);
    let multicast = Ipv4Addr::new(239, 255, 255, 250);
    let _ = udp.join_multicast_v4(&multicast, &local);
    let _ = udp.send_to(DISCOVERY_MSG, (directed_bcast, DISCOVERY_PORT));
    Some(udp)
}

/// Port Alpaca annoncé, ou 32323 si le firmware n’envoie pas le JSON standard.
fn parse_discovery_port(bytes: &[u8]) -> u16 {
    let payload = String::from_utf8_lossy(bytes);
    let json = payload.trim().trim_end_matches('\0');
    if json.is_empty() {
        return ALPACA_PORT;
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
        if let Some(p) = v.get("AlpacaPort").and_then(json_port) {
            return p;
        }
        if let Some(obj) = v.as_object() {
            for (k, val) in obj {
                if k.eq_ignore_ascii_case("alpacaport") {
                    if let Some(p) = json_port(val) {
                        return p;
                    }
                }
            }
        }
    }
    #[derive(Deserialize)]
    struct Reply {
        #[serde(rename = "AlpacaPort")]
        alpaca_port: Option<u16>,
    }
    serde_json::from_str::<Reply>(json)
        .ok()
        .and_then(|r| r.alpaca_port)
        .unwrap_or(ALPACA_PORT)
}

fn json_port(v: &serde_json::Value) -> Option<u16> {
    v.as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash24_excludes_network_and_broadcast() {
        let hosts = slash24_hosts("192.168.15.113".parse().unwrap());
        assert_eq!(hosts.len(), 254);
        assert_eq!(hosts[0], Ipv4Addr::new(192, 168, 15, 1));
        assert_eq!(*hosts.last().unwrap(), Ipv4Addr::new(192, 168, 15, 254));
        assert!(hosts.contains(&Ipv4Addr::new(192, 168, 15, 113)));
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 15, 0)));
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 15, 255)));
    }

    #[test]
    fn discovery_json_optional() {
        assert_eq!(parse_discovery_port(b""), 32323);
        assert_eq!(parse_discovery_port(b"not json"), 32323);
        assert_eq!(
            parse_discovery_port(br#"{"AlpacaPort":11111}"#),
            11111
        );
        assert_eq!(
            parse_discovery_port(br#"{"alpacaport":"32323"}"#),
            32323
        );
        assert_eq!(parse_discovery_port(b"alpacadiscovery1"), 32323);
    }

    #[test]
    fn normalize_strips_url() {
        assert_eq!(
            normalize_ipv4("http://192.168.15.113:32323/"),
            Some("192.168.15.113".into())
        );
        assert_eq!(normalize_ipv4("10.0.0.1"), Some("10.0.0.1".into()));
        assert_eq!(normalize_ipv4("::1"), None);
    }
}
