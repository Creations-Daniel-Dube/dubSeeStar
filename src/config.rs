use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub last_ip: String,
    pub last_port: u16,
    pub last_ra: String,
    pub last_dec: String,
    pub last_exposure_s: f64,
    #[serde(default = "default_focus_step")]
    pub last_focus_step: i32,
    /// Chemin saisi dans Réglages. Aucune image n’y est écrite pour l’instant.
    #[serde(default)]
    pub last_save_dir: String,
    #[serde(default = "default_altaz_step")]
    pub last_altaz_step: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            last_ip: "10.0.0.1".into(),
            last_port: 32323,
            last_ra: "0".into(),
            last_dec: "0".into(),
            last_exposure_s: 2.0,
            last_focus_step: default_focus_step(),
            last_save_dir: String::new(),
            last_altaz_step: default_altaz_step(),
        }
    }
}

fn default_altaz_step() -> f64 {
    0.5
}

fn default_focus_step() -> i32 {
    200
}

impl Config {
    fn path() -> Option<PathBuf> {
        let dirs = directories::ProjectDirs::from("ca", "offroy", "dubSeeStar")?;
        Some(dirs.config_dir().join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, text);
        }
    }
}

/// Accepte `192.168.0.18`, `192.168.0.18:32323` ou `http://192.168.0.18:32323/`.
pub fn parse_host_port(ip_field: &str, port_field: &str) -> Result<(String, u16), String> {
    let raw = ip_field.trim();
    if raw.is_empty() {
        return Err("Saisissez une adresse IP.".into());
    }
    let stripped = raw
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let (host, port_from_ip) = if let Some((h, p)) = stripped.rsplit_once(':') {
        if h.starts_with('[') {
            (stripped.to_string(), None)
        } else if p.chars().all(|c| c.is_ascii_digit()) {
            let port: u16 = p
                .parse()
                .map_err(|_| "Port invalide dans le champ adresse.".to_string())?;
            (h.to_string(), Some(port))
        } else {
            (stripped.to_string(), None)
        }
    } else {
        (stripped.to_string(), None)
    };
    if host.is_empty() {
        return Err("Adresse IP vide.".into());
    }
    let port = if let Some(p) = port_from_ip {
        p
    } else {
        let p = port_field.trim();
        if p.is_empty() {
            32323
        } else {
            p.parse()
                .map_err(|_| "Le port doit être un entier (32323 pour Alpaca).".to_string())?
        }
    };
    Ok((host, port))
}

pub fn parse_float_field(s: &str) -> Result<f64, String> {
    let t = s.trim().replace(',', ".");
    if t.is_empty() {
        return Err("Valeur manquante.".into());
    }
    if t.contains(':') {
        return parse_sexagesimal(&t);
    }
    t.parse()
        .map_err(|_| "Nombre invalide (utilisez un point ou une virgule).".to_string())
}

fn parse_sexagesimal(s: &str) -> Result<f64, String> {
    let sign = if s.starts_with('-') { -1.0 } else { 1.0 };
    let body = s.trim_start_matches(['+', '-']);
    let parts: Vec<&str> = body.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err("Format sexagésimal invalide (h:m:s ou d:m:s).".into());
    }
    let a: f64 = parts[0]
        .parse()
        .map_err(|_| "Partie entière invalide.".to_string())?;
    let b: f64 = if parts.len() > 1 {
        parts[1]
            .parse()
            .map_err(|_| "Minutes invalides.".to_string())?
    } else {
        0.0
    };
    let c: f64 = if parts.len() > 2 {
        parts[2]
            .parse()
            .map_err(|_| "Secondes invalides.".to_string())?
    } else {
        0.0
    };
    Ok(sign * (a.abs() + b / 60.0 + c / 3600.0))
}

pub fn format_ra(hours: f64) -> String {
    if !hours.is_finite() {
        return "—".into();
    }
    let total = ((hours % 24.0) + 24.0) % 24.0;
    let h = total.floor() as i32;
    let m_f = (total - h as f64) * 60.0;
    let m = m_f.floor() as i32;
    let s = (m_f - m as f64) * 60.0;
    format!("{h}h {m:02}m {s:05.2}s  ({hours:.4} h)")
}

pub fn format_dec(deg: f64) -> String {
    if !deg.is_finite() {
        return "—".into();
    }
    let sign = if deg < 0.0 { "−" } else { "+" };
    let abs = deg.abs();
    let d = abs.floor() as i32;
    let m_f = (abs - d as f64) * 60.0;
    let m = m_f.floor() as i32;
    let s = (m_f - m as f64) * 60.0;
    format!("{sign}{d}° {m:02}′ {s:04.1}″  ({deg:.3}°)")
}

pub fn format_deg(deg: f64) -> String {
    if !deg.is_finite() {
        return "—".into();
    }
    format!("{deg:.2}°")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_plain() {
        let (h, p) = parse_host_port("10.0.0.1", "32323").unwrap();
        assert_eq!(h, "10.0.0.1");
        assert_eq!(p, 32323);
    }

    #[test]
    fn host_with_scheme_and_port() {
        let (h, p) = parse_host_port("http://192.168.0.18:32323/", "1").unwrap();
        assert_eq!(h, "192.168.0.18");
        assert_eq!(p, 32323);
    }

    #[test]
    fn parse_comma_and_hms() {
        assert!((parse_float_field("5,5").unwrap() - 5.5).abs() < 1e-9);
        assert!((parse_float_field("5:30:00").unwrap() - 5.5).abs() < 1e-9);
        assert!((parse_float_field("-10:30").unwrap() + 10.5).abs() < 1e-9);
    }
}
