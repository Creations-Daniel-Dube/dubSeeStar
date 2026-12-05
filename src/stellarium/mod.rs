//! Client Stellarium Remote Control (HTTP, port 8090 par défaut).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

pub const DEFAULT_PORT: u16 = 8090;

#[derive(Debug, Error)]
pub enum StellariumError {
    #[error("Stellarium Remote Control injoignable ({0}). Activez le plugin Remote Control (Auto-start) dans Stellarium.")]
    Unreachable(String),
    #[error("Stellarium : {0}")]
    Http(String),
    #[error("Aucun objet sélectionné dans Stellarium.")]
    NoSelection,
    #[error("Coordonnées Stellarium illisibles.")]
    BadCoords,
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone)]
pub struct SkyObject {
    pub name: String,
    pub ra_hours: f64,
    pub dec_deg: f64,
    pub above_horizon: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StellariumState {
    Offline,
    Starting,
    Ready,
}

pub struct StellariumClient {
    http: reqwest::Client,
    base: String,
}

impl StellariumClient {
    pub fn new(host: &str, port: u16) -> Result<Self, StellariumError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .no_proxy()
            .build()
            .map_err(|e| StellariumError::Other(e.to_string()))?;
        let _ = port;
        Ok(Self {
            http,
            base: format!("http://{host}:{port}"),
        })
    }

    pub async fn ping(&self) -> Result<(), StellariumError> {
        let url = format!("{}/api/main/status", self.base);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| StellariumError::Unreachable(e.without_url().to_string()))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(StellariumError::Http(format!("HTTP {}", resp.status())))
        }
    }

    pub async fn selection(&self) -> Result<SkyObject, StellariumError> {
        let url = format!("{}/api/objects/info", self.base);
        let resp = self
            .http
            .get(&url)
            .query(&[("format", "json")])
            .send()
            .await
            .map_err(|e| StellariumError::Unreachable(e.without_url().to_string()))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| StellariumError::Http(e.to_string()))?;
        if !status.is_success() {
            return Err(StellariumError::Http(format!("HTTP {status}: {text}")));
        }
        parse_object_info(&text)
    }

    pub async fn focus(&self, target: &str) -> Result<(), StellariumError> {
        let url = format!("{}/api/main/focus", self.base);
        let resp = self
            .http
            .post(&url)
            .form(&[("target", target), ("mode", "center")])
            .send()
            .await
            .map_err(|e| StellariumError::Unreachable(e.without_url().to_string()))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(StellariumError::Http(body))
        }
    }

    /// Centre la vue Stellarium sur AD (heures) / Déc (degrés) J2000.
    pub async fn sync_view(&self, ra_hours: f64, dec_deg: f64) -> Result<(), StellariumError> {
        let alpha = ra_hours.to_radians() * 15.0;
        let delta = dec_deg.to_radians();
        let x = delta.cos() * alpha.cos();
        let y = delta.cos() * alpha.sin();
        let z = delta.sin();
        let j2000 = format!("[{x:.10},{y:.10},{z:.10}]");
        let url = format!("{}/api/main/view", self.base);
        let resp = self
            .http
            .post(&url)
            .form(&[("j2000", j2000.as_str())])
            .send()
            .await
            .map_err(|e| StellariumError::Unreachable(e.without_url().to_string()))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(StellariumError::Http(body))
        }
    }
}

