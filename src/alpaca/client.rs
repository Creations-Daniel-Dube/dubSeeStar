use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use tracing::debug;

use super::preview::{decode_preview, BayerPhase, PreviewFrame};
use super::types::{
    check, clamp_focus_target, effective_focus_position, AlpacaError, AlpacaValue, AlpacaVoid,
    CameraStatus, ConfiguredDevice, FocuserStatus, ServerDescription, TelescopeStatus,
};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy)]
struct BayerCache {
    ready: bool,
    phase: Option<BayerPhase>,
}

pub struct AlpacaClient {
    http: reqwest::Client,
    image_http: reqwest::Client,
    base: String,
    client_id: u32,
    txn: AtomicU32,
    bayer_cache: Mutex<[BayerCache; 2]>,
}

impl AlpacaClient {
    pub fn new(ip: &str, port: u16) -> Result<Self, AlpacaError> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .no_proxy()
            .build()
            .map_err(|e| AlpacaError::Other(e.to_string()))?;
        let image_http = reqwest::Client::builder()
            .timeout(IMAGE_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .no_proxy()
            .build()
            .map_err(|e| AlpacaError::Other(e.to_string()))?;
        Ok(Self {
            http,
            image_http,
            base: format!("http://{ip}:{port}"),
            client_id: 7,
            txn: AtomicU32::new(1),
            bayer_cache: Mutex::new([
                BayerCache {
                    ready: false,
                    phase: None,
                },
                BayerCache {
                    ready: false,
                    phase: None,
                },
            ]),
        })
    }

    fn next_txn(&self) -> u32 {
        self.txn.fetch_add(1, Ordering::Relaxed)
    }

    pub async fn configured_devices(&self) -> Result<Vec<ConfiguredDevice>, AlpacaError> {
        let v: AlpacaValue<Vec<ConfiguredDevice>> =
            self.get_json("/management/v1/configureddevices").await?;
        check(v.error_number, &v.error_message)?;
        Ok(v.value)
    }

    pub async fn server_description(&self) -> Result<ServerDescription, AlpacaError> {
        let v: AlpacaValue<ServerDescription> = self.get_json("/management/v1/description").await?;
        check(v.error_number, &v.error_message)?;
        Ok(v.value)
    }

    pub async fn connect_devices(&self) -> Result<(String, String), AlpacaError> {
        self.put_bool("telescope/0/connected", "Connected", true)
            .await?;
        self.put_bool("camera/0/connected", "Connected", true)
            .await?;
        let tel = self
            .get_string("telescope/0/name")
            .await
            .unwrap_or_else(|_| "Télescope".into());
        let cam = self
            .get_string("camera/0/name")
            .await
            .unwrap_or_else(|_| "Caméra téléobjectif".into());
        Ok((tel, cam))
    }

    pub async fn disconnect_devices(&self) {
        let _ = self
            .put_bool("focuser/1/connected", "Connected", false)
            .await;
        let _ = self
            .put_bool("focuser/0/connected", "Connected", false)
            .await;
        let _ = self
            .put_bool("camera/1/connected", "Connected", false)
            .await;
        let _ = self
            .put_bool("camera/0/connected", "Connected", false)
            .await;
        let _ = self
            .put_bool("telescope/0/connected", "Connected", false)
            .await;
    }

    pub async fn connect_cameras(&self) -> [CameraStatus; 2] {
        [
            self.init_camera(0).await,
            self.init_camera(1).await,
        ]
    }

    async fn init_camera(&self, index: u8) -> CameraStatus {
        let mut st = CameraStatus {
            index,
            ..CameraStatus::default()
        };
        match self
            .put_bool(&camera_path(index, "connected"), "Connected", true)
            .await
        {
            Ok(()) => st.present = true,
            Err(err) if err.is_missing_device() => return st,
            Err(err) => match self.get_bool(&camera_path(index, "connected")).await {
                Ok(true) => st.present = true,
                Ok(false) => {
                    st.error = Some(err.to_string());
                    return st;
                }
                Err(e2) if e2.is_missing_device() => return st,
                Err(e2) => {
                    st.error = Some(e2.to_string());
                    return st;
                }
            },
        }
        st.name = self
            .get_string(&camera_path(index, "name"))
            .await
            .unwrap_or_default();
        st
    }

