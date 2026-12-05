use std::sync::mpsc::Sender;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{interval, Instant};
use tracing::{info, warn};

use crate::alpaca::{
    classify_connect_error, contrast_score, discover, effective_focus_position, save_preview_jpeg,
    AlpacaClient, AlpacaError, CameraExtras, CameraStatus, ConnectKind, DiscoveredDevice,
    FocuserStatus, PreviewFrame, TelescopeStatus,
};
use crate::imaging::{
    frame_to_preview, ImagingClient, ImagingError, IMAGE_PORT, WIDE_IMAGE_PORT,
};
use crate::jsonrpc::{
    ConnectOptions, FilterPosition, JsonRpcClient, JsonRpcError, WIDE_CONTROL_PORT,
};
use crate::stellarium::{
    self, SkyObject, StellariumClient, StellariumError, StellariumState, DEFAULT_PORT,
};

#[derive(Debug)]
pub enum Command {
    Scan { extra_ip: Option<String> },
    Connect {
        ip: String,
        port: u16,
        /// Chemin optionnel vers seestar.pem (auth firmware ≥ 7.18).
        interop_pem: Option<String>,
    },
    Disconnect,
    Goto { ra_hours: f64, dec_deg: f64 },
    Jog { axis: i32, degrees: f64 },
    /// Déplacement alt-az combiné (ex. clic sur l’aperçu).
    JogAltAz { az_deg: f64, alt_deg: f64 },
    AbortSlew,
    /// Déploie le bras (JSON-RPC `scope_move_to_horizon`, sinon Alpaca unpark).
    OpenArm,
    /// Range le bras (JSON-RPC `scope_park`, sinon Alpaca park).
    CloseArm,
    SyncCoords { ra_hours: f64, dec_deg: f64 },
    StartExposure {
        duration_s: f64,
        light: bool,
        /// Enchaîne les poses jusqu’à `StopExposure` (vidéo / session).
        video: bool,
    },
    StopExposure,
    /// Durée utilisée pour la pose de contrôle après un pas de mise au point.
    SetPreviewDuration { duration_s: f64 },
    SetTracking { on: bool },
    FetchPreview,
    SavePreview {
        dir: String,
        /// Préfixe de fichier (sans extension).
        prefix: String,
    },
    FocuserNudge { index: u8, delta: i32 },
    FocuserGoto { index: u8, position: i32 },
    FocuserHalt { index: u8 },
    /// Sept poses autour de la position courante. `duration_s` est plafonné à 1 s.
    Autofocus { index: u8, step: i32, duration_s: f64 },
    SelectOptics { index: u8 },
    ProbeCameraExtras,
    /// Lance Stellarium si besoin et attend Remote Control.
    StellariumEnsure {
        exe_path: String,
        port: u16,
        patch_config: bool,
    },
    StellariumFocus { target: String },
    GotoStellariumSelection,
    SyncStellariumView,
    /// Configure la sauvegarde auto à chaque aperçu de session / vidéo.
    SetAutoSave { dir: Option<String> },
    SetDewHeater { on: bool },
    SetDualBand { on: bool },
    StartLiveView,
    StopLiveView,
}

#[derive(Debug, Clone)]
pub enum Event {
    ScanStarted,
    ScanFinished { devices: Vec<DiscoveredDevice> },
    Connecting { ip: String, port: u16 },
    Connected { ip: String, port: u16, telescope: String, camera: String, server: String },
    Disconnected,
    Status(TelescopeStatus),
    Preview(PreviewFrame),
    PreviewUnavailable(String),
    PreviewSaved(String),
    Slewing { active: bool },
    Exposing { active: bool },
    HttpError(String),
    AlpacaDisabled(String),
    Info(String),
    Focusers([FocuserStatus; 2]),
    FocuserError(String),
    Cameras([CameraStatus; 2]),
    Optics { index: u8 },
    Autofocus { active: bool },
    CameraExtras(CameraExtras),
    Stellarium {
        state: StellariumState,
        detail: String,
    },
    /// Stellarium a été démarré (ou redémarré) par dubSeeStar.
    StellariumSpawned,
    StellariumObject(Option<SkyObject>),
    JsonRpcReady { ok: bool, detail: String },
    DewHeater { on: bool },
    FilterPosition { pos: u8 },
    JsonRpcError(String),
    LiveView { active: bool },
}

/// Résultats des tâches longues renvoyés au dispatcher (seul propriétaire de l’état).
enum WorkerMsg {
    ConnectOk {
        gen: u64,
        ip: String,
        port: u16,
        telescope: String,
        camera: String,
        server: String,
        client: AlpacaClient,
        cameras: [CameraStatus; 2],
        focusers: [FocuserStatus; 2],
        status: TelescopeStatus,
        interop_pem: Option<std::path::PathBuf>,
        jsonrpc: Option<JsonRpcClient>,
    },
    ConnectFail {
        gen: u64,
    },
    StellariumReady {
        gen: u64,
        port: u16,
        client: StellariumClient,
    },
    StellariumFailed {
        gen: u64,
    },
}

