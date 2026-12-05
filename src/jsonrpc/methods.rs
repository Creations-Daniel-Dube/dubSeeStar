use serde_json::{json, Value};

use super::client::{JsonRpcClient, JsonRpcError};

/// Position de la roue à filtres SeeStar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FilterPosition {
    /// Obturateur / dark.
    Dark = 0,
    /// IR-cut (ouvert, large bande).
    IrCut = 1,
    /// Dual-Band / LP (Ha + OIII).
    DualBand = 2,
}

impl FilterPosition {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Dark),
            1 => Some(Self::IrCut),
            2 => Some(Self::DualBand),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::IrCut => "IR-cut",
            Self::DualBand => "Dual-Band",
        }
    }
}

/// Puissance envoyée par l’app officielle quand l’antibuée est allumée.
pub const APP_DEW_HEATER_POWER: i32 = 90;

impl JsonRpcClient {
    pub async fn set_dew_heater(&self, on: bool) -> Result<(), JsonRpcError> {
        let power = if on { APP_DEW_HEATER_POWER } else { 0 };
        // La sortie hardware est pi_output_set2 (ce que l’app envoie vraiment).
        // set_setting(heater_enable) est best-effort : certains firmwares
        // le refusent ou ne répondent pas.
        self.call(
            "pi_output_set2",
            Some(json!({
                "heater": { "state": on, "value": power }
            })),
        )
        .await?;
        let _ = self
            .call("set_setting", Some(json!({ "heater_enable": on })))
            .await;
        Ok(())
    }

    pub async fn get_dew_heater(&self) -> Result<bool, JsonRpcError> {
        let result = self.call("get_setting", None).await?;
        Ok(result
            .get("heater_enable")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub async fn set_filter(&self, pos: FilterPosition) -> Result<(), JsonRpcError> {
        // Essai tableau positionnel, puis entier nu.
        match self
            .call("set_wheel_position", Some(json!([pos as u8])))
            .await
        {
            Ok(_) => Ok(()),
            Err(JsonRpcError::Device { .. }) | Err(JsonRpcError::Protocol(_)) => {
                self.call("set_wheel_position", Some(json!(pos as u8)))
                    .await?;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    pub async fn get_filter(&self) -> Result<FilterPosition, JsonRpcError> {
        let result = self.call("get_wheel_position", None).await?;
        let pos = extract_wheel_pos(&result).ok_or_else(|| {
            JsonRpcError::Protocol(format!("position filtre illisible : {result}"))
        })?;
        FilterPosition::from_u8(pos).ok_or_else(|| {
            JsonRpcError::Protocol(format!("position filtre inconnue : {pos}"))
        })
    }

    /// Démarre une vue firmware (nécessaire avant le flux image).
    pub async fn start_view(&self, mode: &str) -> Result<(), JsonRpcError> {
        self.call("iscope_start_view", Some(json!({ "mode": mode })))
            .await?;
        Ok(())
    }

    /// Comme [`start_view`], mais un timeout n’est pas fatal (imageur wide 4702).
    pub async fn start_view_best_effort(&self, mode: &str) -> Result<(), JsonRpcError> {
        match self
            .call_best_effort(
                "iscope_start_view",
                Some(json!({ "mode": mode })),
                std::time::Duration::from_secs(8),
            )
            .await?
        {
            Some(_) => Ok(()),
            None => {
                tracing::warn!(
                    "iscope_start_view sans réponse — poursuite du flux image"
                );
                Ok(())
            }
        }
    }

    /// Pose continue courte + gain bas pour le viseur de jour (surtout grand-angle).
    pub async fn prepare_daytime_live(&self, exp_ms: u32, gain: i32) -> Result<(), JsonRpcError> {
        let _ = self
            .call("set_control_value", Some(json!(["gain", gain])))
            .await;
        let _ = self
            .call(
                "set_setting",
                Some(json!({ "exp_ms": { "continuous": exp_ms } })),
            )
            .await;
        Ok(())
    }

    pub async fn stop_view(&self) -> Result<(), JsonRpcError> {
        let _ = self.call("iscope_stop_view", None).await;
        Ok(())
    }

    /// Déploie le bras (position horizontale). Obligatoire avant un GOTO depuis le parc.
    pub async fn open_arm(&self) -> Result<(), JsonRpcError> {
        self.call("scope_move_to_horizon", None).await?;
        Ok(())
    }

    /// Range le bras (parc). `eq_mode` : None = mode courant.
    pub async fn close_arm(&self, eq_mode: Option<bool>) -> Result<(), JsonRpcError> {
        let params = match eq_mode {
            Some(equ) => Some(json!({ "equ_mode": equ })),
            None => None,
        };
        self.call("scope_park", params).await?;
        Ok(())
    }

    /// Coupe les bips / voix du firmware (`beep_volume: close`).
    pub async fn mute_beeps(&self) -> Result<(), JsonRpcError> {
        self.call("set_setting", Some(json!({ "beep_volume": "close" })))
            .await?;
        Ok(())
    }
}

fn extract_wheel_pos(result: &Value) -> Option<u8> {
    if let Some(n) = result.as_u64() {
        return u8::try_from(n).ok();
    }
    if let Some(n) = result.as_i64() {
        return u8::try_from(n).ok();
    }
    if let Some(arr) = result.as_array() {
        if let Some(n) = arr.first().and_then(|v| v.as_u64()) {
            return u8::try_from(n).ok();
        }
    }
    result
        .get("position")
        .and_then(|v| v.as_u64())
        .and_then(|n| u8::try_from(n).ok())
}