    pub async fn connect_focusers(&self) -> [FocuserStatus; 2] {
        if let Ok(devs) = self.configured_devices().await {
            let listed: Vec<String> = devs
                .iter()
                .filter(|d| d.device_type.eq_ignore_ascii_case("focuser"))
                .map(|d| format!("{}#{}", d.device_name, d.device_number))
                .collect();
            debug!("Focusers Alpaca annoncés : {listed:?}");
        }
        [
            self.init_focuser(0).await,
            self.init_focuser(1).await,
        ]
    }

    async fn init_focuser(&self, index: u8) -> FocuserStatus {
        let mut st = FocuserStatus {
            index,
            ..FocuserStatus::default()
        };
        match self
            .put_bool(&focuser_path(index, "connected"), "Connected", true)
            .await
        {
            Ok(()) => st.present = true,
            Err(err) if err.is_missing_device() => return st,
            Err(err) => match self.get_bool(&focuser_path(index, "connected")).await {
                Ok(true) => st.present = true,
                Ok(false) => {
                    st.error = Some(err.to_string());
                    return st;
                }
                Err(e2) if e2.is_missing_device() => return st,
                Err(e2) => {
                    st.error = Some(e2.to_string());
                    return st;
                }
            },
        }
        st.name = self
            .get_string(&focuser_path(index, "name"))
            .await
            .unwrap_or_default();
        st.absolute = self.get_bool(&focuser_path(index, "absolute")).await.ok();
        st.max_step = self
            .get_i32(&focuser_path(index, "maxstep"))
            .await
            .ok()
            .filter(|&m| m > 0);
        st.max_increment = self
            .get_i32(&focuser_path(index, "maxincrement"))
            .await
            .ok()
            .filter(|&m| m > 0);
        st.position = self.get_i32(&focuser_path(index, "position")).await.ok();
        if st.position.is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            st.position = self.get_i32(&focuser_path(index, "position")).await.ok();
        }
        st.is_moving = self.get_bool(&focuser_path(index, "ismoving")).await.ok();
        st
    }

    pub async fn poll_focuser(&self, prev: &FocuserStatus) -> FocuserStatus {
        if !prev.present {
            return prev.clone();
        }
        let mut st = prev.clone();
        match self.get_i32(&focuser_path(st.index, "position")).await {
            Ok(p) => {
                st.position = Some(p);
                st.error = None;
                if p != 0 {
                    st.last_commanded = Some(p);
                }
            }
            Err(err) if err.is_missing_device() => {
                st.present = false;
                st.error = Some(err.to_string());
                return st;
            }
            Err(_) => {}
        }
        if let Ok(moving) = self.get_bool(&focuser_path(st.index, "ismoving")).await {
            st.is_moving = Some(moving);
        }
        st
    }

    pub async fn focuser_nudge(
        &self,
        index: u8,
        delta: i32,
        status: &FocuserStatus,
    ) -> Result<i32, AlpacaError> {
        if status.absolute == Some(false) {
            self.focuser_move(index, delta).await?;
            return Ok(status.position.unwrap_or(0).saturating_add(delta));
        }
        let current = effective_focus_position(status).ok_or_else(|| {
            AlpacaError::Other(
                "Position inconnue : impossible d’envoyer un pas (focuser absolu sans Position)."
                    .into(),
            )
        })?;
        let target = clamp_focus_target(current, delta, status.max_step);
        if target == current {
            return Ok(target);
        }
        self.focuser_move(index, target).await?;
        Ok(target)
    }

    pub async fn focuser_move(&self, index: u8, position: i32) -> Result<(), AlpacaError> {
        self.put(
            &focuser_path(index, "move"),
            &[("Position", position.to_string())],
        )
        .await
    }

    pub async fn focuser_halt(&self, index: u8) -> Result<(), AlpacaError> {
        self.put(&focuser_path(index, "halt"), &[]).await
    }

    pub async fn poll_status(&self, camera: u8) -> TelescopeStatus {
        let cam = camera.min(1);
        let mut s = TelescopeStatus::default();
        s.camera_index = cam;
        s.ra_hours = self.get_f64("telescope/0/rightascension").await.ok();
        s.dec_deg = self.get_f64("telescope/0/declination").await.ok();
        s.altitude = self.get_f64("telescope/0/altitude").await.ok();
        s.azimuth = self.get_f64("telescope/0/azimuth").await.ok();
        s.slewing = self.get_bool("telescope/0/slewing").await.ok();
        s.tracking = self.get_bool("telescope/0/tracking").await.ok();
        s.at_park = self.get_bool("telescope/0/atpark").await.ok();
        s.ccd_temp = self.get_f64(&camera_path(cam, "ccdtemperature")).await.ok();
        s.camera_state = self.get_i32(&camera_path(cam, "camerastate")).await.ok();
        s.image_ready = self.get_bool(&camera_path(cam, "imageready")).await.ok();
        s.camera_x = self.get_i32(&camera_path(cam, "cameraxsize")).await.ok();
        s.camera_y = self.get_i32(&camera_path(cam, "cameraysize")).await.ok();
        s
    }

    pub async fn at_park(&self) -> Result<bool, AlpacaError> {
        self.get_bool("telescope/0/atpark").await
    }

    pub async fn unpark(&self) -> Result<(), AlpacaError> {
        self.put("telescope/0/unpark", &[]).await
    }

    pub async fn park(&self) -> Result<(), AlpacaError> {
        self.put("telescope/0/park", &[]).await
    }

    pub async fn sync_to_coordinates(
        &self,
        ra_hours: f64,
        dec_deg: f64,
    ) -> Result<(), AlpacaError> {
        self.put(
            "telescope/0/synctocoordinates",
            &[
                ("RightAscension", format!("{ra_hours:.8}")),
                ("Declination", format!("{dec_deg:.8}")),
            ],
        )
        .await
    }

    /// Taux MoveAxis (deg/s) retenu pour les jogs — borne prudente SeeStar.
    pub fn axis_max_rate(&self, _axis: i32) -> f64 {
        2.0
    }

    pub async fn probe_camera_extras(&self, camera: u8) -> CameraExtras {
        let cam = camera.min(1);
        CameraExtras {
            gain: self.get_i32(&camera_path(cam, "gain")).await.ok(),
            binx: self.get_i32(&camera_path(cam, "binx")).await.ok(),
            biny: self.get_i32(&camera_path(cam, "biny")).await.ok(),
            cooler_on: self.get_bool(&camera_path(cam, "cooleron")).await.ok(),
            set_ccd_temp: self
                .get_f64(&camera_path(cam, "setccdtemperature"))
                .await
                .ok(),
        }
    }

    pub async fn set_tracking(&self, on: bool) -> Result<(), AlpacaError> {
        self.put_bool("telescope/0/tracking", "Tracking", on).await
    }

    pub async fn slew_async(&self, ra_hours: f64, dec_deg: f64) -> Result<(), AlpacaError> {
        self.put(
            "telescope/0/slewtocoordinatesasync",
            &[
                ("RightAscension", format!("{ra_hours:.8}")),
                ("Declination", format!("{dec_deg:.8}")),
            ],
        )
        .await
    }

    pub async fn abort_slew(&self) -> Result<(), AlpacaError> {
        self.put("telescope/0/abortslew", &[]).await
    }

    pub async fn move_axis(&self, axis: i32, rate_deg_s: f64) -> Result<(), AlpacaError> {
        self.put(
            "telescope/0/moveaxis",
            &[
                ("Axis", axis.to_string()),
                ("Rate", format!("{rate_deg_s:.4}")),
            ],
        )
        .await
    }

    pub async fn start_exposure(
        &self,
        camera: u8,
        duration_s: f64,
        light: bool,
    ) -> Result<(), AlpacaError> {
        self.put(
            &camera_path(camera.min(1), "startexposure"),
            &[
                ("Duration", format!("{duration_s:.3}")),
                ("Light", bool_token(light).into()),
            ],
        )
        .await
    }

    pub async fn stop_exposure(&self, camera: u8) -> Result<(), AlpacaError> {
        self.put(&camera_path(camera.min(1), "stopexposure"), &[]).await
    }

    pub async fn fetch_preview(&self, camera: u8) -> Result<PreviewFrame, AlpacaError> {
        let txn = self.next_txn();
        let cam = camera.min(1);
        let url = format!("{}/api/v1/camera/{cam}/imagearray", self.base);
        let resp = self
            .image_http
            .get(&url)
            .header(
                "Accept",
                "image/jpeg, application/imagebytes, application/octet-stream",
            )
            .query(&[
                ("ClientID", self.client_id.to_string()),
                ("ClientTransactionID", txn.to_string()),
            ])
            .send()
            .await
            .map_err(map_reqwest)?;
        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(AlpacaError::Http {
                status: status.as_u16(),
                message: truncate(&message, 400),
            });
        }
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        if let Some(ref c) = ct {
            if c.to_ascii_lowercase().contains("json") {
                return Err(AlpacaError::Preview(
                    "Aperçu JPEG/ImageBytes indisponible (le firmware propose seulement le JSON imagearray, trop lourd).".into(),
                ));
            }
        }
        let bytes = resp.bytes().await.map_err(map_reqwest)?;
        let bayer = self.cached_bayer(cam).await;
        let ct_owned = ct.clone();
        let owned = bytes.to_vec();
        tokio::task::spawn_blocking(move || decode_preview(&owned, ct_owned.as_deref(), bayer))
            .await
            .map_err(|e| AlpacaError::Other(format!("Décodage aperçu interrompu : {e}")))?
    }

    async fn cached_bayer(&self, cam: u8) -> Option<BayerPhase> {
        let idx = cam.min(1) as usize;
        if let Ok(guard) = self.bayer_cache.lock() {
            if guard[idx].ready {
                return guard[idx].phase;
            }
        }
        let phase = match self.get_i32(&camera_path(cam, "sensortype")).await {
            Ok(2) => {
                let offset_x = self
                    .get_i32(&camera_path(cam, "bayeroffsetx"))
                    .await
                    .unwrap_or(0);
                let offset_y = self
                    .get_i32(&camera_path(cam, "bayeroffsety"))
                    .await
                    .unwrap_or(0);
                Some(BayerPhase { offset_x, offset_y })
            }
            Ok(_) => None,
            Err(_) => return None,
        };
        if let Ok(mut guard) = self.bayer_cache.lock() {
            guard[idx] = BayerCache {
                ready: true,
                phase,
            };
        }
        phase
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, AlpacaError> {
        let txn = self.next_txn();
        let url = format!("{}{path}", self.base);
        debug!("GET {url}");
        let resp = self
            .http
            .get(&url)
            .query(&[
                ("ClientID", self.client_id.to_string()),
                ("ClientTransactionID", txn.to_string()),
            ])
            .send()
            .await
            .map_err(map_reqwest)?;
        self.parse_response(resp).await
    }

    pub async fn get_bool(&self, device_path: &str) -> Result<bool, AlpacaError> {
        let v: AlpacaValue<bool> = self.get_json(&format!("/api/v1/{device_path}")).await?;
        check(v.error_number, &v.error_message)?;
        Ok(v.value)
    }

    pub async fn get_f64(&self, device_path: &str) -> Result<f64, AlpacaError> {
        let v: AlpacaValue<f64> = self.get_json(&format!("/api/v1/{device_path}")).await?;
        check(v.error_number, &v.error_message)?;
        Ok(v.value)
    }

    pub async fn get_i32(&self, device_path: &str) -> Result<i32, AlpacaError> {
        let v: AlpacaValue<serde_json::Value> =
            self.get_json(&format!("/api/v1/{device_path}")).await?;
        check(v.error_number, &v.error_message)?;
        match v.value {
            serde_json::Value::Number(n) => n
                .as_i64()
                .map(|i| i as i32)
                .or_else(|| n.as_f64().map(|f| f as i32))
                .ok_or_else(|| AlpacaError::Decode("entier attendu".into())),
            other => Err(AlpacaError::Decode(format!("entier attendu, reçu {other}"))),
        }
    }

    pub async fn get_string(&self, device_path: &str) -> Result<String, AlpacaError> {
        let v: AlpacaValue<String> = self.get_json(&format!("/api/v1/{device_path}")).await?;
        check(v.error_number, &v.error_message)?;
        Ok(v.value)
    }

    async fn put(&self, device_path: &str, extra: &[(&str, String)]) -> Result<(), AlpacaError> {
        let txn = self.next_txn();
        let url = format!("{}/api/v1/{device_path}", self.base);
        let mut form: Vec<(String, String)> = vec![
            ("ClientID".into(), self.client_id.to_string()),
            ("ClientTransactionID".into(), txn.to_string()),
        ];
        for (k, v) in extra {
            form.push(((*k).to_string(), v.clone()));
        }
        debug!("PUT {url}");
        let resp = self
            .http
            .put(&url)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .form(&form)
            .send()
            .await
            .map_err(map_reqwest)?;
        let void: AlpacaVoid = self.parse_response(resp).await?;
        check(void.error_number, &void.error_message)
    }

    async fn put_bool(&self, device_path: &str, key: &str, value: bool) -> Result<(), AlpacaError> {
        self.put(device_path, &[(key, bool_token(value).into())])
            .await
    }

    async fn parse_response<T: DeserializeOwned>(
        &self,
        resp: reqwest::Response,
    ) -> Result<T, AlpacaError> {
        let status = resp.status();
        let text = resp.text().await.map_err(map_reqwest)?;
        if !status.is_success() {
            return Err(AlpacaError::Http {
                status: status.as_u16(),
                message: truncate(&text, 400),
            });
        }
        serde_json::from_str(&text).map_err(|e| AlpacaError::Decode(format!("{e} — {text}")))
    }
}