pub async fn run(mut cmd_rx: UnboundedReceiver<Command>, evt: Sender<Event>) {
    let (internal_tx, mut internal_rx) = tokio::sync::mpsc::unbounded_channel::<WorkerMsg>();
    let mut client: Option<AlpacaClient> = None;
    let mut jsonrpc: Option<JsonRpcClient> = None;
    let mut connected_ip: Option<String> = None;
    let mut interop_pem_path: Option<std::path::PathBuf> = None;
    let mut live_view: Option<LiveViewTask> = None;
    let mut poll = interval(Duration::from_millis(250));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut stellarium_poll = interval(Duration::from_millis(1500));
    stellarium_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut capture: Option<Capture> = None;
    let mut preview_duration = 1.0_f64;
    let mut focusers: [FocuserStatus; 2] = Default::default();
    let mut cameras: [CameraStatus; 2] = Default::default();
    let mut camera_index: u8 = 0;
    let mut jog: Option<AxisJog> = None;
    let mut autofocus: Option<Autofocus> = None;
    let mut last_preview: Option<PreviewFrame> = None;
    let mut auto_save_dir: Option<String> = None;
    let mut stellarium: Option<StellariumClient> = None;
    let mut stellarium_ready = false;
    let mut last_sky: Option<SkyObject> = None;
    let mut pending_jog_alt: Option<f64> = None;
    let mut connecting = false;
    let mut connect_gen: u64 = 0;
    let mut stellarium_gen: u64 = 0;

    loop {
        let jog_deadline = jog.as_ref().map(|j| j.until);
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break; };
                match cmd {
                    Command::Scan { extra_ip } => {
                        let _ = evt.send(Event::ScanStarted);
                        let evt_bg = evt.clone();
                        tokio::spawn(async move {
                            let devices = discover(extra_ip.as_deref()).await;
                            if devices.is_empty() {
                                let _ = evt_bg.send(Event::Info(
                                    "Aucun appareil Alpaca n’a répondu. Vous pouvez saisir l’IP manuellement.".into(),
                                ));
                            }
                            let _ = evt_bg.send(Event::ScanFinished { devices });
                        });
                    }
                    Command::Connect {
                        ip,
                        port,
                        interop_pem,
                    } => {
                        if connecting {
                            let _ = evt.send(Event::Info(
                                "Connexion déjà en cours…".into(),
                            ));
                            continue;
                        }
                        connecting = true;
                        connect_gen = connect_gen.wrapping_add(1);
                        let gen = connect_gen;
                        let _ = evt.send(Event::Connecting { ip: ip.clone(), port });
                        let evt_bg = evt.clone();
                        let tx = internal_tx.clone();
                        tokio::spawn(async move {
                            match connect_session(ip, port, interop_pem, &evt_bg).await {
                                Ok(ok) => {
                                    let _ = tx.send(WorkerMsg::ConnectOk {
                                        gen,
                                        ip: ok.ip,
                                        port: ok.port,
                                        telescope: ok.telescope,
                                        camera: ok.camera,
                                        server: ok.server,
                                        client: ok.client,
                                        cameras: ok.cameras,
                                        focusers: ok.focusers,
                                        status: ok.status,
                                        interop_pem: ok.interop_pem,
                                        jsonrpc: ok.jsonrpc,
                                    });
                                }
                                Err(()) => {
                                    let _ = tx.send(WorkerMsg::ConnectFail { gen });
                                }
                            }
                        });
                    }
                    Command::Disconnect => {
                        connect_gen = connect_gen.wrapping_add(1);
                        connecting = false;
                        if let Some(j) = jog.take() {
                            if let Some(c) = client.as_ref() {
                                let _ = c.move_axis(j.axis, 0.0).await;
                            }
                        }
                        stop_live_view(&mut live_view, jsonrpc.as_ref(), &evt).await;
                        if let Some(c) = client.take() {
                            c.disconnect_devices().await;
                        }
                        jsonrpc = None;
                        connected_ip = None;
                        interop_pem_path = None;
                        capture = None;
                        if autofocus.take().is_some() {
                            let _ = evt.send(Event::Autofocus { active: false });
                        }
                        focusers = Default::default();
                        cameras = Default::default();
                        camera_index = 0;
                        let _ = evt.send(Event::Disconnected);
                    }
                    Command::Goto { ra_hours, dec_deg } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        match do_goto(c, ra_hours, dec_deg, &evt).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Slewing { active: true });
                                let _ = evt.send(Event::Info(format!(
                                    "Pointage demandé vers AD {ra_hours:.4} h, Déc {dec_deg:.3}°."
                                )));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::Jog { axis, degrees } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        pending_jog_alt = None;
                        if let Some(prev) = jog.take() {
                            let _ = c.move_axis(prev.axis, 0.0).await;
                        }
                        match start_jog(c, axis, degrees, &evt).await {
                            Ok(next) => {
                                let axis_name = if axis == 0 { "azimut" } else { "altitude" };
                                let _ = evt.send(Event::Slewing { active: true });
                                let _ = evt.send(Event::Info(format!(
                                    "Déplacement en {axis_name} de {degrees:+.2}°."
                                )));
                                jog = Some(next);
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::JogAltAz { az_deg, alt_deg } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        if let Some(prev) = jog.take() {
                            let _ = c.move_axis(prev.axis, 0.0).await;
                        }
                        pending_jog_alt = if alt_deg.abs() > 1e-4 {
                            Some(alt_deg)
                        } else {
                            None
                        };
                        if az_deg.abs() > 1e-4 {
                            match start_jog(c, 0, az_deg, &evt).await {
                                Ok(next) => {
                                    let _ = evt.send(Event::Slewing { active: true });
                                    let _ = evt.send(Event::Info(format!(
                                        "Cadrage : az {az_deg:+.2}°, alt {alt_deg:+.2}°."
                                    )));
                                    jog = Some(next);
                                }
                                Err(err) => {
                                    pending_jog_alt = None;
                                    emit_cmd_fail(&evt, err);
                                }
                            }
                        } else if let Some(alt) = pending_jog_alt.take() {
                            match start_jog(c, 1, alt, &evt).await {
                                Ok(next) => {
                                    let _ = evt.send(Event::Slewing { active: true });
                                    jog = Some(next);
                                }
                                Err(err) => emit_cmd_fail(&evt, err),
                            }
                        }
                    }
                    Command::CloseArm => {
                        if let Some(rpc) = jsonrpc.as_ref() {
                            match rpc.close_arm(None).await {
                                Ok(()) => {
                                    let _ = evt.send(Event::Info(
                                        "Fermeture du bras (parc) demandée.".into(),
                                    ));
                                    let _ = evt.send(Event::Slewing { active: true });
                                    continue;
                                }
                                Err(err) => {
                                    let _ = evt.send(Event::Info(format!(
                                        "JSON-RPC parc : {err} — essai Alpaca…"
                                    )));
                                }
                            }
                        }
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion.".into()));
                            continue;
                        };
                        match c.park().await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info("Parc demandé (Alpaca).".into()));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::OpenArm => {
                        if let Some(rpc) = jsonrpc.as_ref() {
                            match rpc.open_arm().await {
                                Ok(()) => {
                                    let _ = evt.send(Event::Info(
                                        "Ouverture du bras (horizon) demandée.".into(),
                                    ));
                                    let _ = evt.send(Event::Slewing { active: true });
                                    continue;
                                }
                                Err(err) => {
                                    let _ = evt.send(Event::Info(format!(
                                        "JSON-RPC ouverture : {err} — essai Alpaca unpark…"
                                    )));
                                }
                            }
                        }
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion.".into()));
                            continue;
                        };
                        match c.unpark().await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info(
                                    "Déverrouillage (unpark) demandé (Alpaca).".into(),
                                ));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::SyncCoords { ra_hours, dec_deg } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        match c.sync_to_coordinates(ra_hours, dec_deg).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info(format!(
                                    "Sync monture : AD {ra_hours:.4} h, Déc {dec_deg:.3}°."
                                )));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::AbortSlew => {
                        let Some(c) = client.as_ref() else { continue; };
                        let had_jog = if let Some(prev) = jog.take() {
                            let _ = c.move_axis(prev.axis, 0.0).await;
                            true
                        } else {
                            false
                        };
                        match c.abort_slew().await {
                            Ok(()) => {
                                let _ = evt.send(Event::Slewing { active: false });
                                let _ = evt.send(Event::Info("Pointage interrompu.".into()));
                            }
                            Err(_) if had_jog => {
                                let _ = evt.send(Event::Slewing { active: false });
                                let _ = evt.send(Event::Info("Déplacement interrompu.".into()));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::StartExposure {
                        duration_s,
                        light,
                        video,
                    } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        if !duration_s.is_finite() || duration_s <= 0.0 {
                            let _ = evt.send(Event::HttpError("Durée de pose invalide.".into()));
                            continue;
                        }
                        stop_live_view(&mut live_view, jsonrpc.as_ref(), &evt).await;
                        if let Some(job) = autofocus.take() {
                            let _ = c.focuser_halt(job.index).await;
                            let _ = evt.send(Event::Autofocus { active: false });
                        }
                        preview_duration = duration_s.clamp(0.001, 30.0);
                        match begin_capture(
                            c,
                            camera_index,
                            preview_duration,
                            light,
                            &evt,
                            video,
                            true,
                        )
                        .await
                        {
                            Ok(cap) => capture = Some(cap),
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::SetPreviewDuration { duration_s } => {
                        if duration_s.is_finite() && duration_s > 0.0 {
                            preview_duration = duration_s.clamp(0.001, 30.0);
                        }
                    }
                    Command::SetTracking { on } => {
                        let Some(c) = client.as_ref() else {
                            continue;
                        };
                        match c.set_tracking(on).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info(if on {
                                    "Suivi activé.".into()
                                } else {
                                    "Suivi coupé pour le paysage.".into()
                                }));
                            }
                            Err(err) => {
                                let _ = evt.send(Event::Info(format!("Suivi non modifié : {err}")));
                            }
                        }
                    }
                    Command::StopExposure => {
                        let Some(c) = client.as_ref() else { continue; };
                        let had_capture = capture.take().is_some();
                        let stopping_af = if let Some(job) = autofocus.take() {
                            let _ = c.focuser_halt(job.index).await;
                            let _ = evt.send(Event::Autofocus { active: false });
                            let _ = evt.send(Event::Info("Autofocus interrompu.".into()));
                            true
                        } else {
                            false
                        };
                        if had_capture || !stopping_af {
                            match c.stop_exposure(camera_index).await {
                                Ok(()) => {
                                    let _ = evt.send(Event::Exposing { active: false });
                                    let _ = evt.send(Event::Info("Pose arrêtée.".into()));
                                }
                                Err(err) => emit_cmd_fail(&evt, err),
                            }
                        } else {
                            let _ = evt.send(Event::Exposing { active: false });
                        }
                    }
                    Command::FetchPreview => {
                        let Some(c) = client.as_ref() else { continue; };
                        let d = preview_duration.clamp(0.001, 30.0);
                        match begin_capture(c, camera_index, d, true, &evt, false, true).await {
                            Ok(cap) => {
                                let _ = evt.send(Event::Info(
                                    format!(
                                        "Nouvelle pose d’aperçu sur caméra {camera_index}."
                                    ),
                                ));
                                capture = Some(cap);
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::SavePreview { dir, prefix } => {
                        let Some(frame) = last_preview.clone() else {
                            let _ = evt.send(Event::Info(
                                "Aucun aperçu en mémoire à enregistrer.".into(),
                            ));
                            continue;
                        };
                        let evt_bg = evt.clone();
                        tokio::spawn(async move {
                            match save_frame_to_dir_async(frame, dir, prefix).await {
                                Ok(path) => {
                                    let _ = evt_bg.send(Event::PreviewSaved(path));
                                }
                                Err(msg) => {
                                    let _ = evt_bg.send(Event::HttpError(msg));
                                }
                            }
                        });
                    }
                    Command::SetAutoSave { dir } => {
                        auto_save_dir = dir.filter(|d| !d.trim().is_empty());
                        if let Some(ref d) = auto_save_dir {
                            let _ = evt.send(Event::Info(format!(
                                "Sauvegarde auto des aperçus : {d}"
                            )));
                        }
                    }
                    Command::SetDewHeater { on } => {
                        let Some(rpc) = jsonrpc.as_ref() else {
                            let _ = evt.send(Event::JsonRpcError(
                                "JSON-RPC indisponible — fermez l’app officielle et reconnectez."
                                    .into(),
                            ));
                            continue;
                        };
                        match rpc.set_dew_heater(on).await {
                            Ok(()) => {
                                let _ = evt.send(Event::DewHeater { on });
                                let _ = evt.send(Event::Info(if on {
                                    "Antibuée activée (JSON-RPC).".into()
                                } else {
                                    "Antibuée désactivée.".into()
                                }));
                            }
                            Err(err) => emit_jsonrpc_fail(&evt, err),
                        }
                    }
                    Command::SetDualBand { on } => {
                        let Some(rpc) = jsonrpc.as_ref() else {
                            let _ = evt.send(Event::JsonRpcError(
                                "JSON-RPC indisponible — fermez l’app officielle et reconnectez."
                                    .into(),
                            ));
                            continue;
                        };
                        let pos = if on {
                            FilterPosition::DualBand
                        } else {
                            FilterPosition::IrCut
                        };
                        match rpc.set_filter(pos).await {
                            Ok(()) => {
                                let _ = evt.send(Event::FilterPosition { pos: pos as u8 });
                                let _ = evt.send(Event::Info(format!(
                                    "Filtre : {}.",
                                    pos.label()
                                )));
                            }
                            Err(err) => emit_jsonrpc_fail(&evt, err),
                        }
                    }
                    Command::StartLiveView => {
                        if jsonrpc.is_none() {
                            let _ = evt.send(Event::JsonRpcError(
                                "JSON-RPC indisponible — fermez l’app officielle et reconnectez."
                                    .into(),
                            ));
                            continue;
                        };
                        let Some(ip) = connected_ip.clone() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion.".into()));
                            continue;
                        };
                        if let Some(c) = client.as_ref() {
                            if capture.take().is_some() {
                                let _ = c.stop_exposure(camera_index).await;
                                let _ = evt.send(Event::Exposing { active: false });
                            }
                        }
                        if let Err(err) = start_live_view_session(
                            &mut live_view,
                            jsonrpc.as_ref(),
                            &ip,
                            camera_index,
                            interop_pem_path.clone(),
                            &evt,
                        )
                        .await
                        {
                            emit_jsonrpc_fail(&evt, err);
                        }
                    }
                    Command::StopLiveView => {
                        stop_live_view(&mut live_view, jsonrpc.as_ref(), &evt).await;
                        let _ = evt.send(Event::Info("Viseur arrêté.".into()));
                    }
                    Command::ProbeCameraExtras => {
                        let Some(c) = client.as_ref() else { continue; };
                        let extras = c.probe_camera_extras(camera_index).await;
                        let _ = evt.send(Event::CameraExtras(extras));
                    }
                    Command::StellariumEnsure {
                        exe_path,
                        port,
                        patch_config,
                    } => {
                        let port = if port == 0 { DEFAULT_PORT } else { port };
                        stellarium_ready = false;
                        stellarium = None;
                        stellarium_gen = stellarium_gen.wrapping_add(1);
                        let gen = stellarium_gen;
                        let _ = evt.send(Event::Stellarium {
                            state: StellariumState::Starting,
                            detail: format!("Remote Control :{port}"),
                        });
                        let evt_bg = evt.clone();
                        let tx = internal_tx.clone();
                        tokio::spawn(async move {
                            match ensure_stellarium_session(exe_path, port, patch_config, &evt_bg)
                                .await
                            {
                                Ok(sc) => {
                                    let _ = tx.send(WorkerMsg::StellariumReady {
                                        gen,
                                        port,
                                        client: sc,
                                    });
                                }
                                Err(()) => {
                                    let _ = tx.send(WorkerMsg::StellariumFailed { gen });
                                }
                            }
                        });
                    }
                    Command::StellariumFocus { target } => {
                        let Some(sc) = stellarium.as_ref() else {
                            let _ = evt.send(Event::Info(
                                "Stellarium n’est pas prêt.".into(),
                            ));
                            continue;
                        };
                        match sc.focus(&target).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info(format!(
                                    "Stellarium : focus sur « {target} »."
                                )));
                                tokio::time::sleep(Duration::from_millis(400)).await;
                                poll_stellarium_selection(
                                    stellarium.as_ref(),
                                    true,
                                    &mut last_sky,
                                    &evt,
                                )
                                .await;
                            }
                            Err(err) => emit_stellarium_fail(&evt, err),
                        }
                    }
                    Command::GotoStellariumSelection => {
                        if last_sky.is_none() {
                            poll_stellarium_selection(
                                stellarium.as_ref(),
                                stellarium_ready,
                                &mut last_sky,
                                &evt,
                            )
                            .await;
                        }
                        let Some(obj) = last_sky.clone() else {
                            let _ = evt.send(Event::HttpError(
                                "Aucun objet sélectionné dans Stellarium.".into(),
                            ));
                            continue;
                        };
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        match do_goto(c, obj.ra_hours, obj.dec_deg, &evt).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Slewing { active: true });
                                let _ = evt.send(Event::Info(format!(
                                    "Pointage Stellarium : {} (AD {:.4} h, Déc {:.3}°).",
                                    obj.name, obj.ra_hours, obj.dec_deg
                                )));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::SyncStellariumView => {
                        let Some(sc) = stellarium.as_ref() else {
                            continue;
                        };
                        let Some(c) = client.as_ref() else {
                            continue;
                        };
                        let st = c.poll_status(camera_index).await;
                        if let (Some(ra), Some(dec)) = (st.ra_hours, st.dec_deg) {
                            match sc.sync_view(ra, dec).await {
                                Ok(()) => {
                                    let _ = evt.send(Event::Info(
                                        "Vue Stellarium alignée sur la monture.".into(),
                                    ));
                                }
                                Err(err) => emit_stellarium_fail(&evt, err),
                            }
                        } else {
                            let _ = evt.send(Event::Info(
                                "Position monture inconnue — sync Stellarium impossible.".into(),
                            ));
                        }
                    }
                    Command::FocuserNudge { index, delta } => {
                        if autofocus.take().is_some() {
                            capture = None;
                            let _ = evt.send(Event::Autofocus { active: false });
                            let _ = evt.send(Event::Info("Autofocus interrompu.".into()));
                        }
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::FocuserError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        let Some(st) = focusers.get(index as usize).cloned() else { continue; };
                        if !st.present {
                            let _ = evt.send(Event::FocuserError(
                                format!("Focuser {index} absent."),
                            ));
                            continue;
                        }
                        let video_live = capture.as_ref().is_some_and(|cap| cap.video);
                        match c.focuser_nudge(index, delta, &st).await {
                            Ok(target) => {
                                let _ = evt.send(Event::Info(format!(
                                    "Focuser {index} : déplacement vers {target}."
                                )));
                                let mut updated = wait_focuser_idle(c, &st).await;
                                updated.last_commanded = Some(target);
                                focusers[index as usize] = updated;
                                let _ = evt.send(Event::Focusers(focusers.clone()));
                                camera_index = index.min(1);
                                let _ = evt.send(Event::Optics { index: camera_index });
                                if !video_live {
                                    let d = focus_refresh_duration(preview_duration);
                                    match begin_capture(c, camera_index, d, true, &evt, false, true)
                                        .await
                                    {
                                        Ok(cap) => {
                                            let _ = evt.send(Event::Info(
                                                format!(
                                                    "Pose courte sur caméra {camera_index} après la mise au point."
                                                ),
                                            ));
                                            capture = Some(cap);
                                        }
                                        Err(err) => emit_cmd_fail(&evt, err),
                                    }
                                }
                            }
                            Err(err) => emit_focuser_fail(&evt, err),
                        }
                    }
                    Command::FocuserGoto { index, position } => {
                        if autofocus.take().is_some() {
                            capture = None;
                            let _ = evt.send(Event::Autofocus { active: false });
                            let _ = evt.send(Event::Info("Autofocus interrompu.".into()));
                        }
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::FocuserError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        match c.focuser_move(index, position).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info(format!(
                                    "Focuser {index} : consigne {position}."
                                )));
                                if let Some(st) = focusers.get(index as usize).cloned() {
                                    let mut updated = wait_focuser_idle(c, &st).await;
                                    updated.last_commanded = Some(position);
                                    focusers[index as usize] = updated;
                                    let _ = evt.send(Event::Focusers(focusers.clone()));
                                }
                                camera_index = index.min(1);
                                let _ = evt.send(Event::Optics { index: camera_index });
                                if !capture.as_ref().is_some_and(|cap| cap.video) {
                                    let d = focus_refresh_duration(preview_duration);
                                    match begin_capture(c, camera_index, d, true, &evt, false, true)
                                        .await
                                    {
                                        Ok(cap) => {
                                            let _ = evt.send(Event::Info(
                                                format!(
                                                    "Pose courte sur caméra {camera_index} après la mise au point."
                                                ),
                                            ));
                                            capture = Some(cap);
                                        }
                                        Err(err) => emit_cmd_fail(&evt, err),
                                    }
                                }
                            }
                            Err(err) => emit_focuser_fail(&evt, err),
                        }
                    }
                    Command::FocuserHalt { index } => {
                        let Some(c) = client.as_ref() else { continue; };
                        if autofocus.take().is_some() {
                            capture = None;
                            let _ = c.stop_exposure(camera_index).await;
                            let _ = evt.send(Event::Exposing { active: false });
                            let _ = evt.send(Event::Autofocus { active: false });
                            let _ = evt.send(Event::Info("Autofocus interrompu.".into()));
                        }
                        match c.focuser_halt(index).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Info(format!(
                                    "Focuser {index} : arrêt."
                                )));
                                if let Some(st) = focusers.get(index as usize).cloned() {
                                    focusers[index as usize] = c.poll_focuser(&st).await;
                                    let _ = evt.send(Event::Focusers(focusers.clone()));
                                }
                            }
                            Err(err) => emit_focuser_fail(&evt, err),
                        }
                    }
                    Command::Autofocus {
                        index,
                        step,
                        duration_s,
                    } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::FocuserError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        let index = index.min(1);
                        let Some(st) = focusers.get(index as usize).cloned() else { continue; };
                        if !st.present {
                            let _ = evt.send(Event::FocuserError(format!("Focuser {index} absent.")));
                            continue;
                        }
                        let Some(current) = effective_focus_position(&st) else {
                            let _ = evt.send(Event::FocuserError(
                                "Position inconnue : autofocus impossible.".into(),
                            ));
                            continue;
                        };
                        let targets = autofocus_targets(current, step, st.max_step);
                        let duration = if duration_s.is_finite() {
                            duration_s.clamp(0.001, 1.0)
                        } else {
                            0.2
                        };
                        camera_index = index;
                        let _ = evt.send(Event::Optics { index });
                        let _ = evt.send(Event::Autofocus { active: true });
                        let _ = evt.send(Event::Info(format!(
                            "Autofocus : {} positions, pas {step}.",
                            targets.len()
                        )));
                        let first = targets[0];
                        autofocus = Some(Autofocus {
                            index,
                            duration,
                            targets,
                            cursor: 0,
                            best_pos: current,
                            best_score: -1.0,
                            phase: AfPhase::Travel {
                                pos: first,
                                then_final: false,
                                since: Instant::now(),
                                saw_motion: false,
                            },
                        });
                        if let Err(err) = travel_to(c, &mut autofocus, &mut capture, &focusers, &evt).await {
                            autofocus = None;
                            let _ = evt.send(Event::Autofocus { active: false });
                            emit_focuser_fail(&evt, err);
                        }
                    }
                    Command::SelectOptics { index } => {
                        let index = index.min(1);
                        if !cameras[index as usize].present && index != 0 {
                            let _ = evt.send(Event::Info(
                                format!("Caméra {index} indisponible."),
                            ));
                            continue;
                        }
                        let optics_changed = camera_index != index;
                        camera_index = index;
                        let _ = evt.send(Event::Optics { index });
                        let label = if index == 0 {
                            "téléobjectif"
                        } else {
                            "grand-angle"
                        };
                        let _ = evt.send(Event::Info(format!(
                            "Optique : caméra {index} ({label}) + focuser {index}."
                        )));
                        // Relancer le viseur sur le bon port (4800 ↔ 4804).
                        if optics_changed && live_view.is_some() {
                            if let Some(ip) = connected_ip.clone() {
                                if let Err(err) = start_live_view_session(
                                    &mut live_view,
                                    jsonrpc.as_ref(),
                                    &ip,
                                    camera_index,
                                    interop_pem_path.clone(),
                                    &evt,
                                )
                                .await
                                {
                                    emit_jsonrpc_fail(&evt, err);
                                }
                            }
                        }
                    }
                }
            }
            msg = internal_rx.recv() => {
                let Some(msg) = msg else { break; };
                match msg {
                    WorkerMsg::ConnectOk {
                        gen,
                        ip,
                        port,
                        telescope,
                        camera,
                        server,
                        client: c,
                        cameras: cams,
                        focusers: foc,
                        status,
                        interop_pem,
                        jsonrpc: rpc,
                    } => {
                        if gen != connect_gen {
                            info!("Connexion ignorée (génération obsolète).");
                            continue;
                        }
                        connecting = false;
                        stop_live_view(&mut live_view, jsonrpc.as_ref(), &evt).await;
                        if let Some(old) = client.take() {
                            old.disconnect_devices().await;
                        }
                        cameras = cams;
                        focusers = foc;
                        camera_index = 0;
                        connected_ip = Some(ip.clone());
                        interop_pem_path = interop_pem;
                        jsonrpc = rpc;
                        client = Some(c);
                        // Connected seulement après installation du client (évite Goto trop tôt).
                        let _ = evt.send(Event::Connected {
                            ip,
                            port,
                            telescope,
                            camera,
                            server,
                        });
                        let _ = evt.send(Event::Cameras(cameras.clone()));
                        let _ = evt.send(Event::Optics { index: 0 });
                        let n_cam = cameras.iter().filter(|cam| cam.present).count();
                        let _ = evt.send(Event::Info(format!(
                            "{n_cam} caméra(s) Alpaca : téléobjectif=0{}.",
                            if cameras[1].present {
                                ", grand-angle=1"
                            } else {
                                ""
                            }
                        )));
                        let _ = evt.send(Event::Status(status));
                        let n = focusers.iter().filter(|f| f.present).count();
                        let _ = evt.send(Event::Focusers(focusers.clone()));
                        if n == 0 {
                            let _ = evt.send(Event::Info(
                                "Aucun focuser Alpaca n’a répondu (focuser/0 et /1).".into(),
                            ));
                        } else {
                            let _ = evt.send(Event::Info(format!(
                                "{n} focuser(s) Alpaca prêt(s)."
                            )));
                        }
                    }
                    WorkerMsg::ConnectFail { gen } => {
                        if gen == connect_gen {
                            connecting = false;
                        }
                    }
                    WorkerMsg::StellariumReady {
                        gen,
                        port,
                        client: sc,
                    } => {
                        if gen != stellarium_gen {
                            continue;
                        }
                        stellarium = Some(sc);
                        stellarium_ready = true;
                        let _ = evt.send(Event::Stellarium {
                            state: StellariumState::Ready,
                            detail: format!("localhost:{port}"),
                        });
                        let _ = evt.send(Event::Info(
                            "Stellarium Remote Control prêt.".into(),
                        ));
                    }
                    WorkerMsg::StellariumFailed { gen } => {
                        if gen != stellarium_gen {
                            continue;
                        }
                        stellarium = None;
                        stellarium_ready = false;
                    }
                }
            }
            _ = poll.tick() => {
                let Some(c) = client.as_ref() else { continue; };
                let mut status = c.poll_status(camera_index).await;
                if jog.is_some() {
                    status.slewing = Some(true);
                } else if status.slewing == Some(false) {
                    let _ = evt.send(Event::Slewing { active: false });
                }
                let shot = capture.as_ref().map(|cap| {
                    let elapsed = cap.started.elapsed().as_secs_f64();
                    let settle = if cap.duration < 0.2 { 0.25 } else { 0.4 };
                    let ready = status.image_ready == Some(true)
                        && elapsed >= cap.duration + settle;
                    let timed_out = elapsed > cap.duration + 25.0;
                    (ready, timed_out, cap.video)
                });
                if let Some((true, _, video)) = shot {
                    capture = None;
                    let frame = c.fetch_preview(camera_index).await;
                    match frame {
                        Ok(frame) => {
                            let measuring = matches!(
                                autofocus.as_ref().map(|job| &job.phase),
                                Some(AfPhase::Measure { .. })
                            );
                            let finishing = matches!(
                                autofocus.as_ref().map(|job| &job.phase),
                                Some(AfPhase::Final)
                            );
                            if measuring {
                                if let Some(job) = autofocus.as_mut() {
                                    if let AfPhase::Measure { pos } = job.phase {
                                        let score = contrast_score(
                                            frame.width,
                                            frame.height,
                                            &frame.rgba,
                                        );
                                        let _ = evt.send(Event::Info(format!(
                                            "Autofocus {pos} : netteté {score:.0}."
                                        )));
                                        if score > job.best_score {
                                            job.best_score = score;
                                            job.best_pos = pos;
                                        }
                                        job.cursor += 1;
                                    }
                                }
                            }
                            last_preview = Some(frame.clone());
                            if let Some(ref dir) = auto_save_dir {
                                let frame_save = frame.clone();
                                let dir = dir.clone();
                                let evt_bg = evt.clone();
                                tokio::spawn(async move {
                                    if let Ok(path) =
                                        save_frame_to_dir_async(frame_save, dir, "session".into())
                                            .await
                                    {
                                        let _ = evt_bg.send(Event::PreviewSaved(path));
                                    }
                                });
                            }
                            emit_preview(&evt, Ok(frame));
                            if measuring {
                                if let Err(err) = advance_autofocus(
                                    c,
                                    &mut autofocus,
                                    &mut capture,
                                    &focusers,
                                    &evt,
                                )
                                .await
                                {
                                    drop_autofocus(&mut autofocus, &evt, "Autofocus interrompu.");
                                    emit_focuser_fail(&evt, err);
                                    let _ = evt.send(Event::Exposing { active: false });
                                }
                            } else if finishing {
                                let best = autofocus.as_ref().map(|job| job.best_pos);
                                drop_autofocus(
                                    &mut autofocus,
                                    &evt,
                                    &best
                                        .map(|pos| format!("Autofocus terminé : position {pos}."))
                                        .unwrap_or_else(|| "Autofocus terminé.".into()),
                                );
                                let _ = evt.send(Event::Exposing { active: false });
                            } else if video {
                                match begin_capture(
                                    c,
                                    camera_index,
                                    preview_duration,
                                    true,
                                    &evt,
                                    true,
                                    false,
                                )
                                .await
                                {
                                    Ok(cap) => capture = Some(cap),
                                    Err(err) => {
                                        emit_cmd_fail(&evt, err);
                                        let _ = evt.send(Event::Exposing { active: false });
                                    }
                                }
                            } else {
                                let _ = evt.send(Event::Exposing { active: false });
                            }
                        }
                        Err(err) => {
                            emit_preview(&evt, Err(err));
                            let _ = evt.send(Event::Exposing { active: false });
                            if video {
                                let _ = c.stop_exposure(camera_index).await;
                            }
                            if autofocus.is_some() {
                                drop_autofocus(&mut autofocus, &evt, "Autofocus interrompu.");
                            }
                        }
                    }
                } else if let Some((false, true, _)) = shot {
                    capture = None;
                    let _ = c.stop_exposure(camera_index).await;
                    let _ = evt.send(Event::Exposing { active: false });
                    if autofocus.is_some() {
                        drop_autofocus(&mut autofocus, &evt, "Autofocus interrompu.");
                    }
                    let _ = evt.send(Event::Info(
                        "Délai de pose dépassé — vérifiez l’état de la caméra.".into(),
                    ));
                }
                let _ = evt.send(Event::Status(status));
                if focusers.iter().any(|f| f.present) {
                    for i in 0..2 {
                        if focusers[i].present {
                            focusers[i] = c.poll_focuser(&focusers[i]).await;
                        }
                    }
                    let _ = evt.send(Event::Focusers(focusers.clone()));
                }
                if let Err(err) = poll_autofocus_travel(
                    c,
                    &mut autofocus,
                    &mut capture,
                    &focusers,
                    &evt,
                )
                .await
                {
                    drop_autofocus(&mut autofocus, &evt, "Autofocus interrompu.");
                    emit_focuser_fail(&evt, err);
                    let _ = evt.send(Event::Exposing { active: false });
                }
            }
            _ = stellarium_poll.tick() => {
                if stellarium_ready {
                    poll_stellarium_selection(
                        stellarium.as_ref(),
                        true,
                        &mut last_sky,
                        &evt,
                    )
                    .await;
                }
            }
            _ = async {
                match jog_deadline {
                    Some(until) => tokio::time::sleep_until(until).await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(prev) = jog.take() {
                    if let Some(c) = client.as_ref() {
                        if let Err(err) = c.move_axis(prev.axis, 0.0).await {
                            let _ = c.move_axis(prev.axis, 0.0).await;
                            pending_jog_alt = None;
                            emit_cmd_fail(&evt, err);
                        } else if let Some(alt) = pending_jog_alt.take() {
                            match start_jog(c, 1, alt, &evt).await {
                                Ok(next) => {
                                    jog = Some(next);
                                }
                                Err(err) => {
                                    let _ = evt.send(Event::Slewing { active: false });
                                    emit_cmd_fail(&evt, err);
                                }
                            }
                        } else {
                            let _ = evt.send(Event::Slewing { active: false });
                            let _ = evt.send(Event::Info("Déplacement terminé.".into()));
                        }
                    }
                }
            }
        }
    }
}