fn parse_object_info(text: &str) -> Result<SkyObject, StellariumError> {
    let v: Value = serde_json::from_str(text)
        .map_err(|e| StellariumError::Http(format!("JSON : {e}")))?;
    if v.get("found") == Some(&Value::Bool(false)) {
        return Err(StellariumError::NoSelection);
    }
    let name = v
        .get("localized-name")
        .or_else(|| v.get("name"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() && v.get("ra").is_none() && v.get("raJ2000").is_none() {
        return Err(StellariumError::NoSelection);
    }
    let ra_raw = first_f64(&v, &["raJ2000", "ra"]).ok_or(StellariumError::BadCoords)?;
    let dec_raw = first_f64(&v, &["decJ2000", "dec"]).ok_or(StellariumError::BadCoords)?;
    let (ra_hours, dec_deg) = normalize_radec(ra_raw, dec_raw);
    let above_horizon = v.get("above-horizon").and_then(|x| x.as_bool());
    Ok(SkyObject {
        name: if name.is_empty() {
            "Objet sélectionné".into()
        } else {
            name
        },
        ra_hours,
        dec_deg,
        above_horizon,
    })
}

fn first_f64(v: &Value, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(n) = v.get(*k).and_then(|x| x.as_f64()) {
            return Some(n);
        }
    }
    None
}

/// Stellarium mélange radians et degrés selon les versions / champs.
fn normalize_radec(ra: f64, dec: f64) -> (f64, f64) {
    let tau = std::f64::consts::TAU;
    let half_pi = std::f64::consts::FRAC_PI_2;
    if ra.abs() <= tau + 0.05 && dec.abs() <= half_pi + 0.05 {
        (ra.to_degrees() / 15.0, dec.to_degrees())
    } else if ra.abs() > 24.0 {
        (ra / 15.0, dec)
    } else {
        // AD déjà en heures
        (ra, dec)
    }
}

/// Chemins Windows / Linux usuels + chemin configuré.
pub fn resolve_executable(configured: &str) -> Option<PathBuf> {
    let cleaned = strip_path_quotes(configured);
    if !cleaned.is_empty() {
        let p = PathBuf::from(&cleaned);
        if p.is_file() {
            return Some(p);
        }
    }
    candidate_paths().into_iter().find(|p| p.is_file())
}

/// Enlève guillemets / espaces copiés depuis l’Explorateur Windows.
fn strip_path_quotes(s: &str) -> String {
    let t = s.trim();
    let t = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
        .unwrap_or(t);
    t.trim().to_string()
}

fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let local = std::env::var_os("LocalAppData").map(PathBuf::from);
        for root in [pf, pf86, local].into_iter().flatten() {
            out.push(root.join("Stellarium").join("stellarium.exe"));
        }
        out.push(PathBuf::from(r"C:\Program Files\Stellarium\stellarium.exe"));
        out.push(PathBuf::from(r"C:\Program Files (x86)\Stellarium\stellarium.exe"));
        out.push(PathBuf::from(r"D:\Program Files\Stellarium\stellarium.exe"));
        out.push(PathBuf::from(r"D:\Program Files (x86)\Stellarium\stellarium.exe"));
    }
    #[cfg(not(windows))]
    {
        out.push(PathBuf::from("/usr/bin/stellarium"));
        out.push(PathBuf::from("/usr/local/bin/stellarium"));
        if let Some(home) = std::env::var_os("HOME") {
            out.push(PathBuf::from(home).join(".local/bin/stellarium"));
        }
    }
    out
}

pub fn launch(exe: &Path) -> Result<(), StellariumError> {
    Command::new(exe)
        .spawn()
        .map(|_| ())
        .map_err(|e| StellariumError::Other(format!("Lancement Stellarium : {e}")))
}