pub fn classify_connect_error(err: &AlpacaError) -> ConnectKind {
    match err {
        AlpacaError::Unreachable(_) => ConnectKind::AlpacaOffOrOffline,
        AlpacaError::Http { status, .. }
            if *status == StatusCode::NOT_FOUND.as_u16()
                || *status == StatusCode::BAD_GATEWAY.as_u16() =>
        {
            ConnectKind::AlpacaOffOrOffline
        }
        AlpacaError::Http { .. } => ConnectKind::Http,
        _ => ConnectKind::Http,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectKind {
    AlpacaOffOrOffline,
    Http,
}

#[derive(Debug, Clone, Default)]
pub struct CameraExtras {
    pub gain: Option<i32>,
    pub binx: Option<i32>,
    pub biny: Option<i32>,
    pub cooler_on: Option<bool>,
    #[allow(dead_code)]
    pub set_ccd_temp: Option<f64>,
}

fn focuser_path(index: u8, method: &str) -> String {
    format!("focuser/{index}/{method}")
}

fn camera_path(index: u8, method: &str) -> String {
    format!("camera/{}/{method}", index.min(1))
}

fn bool_token(v: bool) -> &'static str {
    // Recette validée sur S30 Pro (ARGOS) : true/false en minuscules.
    if v {
        "true"
    } else {
        "false"
    }
}

fn map_reqwest(err: reqwest::Error) -> AlpacaError {
    if err.is_connect() || err.is_timeout() || err.is_request() {
        AlpacaError::Unreachable(err.without_url().to_string())
    } else {
        AlpacaError::Other(err.without_url().to_string())
    }
}

fn truncate(s: &str, n: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= n {
        t.to_string()
    } else {
        let cut: String = t.chars().take(n).collect();
        format!("{cut}…")
    }
}

