use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AlpacaError {
    #[error("Télescope introuvable ou Alpaca injoignable ({0})")]
    Unreachable(String),
    #[error("Erreur HTTP {status} : {message}")]
    Http { status: u16, message: String },
    #[error("Alpaca {code} : {message}")]
    Device { code: i32, message: String },
    #[error("Réponse Alpaca illisible : {0}")]
    Decode(String),
    #[error("{0}")]
    Preview(String),
    #[error("{0}")]
    Other(String),
}

impl AlpacaError {
    pub fn is_unreachable(&self) -> bool {
        matches!(self, Self::Unreachable(_))
    }

    pub fn is_missing_device(&self) -> bool {
        match self {
            Self::Http { status, .. } if *status == 404 || *status == 400 => true,
            Self::Device { code, .. } if matches!(*code, 1024 | 1036) => true,
            _ => false,
        }
    }
}


#[derive(Debug, Clone, Deserialize, Default)]
pub struct AlpacaValue<T> {
    #[serde(rename = "Value")]
    pub value: T,
    #[serde(rename = "ErrorNumber", default)]
    pub error_number: i32,
    #[serde(rename = "ErrorMessage", default)]
    pub error_message: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AlpacaVoid {
    #[serde(rename = "ErrorNumber", default)]
    pub error_number: i32,
    #[serde(rename = "ErrorMessage", default)]
    pub error_message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct ConfiguredDevice {
    #[serde(rename = "DeviceName", default)]
    pub device_name: String,
    #[serde(rename = "DeviceType", default)]
    pub device_type: String,
    #[serde(rename = "DeviceNumber", default)]
    pub device_number: i32,
    #[serde(rename = "UniqueID", default)]
    pub unique_id: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[allow(dead_code)]
pub struct ServerDescription {
    #[serde(rename = "ServerName", default)]
    pub server_name: String,
    #[serde(rename = "Manufacturer", default)]
    pub manufacturer: String,
    #[serde(rename = "ManufacturerVersion", default)]
    pub manufacturer_version: String,
    #[serde(rename = "Location", default)]
    pub location: String,
}

#[derive(Debug, Clone, Default)]
pub struct TelescopeStatus {
    pub ra_hours: Option<f64>,
    pub dec_deg: Option<f64>,
    pub altitude: Option<f64>,
    pub azimuth: Option<f64>,
    pub slewing: Option<bool>,
    pub tracking: Option<bool>,
    pub at_park: Option<bool>,
    pub ccd_temp: Option<f64>,
    pub camera_state: Option<i32>,
    pub image_ready: Option<bool>,
    pub camera_x: Option<i32>,
    pub camera_y: Option<i32>,
    pub camera_index: u8,
    pub telescope_name: String,
    #[allow(dead_code)]
    pub camera_name: String,
}

#[derive(Debug, Clone, Default)]
pub struct FocuserStatus {
    pub index: u8,
    pub present: bool,
    pub name: String,
    pub position: Option<i32>,
    pub is_moving: Option<bool>,
    pub absolute: Option<bool>,
    pub max_step: Option<i32>,
    pub max_increment: Option<i32>,
    pub last_commanded: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct CameraStatus {
    pub index: u8,
    pub present: bool,
    pub name: String,
    pub error: Option<String>,
}

pub fn paired_channel(index: u8) -> u8 {
    index.min(1)
}

/// Position pour le prochain pas : consigne locale si le firmware reste coincé à 0.
pub fn effective_focus_position(st: &FocuserStatus) -> Option<i32> {
    match (st.position, st.last_commanded) {
        (Some(0), Some(cmd)) if cmd != 0 => Some(cmd),
        (Some(p), _) => Some(p),
        (None, cmd) => cmd,
    }
}

/// Cible de `Move` pour un focuser absolu : `position + delta`, bornée à `[0, maxstep]`.
pub fn clamp_focus_target(current: i32, delta: i32, max_step: Option<i32>) -> i32 {
    let target = current.saturating_add(delta);
    match max_step {
        Some(max) if max > 0 => target.clamp(0, max),
        _ => target.max(0),
    }
}

pub fn camera_state_label(state: i32) -> &'static str {
    match state {
        0 => crate::i18n::CAM_IDLE,
        1 => crate::i18n::CAM_WAIT,
        2 => crate::i18n::CAM_EXPOSE,
        3 => crate::i18n::CAM_READ,
        4 => crate::i18n::CAM_DOWNLOAD,
        5 => crate::i18n::CAM_ERROR,
        _ => crate::i18n::UNKNOWN,
    }
}

pub fn check(error_number: i32, error_message: &str) -> Result<(), AlpacaError> {
    if error_number == 0 {
        Ok(())
    } else {
        let message = if error_message.trim().is_empty() {
            default_alpaca_message(error_number).to_string()
        } else {
            error_message.to_string()
        };
        Err(AlpacaError::Device {
            code: error_number,
            message,
        })
    }
}

fn default_alpaca_message(code: i32) -> &'static str {
    match code {
        1024 => "Propriété non implémentée par le firmware.",
        1031 => "L’appareil Alpaca n’est pas encore connecté.",
        1032 => "Le télescope n’est pas initialisé — déverrouillez-le (unpark) d’abord, ou ouvrez-le une fois dans l’app officielle.",
        1036 => "Action non implémentée par le firmware.",
        1279 => "Commande refusée (cible sous l’horizon, ou état incompatible).",
        _ => "Erreur Alpaca.",
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_focus_target, effective_focus_position, FocuserStatus};

    #[test]
    fn focus_target_clamps() {
        assert_eq!(clamp_focus_target(100, 50, Some(120)), 120);
        assert_eq!(clamp_focus_target(10, -50, Some(1000)), 0);
        assert_eq!(clamp_focus_target(200, 25, None), 225);
        assert_eq!(clamp_focus_target(80, 10, Some(0)), 90);
    }

    #[test]
    fn effective_position_keeps_command_if_firmware_stuck_at_zero() {
        let st = FocuserStatus {
            position: Some(0),
            last_commanded: Some(80),
            ..FocuserStatus::default()
        };
        assert_eq!(effective_focus_position(&st), Some(80));
        let st2 = FocuserStatus {
            position: Some(120),
            last_commanded: Some(80),
            ..FocuserStatus::default()
        };
        assert_eq!(effective_focus_position(&st2), Some(120));
    }

    #[test]
    fn optics_are_paired_by_index() {
        assert_eq!(super::paired_channel(0), 0);
        assert_eq!(super::paired_channel(1), 1);
        assert_eq!(super::paired_channel(9), 1);
    }
}