async fn poll_stellarium_selection(
    client: Option<&StellariumClient>,
    ready: bool,
    last_sky: &mut Option<SkyObject>,
    evt: &Sender<Event>,
) {
    if !ready {
        return;
    }
    let Some(sc) = client else { return };
    match sc.selection().await {
        Ok(obj) => {
            let changed = last_sky
                .as_ref()
                .map(|prev| {
                    prev.name != obj.name
                        || (prev.ra_hours - obj.ra_hours).abs() > 1e-6
                        || (prev.dec_deg - obj.dec_deg).abs() > 1e-5
                })
                .unwrap_or(true);
            *last_sky = Some(obj.clone());
            if changed {
                let _ = evt.send(Event::StellariumObject(Some(obj)));
            }
        }
        Err(StellariumError::NoSelection) => {
            if last_sky.take().is_some() {
                let _ = evt.send(Event::StellariumObject(None));
            }
        }
        Err(StellariumError::Unreachable(msg)) => {
            let _ = evt.send(Event::Stellarium {
                state: StellariumState::Offline,
                detail: msg,
            });
        }
        Err(_) => {}
    }
}

fn save_frame_to_dir(frame: &PreviewFrame, dir: &str, prefix: &str) -> Result<String, String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return Err("Dossier de sauvegarde vide.".into());
    }
    let path = std::path::Path::new(dir);
    if !path.exists() {
        std::fs::create_dir_all(path).map_err(|e| format!("Création dossier : {e}"))?;
    }
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
    let file = path.join(format!("{prefix}_{stamp}.jpg"));
    save_preview_jpeg(frame, &file).map_err(|e| e.to_string())?;
    Ok(file.display().to_string())
}