/// Ferme les processus Stellarium (nécessaire après activation du plugin).
pub fn terminate_stellarium_processes() {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/IM", "stellarium.exe", "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("pkill")
            .args(["-x", "stellarium"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[derive(Debug, Clone)]
pub struct RemoteControlPatch {
    pub path: PathBuf,
    /// `true` si le fichier a été modifié (Stellarium doit être relancé).
    pub changed: bool,
}

/// Charge le plugin Remote Control au démarrage + `autostart` du serveur HTTP.
pub fn ensure_remote_control_autostart() -> Option<RemoteControlPatch> {
    let path = stellarium_config_ini()?;
    let Ok(text) = std::fs::read_to_string(&path) else {
        return None;
    };
    if remote_control_fully_enabled(&text) {
        return Some(RemoteControlPatch {
            path,
            changed: false,
        });
    }
    let backup = path.with_extension("ini.bak-dubseestar");
    let _ = std::fs::copy(&path, &backup);
    let updated = patch_remote_control_ini(&text);
    if std::fs::write(&path, &updated).is_ok() {
        Some(RemoteControlPatch {
            path,
            changed: true,
        })
    } else {
        None
    }
}

fn ini_flag_true(line: &str, key: &str) -> bool {
    let t = line.trim();
    let Some(rest) = t
        .strip_prefix(key)
        .map(str::trim_start)
        .and_then(|r| r.strip_prefix('='))
        .map(str::trim)
    else {
        return false;
    };
    matches!(rest.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

fn remote_control_fully_enabled(text: &str) -> bool {
    let mut in_plugins = false;
    let mut in_rc = false;
    let mut plugin_on = false;
    let mut autostart_on = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_plugins = trimmed.eq_ignore_ascii_case("[plugins_load_at_startup]");
            in_rc = trimmed.eq_ignore_ascii_case("[RemoteControl]");
            continue;
        }
        if in_plugins && ini_flag_true(trimmed, "RemoteControl") {
            plugin_on = true;
        }
        if in_rc
            && (ini_flag_true(trimmed, "autoStart")
                || ini_flag_true(trimmed, "autostart")
                || ini_flag_true(trimmed, "auto_start"))
        {
            autostart_on = true;
        }
    }
    plugin_on && autostart_on
}

fn stellarium_config_ini() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from)?;
        let p = appdata.join("Stellarium").join("config.ini");
        if p.is_file() {
            return Some(p);
        }
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        let p = home.join(".stellarium").join("config.ini");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn patch_remote_control_ini(text: &str) -> String {
    let mut out = String::new();
    let mut in_plugins = false;
    let mut in_rc = false;
    let mut saw_plugins = false;
    let mut saw_rc = false;
    let mut wrote_plugin = false;
    let mut wrote_auto = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            if in_plugins && !wrote_plugin {
                out.push_str("RemoteControl = true\n");
                wrote_plugin = true;
            }
            if in_rc && !wrote_auto {
                out.push_str("autostart = true\n");
                wrote_auto = true;
            }
            in_plugins = trimmed.eq_ignore_ascii_case("[plugins_load_at_startup]");
            in_rc = trimmed.eq_ignore_ascii_case("[RemoteControl]");
            saw_plugins |= in_plugins;
            saw_rc |= in_rc;
            out.push_str(line);
            out.push('\n');
            continue;
        }

        let key = trimmed
            .split_once('=')
            .map(|(k, _)| k.trim())
            .unwrap_or("");

        if in_plugins && key.eq_ignore_ascii_case("RemoteControl") {
            out.push_str("RemoteControl = true\n");
            wrote_plugin = true;
            continue;
        }
        if in_rc
            && (key.eq_ignore_ascii_case("autostart")
                || key.eq_ignore_ascii_case("auto_start")
                || key.eq_ignore_ascii_case("autoStart"))
        {
            out.push_str("autostart = true\n");
            wrote_auto = true;
            continue;
        }

        out.push_str(line);
        out.push('\n');
    }

    if in_plugins && !wrote_plugin {
        out.push_str("RemoteControl = true\n");
    }
    if in_rc && !wrote_auto {
        out.push_str("autostart = true\n");
    }
    if !saw_plugins {
        out.push_str("\n[plugins_load_at_startup]\nRemoteControl = true\n");
    }
    if !saw_rc {
        out.push_str(&format!(
            "\n[RemoteControl]\nautostart = true\nport = {DEFAULT_PORT}\n"
        ));
    }
    out
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct StatusDto {
    #[serde(default)]
    location: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_degrees_ra() {
        let (h, d) = normalize_radec(86.69479883302813, 0.05);
        assert!((h - 86.69479883302813 / 15.0).abs() < 1e-9);
        assert!((d - 0.05).abs() < 1e-9);
    }

    #[test]
    fn normalize_radians() {
        let ra = 86.69479883302813_f64.to_radians();
        let dec = 0.05_f64.to_radians();
        let (h, d) = normalize_radec(ra, dec);
        assert!((h - 86.69479883302813 / 15.0).abs() < 1e-6);
        assert!((d - 0.05).abs() < 1e-6);
    }

    #[test]
    fn strip_quotes_around_windows_path() {
        let raw = r#""D:\Program Files\Stellarium\stellarium.exe""#;
        assert_eq!(
            strip_path_quotes(raw),
            r"D:\Program Files\Stellarium\stellarium.exe"
        );
    }

    #[test]
    fn patch_enables_plugin_load_and_autostart() {
        let ini = r#"
[plugins_load_at_startup]
RemoteControl                          = false
Satellites                             = true

[RemoteControl]
autoStart                              = false
port                                   = 8090
"#;
        let out = patch_remote_control_ini(ini);
        assert!(remote_control_fully_enabled(&out), "{out}");
        assert!(out.contains("RemoteControl = true"));
        assert!(out.contains("autostart = true"));
    }

    #[test]
    fn parse_sample_json() {
        let json = r#"{
            "found": true,
            "name": "M42",
            "localized-name": "Nébuleuse d'Orion",
            "raJ2000": 83.822,
            "decJ2000": -5.391,
            "above-horizon": true
        }"#;
        let obj = parse_object_info(json).unwrap();
        assert!(obj.name.contains("Orion") || obj.name == "M42");
        assert!((obj.ra_hours - 83.822 / 15.0).abs() < 1e-6);
        assert!((obj.dec_deg + 5.391).abs() < 1e-6);
    }
}
