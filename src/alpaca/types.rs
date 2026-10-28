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
    pub telescope_name: String,
    #[allow(dead_code)]
    pub camera_name: String,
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
        1032 => "Le télescope n’est pas initialisé — déverrouillez-le (unpark) d’abord, ou ouvrez-le une fois dans l’app officielle.",
        1036 => "Action non implémentée par le firmware.",
        1279 => "Commande refusée (cible sous l’horizon, ou état incompatible).",
        _ => "Erreur Alpaca.",
    }
}