async fn save_frame_to_dir_async(
    frame: PreviewFrame,
    dir: String,
    prefix: String,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || save_frame_to_dir(&frame, &dir, &prefix))
        .await
        .map_err(|e| format!("Sauvegarde interrompue : {e}"))?
}

struct ConnectOk {
    ip: String,
    port: u16,
    telescope: String,
    camera: String,
    server: String,
    client: AlpacaClient,
    cameras: [CameraStatus; 2],
    focusers: [FocuserStatus; 2],
    status: TelescopeStatus,
    interop_pem: Option<std::path::PathBuf>,
    jsonrpc: Option<JsonRpcClient>,
}

/// Connexion Alpaca + JSON-RPC hors du dispatcher (ne bloque pas Connect/Stellarium).
async fn connect_session(
    ip: String,
    port: u16,
    interop_pem: Option<String>,
    evt: &Sender<Event>,
) -> Result<ConnectOk, ()> {
    let c = match AlpacaClient::new(&ip, port) {
        Ok(c) => c,
        Err(err) => {
            emit_connect_fail(evt, &err);
            return Err(());
        }
    };
    let (telescope, camera) = match c.connect_devices().await {
        Ok(v) => v,
        Err(err) => {
            emit_connect_fail(evt, &err);
            return Err(());
        }
    };
    let server = c
        .server_description()
        .await
        .ok()
        .map(|d| {
            format!("{} {}", d.server_name, d.manufacturer_version)
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{ip}:{port}"));
    info!("Connecté à {server}");
    if let Ok(st) = c.get_bool("telescope/0/connected").await {
        let _ = st;
    }
    let cameras = c.connect_cameras().await;
    let focusers = c.connect_focusers().await;
    let mut status = c.poll_status(0).await;
    status.telescope_name.clear();
    let interop_pem_path = match interop_pem
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
    {
        Some(p) => Some(p),
        None => tokio::task::spawn_blocking(|| crate::jsonrpc::discover_interop_pem(None))
            .await
            .ok()
            .flatten(),
    };
    let pem_str = interop_pem_path
        .as_ref()
        .map(|p| p.display().to_string());
    let jsonrpc = open_jsonrpc(&ip, pem_str.as_deref(), evt).await;
    Ok(ConnectOk {
        ip,
        port,
        telescope,
        camera,
        server,
        client: c,
        cameras,
        focusers,
        status,
        interop_pem: interop_pem_path,
        jsonrpc,
    })
}

/// Lancement / attente Stellarium Remote Control en tâche dédiée.
async fn ensure_stellarium_session(
    exe_path: String,
    port: u16,
    patch_config: bool,
    evt: &Sender<Event>,
) -> Result<StellariumClient, ()> {
    let mut need_relaunch = false;
    if patch_config {
        let patch = tokio::task::spawn_blocking(stellarium::ensure_remote_control_autostart)
            .await
            .ok()
            .flatten();
        match patch {
            Some(patch) if patch.changed => {
                need_relaunch = true;
                let _ = evt.send(Event::Info(format!(
                    "Stellarium : plugin Remote Control activé dans {} — redémarrage requis.",
                    patch.path.display()
                )));
            }
            Some(patch) => {
                let _ = evt.send(Event::Info(format!(
                    "Stellarium : Remote Control déjà configuré ({})",
                    patch.path.display()
                )));
            }
            None => {
                let _ = evt.send(Event::Info(
                    "Stellarium : config.ini introuvable — activez Remote Control manuellement."
                        .into(),
                ));
            }
        }
    }
    let sc = match StellariumClient::new("127.0.0.1", port) {
        Ok(sc) => sc,
        Err(err) => {
            let _ = evt.send(Event::Stellarium {
                state: StellariumState::Offline,
                detail: err.to_string(),
            });
            return Err(());
        }
    };
    let already = !need_relaunch && sc.ping().await.is_ok();
    if already {
        return Ok(sc);
    }
    let exe = match tokio::task::spawn_blocking(move || stellarium::resolve_executable(&exe_path))
        .await
    {
        Ok(Some(exe)) => exe,
        _ => {
            let _ = evt.send(Event::Stellarium {
                state: StellariumState::Offline,
                detail: "stellarium.exe introuvable — indiquez le chemin dans Réglages.".into(),
            });
            return Err(());
        }
    };
    if need_relaunch || sc.ping().await.is_err() {
        let _ = evt.send(Event::Info(
            "Fermeture de Stellarium pour recharger le plugin…".into(),
        ));
        let _ = tokio::task::spawn_blocking(stellarium::terminate_stellarium_processes).await;
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    let _ = evt.send(Event::Info(format!(
        "Lancement de Stellarium : {}",
        exe.display()
    )));
    let exe_for_launch = exe.clone();
    if let Err(err) = tokio::task::spawn_blocking(move || stellarium::launch(&exe_for_launch))
        .await
        .unwrap_or_else(|e| Err(StellariumError::Other(e.to_string())))
    {
        let _ = evt.send(Event::Stellarium {
            state: StellariumState::Offline,
            detail: err.to_string(),
        });
        return Err(());
    }
    let _ = evt.send(Event::StellariumSpawned);
    let mut ok = false;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if sc.ping().await.is_ok() {
            ok = true;
            break;
        }
    }
    if ok {
        Ok(sc)
    } else {
        let _ = evt.send(Event::Stellarium {
            state: StellariumState::Offline,
            detail: "Remote Control ne répond pas sur :8090. Dans Stellarium : Plugins → Remote Control → charger au démarrage + Server autostart.".into(),
        });
        Err(())
    }
}

fn emit_stellarium_fail(evt: &Sender<Event>, err: StellariumError) {
    let _ = evt.send(Event::Info(format!("Stellarium : {err}")));
}

struct AxisJog {
    axis: i32,
    until: Instant,
}

struct Capture {
    duration: f64,
    started: Instant,
    video: bool,
}

/// Pose de contrôle après la mise au point.
/// Une pose de jour (moins de 0,2 s) est conservée ; une pose de nuit reste bornée.
fn focus_refresh_duration(preview_duration: f64) -> f64 {
    if preview_duration < 0.2 {
        preview_duration.clamp(0.001, 0.2)
    } else {
        preview_duration.clamp(0.4, 2.0)
    }
}

struct Autofocus {
    index: u8,
    duration: f64,
    targets: Vec<i32>,
    cursor: usize,
    best_pos: i32,
    best_score: f64,
    phase: AfPhase,
}

#[derive(Clone, Copy)]
enum AfPhase {
    Travel {
        pos: i32,
        then_final: bool,
        since: Instant,
        saw_motion: bool,
    },
    Measure { pos: i32 },
    Final,
}

enum TravelTick {
    None,
    Shoot,
    Timeout,
}

/// Positions de l’écart `step` : la courante et trois pas de chaque côté, dans [0, max].
fn autofocus_targets(current: i32, step: i32, max_step: Option<i32>) -> Vec<i32> {
    let step = step.abs().max(1);
    let hi = max_step.unwrap_or(i32::MAX).max(0);
    let mut targets = Vec::new();
    for k in -3..=3 {
        let pos = current.saturating_add(step.saturating_mul(k)).clamp(0, hi);
        if !targets.contains(&pos) {
            targets.push(pos);
        }
    }
    targets.sort_unstable();
    targets
}

fn drop_autofocus(autofocus: &mut Option<Autofocus>, evt: &Sender<Event>, message: &str) {
    if autofocus.take().is_some() {
        let _ = evt.send(Event::Autofocus { active: false });
        let _ = evt.send(Event::Info(message.to_string()));
    }
}

fn travel_tick(job: &mut Autofocus, focusers: &[FocuserStatus; 2], busy: bool) -> TravelTick {
    let AfPhase::Travel {
        pos,
        since,
        saw_motion,
        ..
    } = &mut job.phase
    else {
        return TravelTick::None;
    };
    if busy {
        return TravelTick::None;
    }
    if since.elapsed() > Duration::from_secs(20) {
        return TravelTick::Timeout;
    }
    let st = focusers.get(job.index as usize);
    let here = st.and_then(effective_focus_position);
    let moving = st.and_then(|s| s.is_moving) == Some(true);
    if moving {
        *saw_motion = true;
        return TravelTick::None;
    }
    if here == Some(*pos) || *saw_motion {
        TravelTick::Shoot
    } else {
        TravelTick::None
    }
}

async fn begin_af_exposure(
    c: &AlpacaClient,
    autofocus: &mut Option<Autofocus>,
    capture: &mut Option<Capture>,
    evt: &Sender<Event>,
) -> Result<(), AlpacaError> {
    let Some(job) = autofocus.as_ref() else {
        return Ok(());
    };
    let (pos, then_final, duration, index) = match job.phase {
        AfPhase::Travel {
            pos, then_final, ..
        } => (pos, then_final, job.duration, job.index),
        _ => return Ok(()),
    };
    if capture.is_some() {
        return Ok(());
    }
    let cap = begin_capture(c, index, duration, true, evt, false, false).await?;
    *capture = Some(cap);
    if let Some(job) = autofocus.as_mut() {
        job.phase = if then_final {
            AfPhase::Final
        } else {
            AfPhase::Measure { pos }
        };
    }
    let _ = evt.send(Event::Exposing { active: true });
    Ok(())
}

async fn travel_to(
    c: &AlpacaClient,
    autofocus: &mut Option<Autofocus>,
    capture: &mut Option<Capture>,
    focusers: &[FocuserStatus; 2],
    evt: &Sender<Event>,
) -> Result<(), AlpacaError> {
    let Some(job) = autofocus.as_ref() else {
        return Ok(());
    };
    let (pos, index) = match job.phase {
        AfPhase::Travel { pos, .. } => (pos, job.index),
        _ => return Ok(()),
    };
    let here = focusers
        .get(index as usize)
        .and_then(effective_focus_position);
    let moving = focusers
        .get(index as usize)
        .and_then(|st| st.is_moving)
        == Some(true);
    if here == Some(pos) && !moving {
        begin_af_exposure(c, autofocus, capture, evt).await
    } else {
        c.focuser_move(index, pos).await
    }
}

async fn advance_autofocus(
    c: &AlpacaClient,
    autofocus: &mut Option<Autofocus>,
    capture: &mut Option<Capture>,
    focusers: &[FocuserStatus; 2],
    evt: &Sender<Event>,
) -> Result<(), AlpacaError> {
    let Some(job) = autofocus.as_mut() else {
        return Ok(());
    };
    let (pos, then_final) = if job.cursor < job.targets.len() {
        (job.targets[job.cursor], false)
    } else {
        (job.best_pos, true)
    };
    job.phase = AfPhase::Travel {
        pos,
        then_final,
        since: Instant::now(),
        saw_motion: false,
    };
    travel_to(c, autofocus, capture, focusers, evt).await
}

async fn poll_autofocus_travel(
    c: &AlpacaClient,
    autofocus: &mut Option<Autofocus>,
    capture: &mut Option<Capture>,
    focusers: &[FocuserStatus; 2],
    evt: &Sender<Event>,
) -> Result<(), AlpacaError> {
    let tick = match autofocus.as_mut() {
        Some(job) => travel_tick(job, focusers, capture.is_some()),
        None => TravelTick::None,
    };
    match tick {
        TravelTick::None => Ok(()),
        TravelTick::Shoot => begin_af_exposure(c, autofocus, capture, evt).await,
        TravelTick::Timeout => {
            if let Some(job) = autofocus.as_ref() {
                let _ = c.focuser_halt(job.index).await;
            }
            Err(AlpacaError::Other(
                "Le focuser n’a pas atteint la position d’autofocus.".into(),
            ))
        }
    }
}

async fn begin_capture(
    c: &AlpacaClient,
    camera: u8,
    duration_s: f64,
    light: bool,
    evt: &Sender<Event>,
    video: bool,
    announce: bool,
) -> Result<Capture, AlpacaError> {
    let cam = camera.min(1);
    let _ = c.stop_exposure(cam).await;
    c.start_exposure(cam, duration_s, light).await?;
    if announce {
        let pose = crate::config::format_exposure(duration_s);
        let msg = if video {
            format!("Vidéo de jour : poses de {pose} sur caméra {cam}.")
        } else {
            format!("Pose de {pose} sur caméra {cam}.")
        };
        let _ = evt.send(Event::Exposing { active: true });
        let _ = evt.send(Event::Info(msg));
    }
    Ok(Capture {
        duration: duration_s,
        started: Instant::now(),
        video,
    })
}

async fn wait_focuser_idle(c: &AlpacaClient, st: &FocuserStatus) -> FocuserStatus {
    let mut latest = c.poll_focuser(st).await;
    for _ in 0..20 {
        if latest.is_moving != Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        latest = c.poll_focuser(&latest).await;
    }
    latest
}

async fn do_goto(
    c: &AlpacaClient,
    ra_hours: f64,
    dec_deg: f64,
    evt: &Sender<Event>,
) -> Result<(), AlpacaError> {
    let parked = c.at_park().await.unwrap_or(false);
    if parked {
        let _ = evt.send(Event::Info(
            "Télescope au parc : envoi du déverrouillage (unpark)…".into(),
        ));
        c.unpark().await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    match c.slew_async(ra_hours, dec_deg).await {
        Ok(()) => {
            let _ = c.set_tracking(true).await;
            Ok(())
        }
        Err(AlpacaError::Device { code: 1032, .. }) => {
            let _ = evt.send(Event::Info(
                "Erreur 1032 : tentative de déverrouillage puis nouvel essai…".into(),
            ));
            c.unpark().await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            c.slew_async(ra_hours, dec_deg).await?;
            let _ = c.set_tracking(true).await;
            Ok(())
        }
        Err(err) => Err(err),
    }
}

async fn start_jog(
    c: &AlpacaClient,
    axis: i32,
    degrees: f64,
    evt: &Sender<Event>,
) -> Result<AxisJog, AlpacaError> {
    let (rate, seconds) = jog_motion(degrees, c.axis_max_rate(axis));
    let parked = c.at_park().await.unwrap_or(false);
    if parked {
        let _ = evt.send(Event::Info(
            "Télescope au parc : envoi du déverrouillage (unpark)…".into(),
        ));
        c.unpark().await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    match c.move_axis(axis, rate).await {
        Ok(()) => Ok(AxisJog {
            axis,
            until: Instant::now() + Duration::from_secs_f64(seconds),
        }),
        Err(AlpacaError::Device { code: 1032, .. }) => {
            let _ = evt.send(Event::Info(
                "Erreur 1032 : tentative de déverrouillage puis nouvel essai…".into(),
            ));
            c.unpark().await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            c.move_axis(axis, rate).await?;
            Ok(AxisJog {
                axis,
                until: Instant::now() + Duration::from_secs_f64(seconds),
            })
        }
        Err(err) => Err(err),
    }
}

/// Taux signé (°/s) et durée (s) pour parcourir `degrees`.
fn jog_motion(degrees: f64, max_rate: f64) -> (f64, f64) {
    let distance = degrees.abs();
    let ceiling = max_rate.max(0.3);
    let rate = (distance / 0.8).clamp(0.3, ceiling);
    (rate.copysign(degrees), distance / rate)
}

fn emit_preview(evt: &Sender<Event>, result: Result<PreviewFrame, AlpacaError>) {
    match result {
        Ok(frame) => {
            let _ = evt.send(Event::Preview(frame));
        }
        Err(AlpacaError::Preview(msg)) => {
            let _ = evt.send(Event::PreviewUnavailable(msg));
        }
        Err(err) => emit_cmd_fail(evt, err),
    }
}

struct LiveViewTask {
    stop: tokio::sync::watch::Sender<bool>,
    join: tokio::task::JoinHandle<()>,
    /// `true` = la vue `iscope_*` tourne sur le JSON-RPC principal (4700).
    stop_main_view: bool,
}

async fn start_live_view_session(
    live_view: &mut Option<LiveViewTask>,
    main_rpc: Option<&JsonRpcClient>,
    ip: &str,
    camera_index: u8,
    interop_pem: Option<std::path::PathBuf>,
    evt: &Sender<Event>,
) -> Result<(), JsonRpcError> {
    stop_live_view(live_view, main_rpc, evt).await;
    let wide = camera_index >= 1;
    if !wide {
        let rpc = main_rpc.ok_or_else(|| {
            JsonRpcError::Other("JSON-RPC 4700 indisponible pour le viseur télé.".into())
        })?;
        rpc.start_view("star").await?;
    }
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let evt_bg = evt.clone();
    let ip = ip.to_string();
    let join = tokio::spawn(async move {
        run_live_view_loop(ip, wide, interop_pem, stop_rx, evt_bg).await;
    });
    *live_view = Some(LiveViewTask {
        stop: stop_tx,
        join,
        stop_main_view: !wide,
    });
    Ok(())
}

async fn open_jsonrpc(
    ip: &str,
    interop_pem: Option<&str>,
    evt: &Sender<Event>,
) -> Option<JsonRpcClient> {
    let pem = interop_pem
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    match JsonRpcClient::connect_with(
        ip,
        ConnectOptions {
            interop_pem: pem,
            ..ConnectOptions::default()
        },
    )
    .await
    {
        Ok(rpc) => {
            let heater = rpc.get_dew_heater().await.unwrap_or(false);
            let filter = rpc.get_filter().await.ok();
            // Réduit les vocaux « update the app » / bips (best-effort).
            match rpc.mute_beeps().await {
                Ok(()) => {
                    let _ = evt.send(Event::Info(
                        "Volume firmware coupé (beep_volume=close).".into(),
                    ));
                }
                Err(err) => {
                    let _ = evt.send(Event::Info(format!(
                        "Impossible de couper le volume firmware : {err}"
                    )));
                }
            }
            let _ = evt.send(Event::JsonRpcReady {
                ok: true,
                detail: format!("JSON-RPC :{} OK (auth ok)", crate::jsonrpc::CONTROL_PORT),
            });
            let _ = evt.send(Event::DewHeater { on: heater });
            if let Some(pos) = filter {
                let _ = evt.send(Event::FilterPosition { pos: pos as u8 });
            }
            let _ = evt.send(Event::Info(
                "Canal JSON-RPC (4700) authentifié — antibuée, Dual-Band, viseur.".into(),
            ));
            Some(rpc)
        }
        Err(err) => {
            let detail = err.to_string();
            warn!("{detail}");
            let _ = evt.send(Event::JsonRpcReady {
                ok: false,
                detail: detail.clone(),
            });
            let _ = evt.send(Event::Info(format!(
                "Alpaca OK, mais JSON-RPC indisponible : {detail}"
            )));
            None
        }
    }
}

async fn stop_live_view(
    live_view: &mut Option<LiveViewTask>,
    rpc: Option<&JsonRpcClient>,
    evt: &Sender<Event>,
) {
    let Some(task) = live_view.take() else {
        return;
    };
    let stop_main = task.stop_main_view;
    let _ = task.stop.send(true);
    let _ = task.join.await;
    if stop_main {
        if let Some(rpc) = rpc {
            let _ = rpc.stop_view().await;
        }
    }
    let _ = evt.send(Event::LiveView { active: false });
}

async fn run_live_view_loop(
    ip: String,
    wide: bool,
    interop_pem: Option<std::path::PathBuf>,
    mut stop: tokio::sync::watch::Receiver<bool>,
    evt: Sender<Event>,
) {
    // Grand-angle = second imageur (4702 + 4804), pas le flux télé 4800.
    let wide_rpc = if wide {
        match JsonRpcClient::connect_with(
            &ip,
            ConnectOptions {
                interop_pem: interop_pem.clone(),
                control_port: WIDE_CONTROL_PORT,
            },
        )
        .await
        {
            Ok(rpc) => {
                // Sur 4702, start_view peut ne pas répondre : on tente puis on
                // ouvre quand même le flux 4804.
                if let Err(err) = rpc.start_view_best_effort("star").await {
                    let _ = evt.send(Event::Info(format!(
                        "Viseur grand-angle : start_view ignoré ({err}) — essai flux 4804."
                    )));
                }
                Some(rpc)
            }
            Err(err) => {
                let _ = evt.send(Event::JsonRpcError(format!(
                    "Grand-angle JSON-RPC :{WIDE_CONTROL_PORT} injoignable : {err}"
                )));
                let _ = evt.send(Event::LiveView { active: false });
                return;
            }
        }
    } else {
        None
    };

    let image_port = if wide { WIDE_IMAGE_PORT } else { IMAGE_PORT };
    let mut client = match ImagingClient::connect_port(&ip, image_port).await {
        Ok(c) => c,
        Err(err) => {
            let _ = evt.send(Event::JsonRpcError(err.to_string()));
            let _ = evt.send(Event::LiveView { active: false });
            if let Some(rpc) = wide_rpc.as_ref() {
                let _ = rpc.stop_view().await;
            }
            return;
        }
    };
    // Heartbeat d’abord (comme l’app officielle), puis demande de flux.
    if let Err(err) = client.heartbeat().await {
        let _ = evt.send(Event::JsonRpcError(err.to_string()));
        let _ = evt.send(Event::LiveView { active: false });
        if let Some(rpc) = wide_rpc.as_ref() {
            let _ = rpc.stop_view().await;
        }
        return;
    }
    if let Err(err) = client.begin_streaming().await {
        let _ = evt.send(Event::JsonRpcError(err.to_string()));
        let _ = evt.send(Event::LiveView { active: false });
        if let Some(rpc) = wide_rpc.as_ref() {
            let _ = rpc.stop_view().await;
        }
        return;
    }
    let optic = if wide { "grand-angle" } else { "téléobjectif" };
    let _ = evt.send(Event::LiveView { active: true });
    let _ = evt.send(Event::Info(format!(
        "Viseur {optic} démarré (TCP {image_port}) — attente des trames…"
    )));
    info!("viseur {optic} : begin_streaming OK sur :{image_port}");
    let mut last_hb = Instant::now();
    let mut got_frame = false;
    loop {
        if *stop.borrow() {
            break;
        }
        if last_hb.elapsed() >= Duration::from_secs(4) {
            if client.heartbeat().await.is_err() {
                warn!("viseur : heartbeat échoué");
                break;
            }
            last_hb = Instant::now();
        }
        // Ne pas couper next_image_frame avec un timeout court : une trame
        // Bayer 1080p (~4 Mo) dépasse facilement 800 ms, et annuler mid-read
        // désynchronise le socket pour de bon.
        tokio::select! {
            _ = stop.changed() => {
                if *stop.borrow() {
                    break;
                }
            }
            result = client.next_image_frame() => {
                match result {
                    Ok(raw) => {
                        let w = raw.width;
                        let h = raw.height;
                        let img_type = raw.img_type;
                        match tokio::task::spawn_blocking(move || frame_to_preview(&raw)).await {
                            Ok(Ok(frame)) => {
                                if !got_frame {
                                    got_frame = true;
                                    info!(
                                        "viseur {optic} : première trame {}×{} type={}",
                                        w, h, img_type
                                    );
                                    let _ = evt.send(Event::Info(format!(
                                        "Viseur {optic} : image {}×{}.",
                                        frame.width, frame.height
                                    )));
                                }
                                let _ = evt.send(Event::Preview(frame));
                            }
                            Ok(Err(ImagingError::Skip(_))) => {}
                            Ok(Err(err)) => {
                                warn!("trame viseur type={img_type} {w}×{h} : {err}");
                            }
                            Err(err) => {
                                warn!("décodage viseur annulé : {err}");
                            }
                        }
                    }
                    Err(ImagingError::Disconnected) => break,
                    Err(err) => {
                        let _ = evt.send(Event::JsonRpcError(err.to_string()));
                        break;
                    }
                }
            }
        }
    }
    let _ = client.stop_streaming().await;
    if let Some(rpc) = wide_rpc {
        let _ = rpc.stop_view().await;
    }
    if !got_frame {
        let _ = evt.send(Event::JsonRpcError(format!(
            "Viseur {optic} : aucune trame reçue (bras ouvert ? app officielle fermée ?)."
        )));
    }
    let _ = evt.send(Event::LiveView { active: false });
}

fn emit_jsonrpc_fail(evt: &Sender<Event>, err: JsonRpcError) {
    let _ = evt.send(Event::JsonRpcError(err.to_string()));
}

fn emit_connect_fail(evt: &Sender<Event>, err: &AlpacaError) {
    warn!("Connexion : {err}");
    match classify_connect_error(err) {
        ConnectKind::AlpacaOffOrOffline => {
            let _ = evt.send(Event::AlpacaDisabled(err.to_string()));
        }
        ConnectKind::Http => {
            let _ = evt.send(Event::HttpError(err.to_string()));
        }
    }
}

fn emit_focuser_fail(evt: &Sender<Event>, err: AlpacaError) {
    warn!("Focuser : {err}");
    let _ = evt.send(Event::FocuserError(err.to_string()));
}

fn emit_cmd_fail(evt: &Sender<Event>, err: AlpacaError) {
    warn!("{err}");
    if err.is_unreachable() {
        let _ = evt.send(Event::AlpacaDisabled(err.to_string()));
    } else {
        let _ = evt.send(Event::HttpError(err.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::focus_refresh_duration;

    #[test]
    fn day_preview_stays_short_and_night_preview_stays_bounded() {
        assert!((focus_refresh_duration(0.008) - 0.008).abs() < 1e-9);
        assert!((focus_refresh_duration(1.0) - 1.0).abs() < 1e-9);
        assert!((focus_refresh_duration(10.0) - 2.0).abs() < 1e-9);
        assert!((focus_refresh_duration(0.3) - 0.4).abs() < 1e-9);
    }

    #[test]
    fn autofocus_walks_three_steps_each_side_inside_the_range() {
        assert_eq!(
            super::autofocus_targets(1000, 50, Some(2000)),
            vec![850, 900, 950, 1000, 1050, 1100, 1150]
        );
        assert_eq!(
            super::autofocus_targets(40, 50, Some(200)),
            vec![0, 40, 90, 140, 190]
        );
        assert_eq!(super::autofocus_targets(10, -20, Some(15)), vec![0, 10, 15]);
    }
}
