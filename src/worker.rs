use std::sync::mpsc::Sender;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{interval, Instant};
use tracing::{info, warn};

use crate::alpaca::{
    classify_connect_error, contrast_score, discover, effective_focus_position, AlpacaClient,
    AlpacaError, CameraStatus, ConnectKind, DiscoveredDevice, FocuserStatus, PreviewFrame,
    TelescopeStatus,
};

#[derive(Debug)]
pub enum Command {
    Scan { extra_ip: Option<String> },
    Connect { ip: String, port: u16 },
    Disconnect,
    Goto { ra_hours: f64, dec_deg: f64 },
    Jog { axis: i32, degrees: f64 },
    AbortSlew,
    StartExposure {
        duration_s: f64,
        light: bool,
        /// Enchaîne les poses jusqu’à `StopExposure` (vidéo de jour).
        video: bool,
    },
    StopExposure,
    /// Durée utilisée pour la pose de contrôle après un pas de mise au point.
    SetPreviewDuration { duration_s: f64 },
    SetTracking { on: bool },
    FetchPreview,
    FocuserNudge { index: u8, delta: i32 },
    FocuserGoto { index: u8, position: i32 },
    FocuserHalt { index: u8 },
    /// Sept poses autour de la position courante. `duration_s` est plafonné à 1 s.
    Autofocus { index: u8, step: i32, duration_s: f64 },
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
    Autofocus { active: bool },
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
    let mut autofocus: Option<Autofocus> = None;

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
