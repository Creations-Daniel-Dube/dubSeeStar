use std::sync::mpsc::Sender;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{interval, Instant};
use tracing::{info, warn};

use crate::alpaca::{
    classify_connect_error, discover, AlpacaClient, AlpacaError, ConnectKind, DiscoveredDevice,
    CameraStatus, FocuserStatus, PreviewFrame, TelescopeStatus,
};

#[derive(Debug)]
pub enum Command {
    Scan { extra_ip: Option<String> },
    Connect { ip: String, port: u16 },
    Disconnect,
    Goto { ra_hours: f64, dec_deg: f64 },
    Jog { axis: i32, degrees: f64 },
    AbortSlew,
    StartExposure { duration_s: f64, light: bool },
    StopExposure,
    FetchPreview,
    FocuserNudge { index: u8, delta: i32 },
    FocuserGoto { index: u8, position: i32 },
    FocuserHalt { index: u8 },
    SelectOptics { index: u8 },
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
    Slewing { active: bool },
    Exposing { active: bool },
    HttpError(String),
    AlpacaDisabled(String),
    Info(String),
    Focusers([FocuserStatus; 2]),
    FocuserError(String),
    Cameras([CameraStatus; 2]),
    Optics { index: u8 },
}

pub async fn run(mut cmd_rx: UnboundedReceiver<Command>, evt: Sender<Event>) {
    let mut client: Option<AlpacaClient> = None;
    let mut poll = interval(Duration::from_millis(250));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut capture: Option<Capture> = None;
    let mut preview_duration = 1.0_f64;
    let mut focusers: [FocuserStatus; 2] = Default::default();
    let mut cameras: [CameraStatus; 2] = Default::default();
    let mut camera_index: u8 = 0;
    let mut jog: Option<AxisJog> = None;

    loop {
        let jog_deadline = jog.as_ref().map(|j| j.until);
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break; };
                match cmd {
                    Command::Scan { extra_ip } => {
                        let _ = evt.send(Event::ScanStarted);
                        let extra = extra_ip.clone();
                        let devices = discover(extra.as_deref()).await;
                        if devices.is_empty() {
                            let _ = evt.send(Event::Info(
                                "Aucun appareil Alpaca n’a répondu. Vous pouvez saisir l’IP manuellement.".into(),
                            ));
                        }
                        let _ = evt.send(Event::ScanFinished { devices });
                    }
                    Command::Connect { ip, port } => {
                        let _ = evt.send(Event::Connecting { ip: ip.clone(), port });
                        match AlpacaClient::new(&ip, port) {
                            Ok(c) => match c.connect_devices().await {
                                Ok((telescope, camera)) => {
                                    let server = c
                                        .server_description()
                                        .await
                                        .ok()
                                        .map(|d| {
                                            format!(
                                                "{} {}",
                                                d.server_name,
                                                d.manufacturer_version
                                            )
                                            .trim()
                                            .to_string()
                                        })
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| format!("{ip}:{port}"));
                                    info!("Connecté à {server}");
                                    let _ = evt.send(Event::Connected {
                                        ip,
                                        port,
                                        telescope,
                                        camera,
                                        server,
                                    });
                                    if let Ok(st) = c.get_bool("telescope/0/connected").await {
                                        let _ = st;
                                    }
                                    cameras = c.connect_cameras().await;
                                    let _ = evt.send(Event::Cameras(cameras.clone()));
                                    camera_index = 0;
                                    let _ = evt.send(Event::Optics { index: 0 });
                                    let n_cam = cameras.iter().filter(|c| c.present).count();
                                    let _ = evt.send(Event::Info(format!(
                                        "{n_cam} caméra(s) Alpaca : téléobjectif=0{}.",
                                        if cameras[1].present {
                                            ", grand-angle=1"
                                        } else {
                                            ""
                                        }
                                    )));
                                    let mut status = c.poll_status(camera_index).await;
                                    status.telescope_name.clear();
                                    let _ = evt.send(Event::Status(status));
                                    focusers = c.connect_focusers().await;
                                    let n = focusers.iter().filter(|f| f.present).count();
                                    let _ = evt.send(Event::Focusers(focusers.clone()));
                                    if n == 0 {
                                        let _ = evt.send(Event::Info(
                                            "Aucun focuser Alpaca n’a répondu (focuser/0 et /1)."
                                                .into(),
                                        ));
                                    } else {
                                        let _ = evt.send(Event::Info(format!(
                                            "{n} focuser(s) Alpaca prêt(s)."
                                        )));
                                    }
                                    client = Some(c);
                                }
                                Err(err) => {
                                    emit_connect_fail(&evt, &err);
                                    client = None;
                                }
                            },
                            Err(err) => emit_connect_fail(&evt, &err),
                        }
                    }
                    Command::Disconnect => {
                        if let Some(j) = jog.take() {
                            if let Some(c) = client.as_ref() {
                                let _ = c.move_axis(j.axis, 0.0).await;
                            }
                        }
                        if let Some(c) = client.take() {
                            c.disconnect_devices().await;
                        }
                        capture = None;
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
                    Command::StartExposure { duration_s, light } => {
                        let Some(c) = client.as_ref() else {
                            let _ = evt.send(Event::HttpError("Pas de connexion Alpaca.".into()));
                            continue;
                        };
                        preview_duration = duration_s.max(0.2);
                        match begin_capture(c, camera_index, preview_duration, light, &evt).await {
                            Ok(cap) => capture = Some(cap),
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::StopExposure => {
                        let Some(c) = client.as_ref() else { continue; };
                        capture = None;
                        match c.stop_exposure(camera_index).await {
                            Ok(()) => {
                                let _ = evt.send(Event::Exposing { active: false });
                                let _ = evt.send(Event::Info("Pose arrêtée.".into()));
                            }
                            Err(err) => emit_cmd_fail(&evt, err),
                        }
                    }
                    Command::FetchPreview => {
                        let Some(c) = client.as_ref() else { continue; };
                        let d = preview_duration.clamp(0.4, 2.0);
                        match begin_capture(c, camera_index, d, true, &evt).await {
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
                    Command::FocuserNudge { index, delta } => {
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
                                let d = preview_duration.clamp(0.4, 2.0);
                                match begin_capture(c, camera_index, d, true, &evt).await {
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
                            Err(err) => emit_focuser_fail(&evt, err),
                        }
                    }
                    Command::FocuserGoto { index, position } => {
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
                                let d = preview_duration.clamp(0.4, 2.0);
                                match begin_capture(c, camera_index, d, true, &evt).await {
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
                            Err(err) => emit_focuser_fail(&evt, err),
                        }
                    }
                    Command::FocuserHalt { index } => {
                        let Some(c) = client.as_ref() else { continue; };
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
                    Command::SelectOptics { index } => {
                        let index = index.min(1);
                        if !cameras[index as usize].present && index != 0 {
                            let _ = evt.send(Event::Info(
                                format!("Caméra {index} indisponible."),
                            ));
                            continue;
                        }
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
                if let Some(cap) = &capture {
                    let elapsed = cap.started.elapsed().as_secs_f64();
                    let ready = status.image_ready == Some(true);
                    if elapsed >= cap.duration + 0.4 && ready {
                        capture = None;
                        let _ = evt.send(Event::Exposing { active: false });
                        emit_preview(&evt, c.fetch_preview(camera_index).await);
                    } else if elapsed > cap.duration + 25.0 {
                        capture = None;
                        let _ = evt.send(Event::Exposing { active: false });
                        let _ = evt.send(Event::Info(
                            "Délai de pose dépassé — vérifiez l’état de la caméra.".into(),
                        ));
                    }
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
                            emit_cmd_fail(&evt, err);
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

struct AxisJog {
    axis: i32,
    until: Instant,
}

struct Capture {
    duration: f64,
    started: Instant,
}

async fn begin_capture(
    c: &AlpacaClient,
    camera: u8,
    duration_s: f64,
    light: bool,
    evt: &Sender<Event>,
) -> Result<Capture, AlpacaError> {
    let cam = camera.min(1);
    let _ = c.stop_exposure(cam).await;
    c.start_exposure(cam, duration_s, light).await?;
    let _ = evt.send(Event::Exposing { active: true });
    let _ = evt.send(Event::Info(format!(
        "Pose de {duration_s:.1} s sur caméra {cam}."
    )));
    Ok(Capture {
        duration: duration_s,
        started: Instant::now(),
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
    let (rate, seconds) = jog_motion(degrees);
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

/// Taux signé (°/s) et durée (s) pour parcourir `degrees`. Plafond 2 °/s.
fn jog_motion(degrees: f64) -> (f64, f64) {
    let distance = degrees.abs();
    let rate = (distance / 0.8).clamp(0.3, 2.0);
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
