use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, RichText, TextureHandle, TextureOptions, Ui, Vec2,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::alpaca::{
    camera_state_label, click_to_altaz_offset, effective_focus_position, paired_channel,
    CameraExtras, CameraStatus, DiscoveredDevice, FocuserStatus, TelescopeStatus,
};
use crate::config::{self, Config};
use crate::i18n;
use crate::stellarium::{SkyObject, StellariumState};
use crate::worker::{Command, Event};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Banner {
    Empty,
    Scanning,
    NotFound,
    Connecting,
    Connected,
    Slewing,
    Exposing,
    HttpError,
    AlpacaDisabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Connection,
    Settings,
    Trials,
    DeepSky,
    Planetary,
    Landscape,
    Other,
}

impl Page {
    const ALL: [Page; 7] = [
        Page::Connection,
        Page::Settings,
        Page::Trials,
        Page::DeepSky,
        Page::Planetary,
        Page::Landscape,
        Page::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Connection => i18n::PAGE_CONNECTION,
            Page::Settings => i18n::PAGE_SETTINGS,
            Page::Trials => i18n::PAGE_TRIALS,
            Page::DeepSky => i18n::PAGE_DEEP_SKY,
            Page::Planetary => i18n::PAGE_PLANETARY,
            Page::Landscape => i18n::LANDSCAPE,
            Page::Other => i18n::PAGE_OTHER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandscapeKind {
    Photo,
    Video,
}

pub struct SeeStarApp {
    cmd: UnboundedSender<Command>,
    evt: Receiver<Event>,
    config: Config,
    ip: String,
    port: String,
    ra_input: String,
    dec_input: String,
    duration_s: String,
    light: bool,
    banner: Banner,
    banner_detail: String,
    devices: Vec<DiscoveredDevice>,
    connected: bool,
    slewing: bool,
    exposing: bool,
    preview_loading: bool,
    status: TelescopeStatus,
    telescope_label: String,
    camera_label: String,
    server_label: String,
    connected_ip: String,
    logs: Vec<LogLine>,
    preview: Option<TextureHandle>,
    preview_caption: String,
    last_save: Instant,
    focusers: [FocuserStatus; 2],
    cameras: [CameraStatus; 2],
    selected_optics: u8,
    focus_step: String,
    altaz_step: String,
    focus_goto: String,
    focuser_error: String,
    page: Page,
    page_notice: String,
    landscape_kind: LandscapeKind,
    landscape_photo_s: String,
    landscape_video_s: String,
    landscape_video: bool,
    landscape_video_arm: bool,
    autofocusing: bool,
    stellarium_state: StellariumState,
    stellarium_detail: String,
    stellarium_object: Option<SkyObject>,
    last_target: Option<SkyObject>,
    session_active: bool,
    session_arm: bool,
    tracking_before_landscape: Option<bool>,
    camera_extras: CameraExtras,
    preview_size: Option<(u32, u32)>,
    stellarium_port_s: String,
    click_feedback: Option<(f32, f32, Instant)>,
    resume_live_after_jog: bool,
    /// true si dubseestar a lancé Stellarium dans cette session.
    stellarium_spawned_by_us: bool,
    jsonrpc_ok: bool,
    jsonrpc_detail: String,
    dew_heater_on: bool,
    dual_band_on: bool,
    live_view_active: bool,
    live_ae: bool,
    live_ae_status: String,
}

struct LogLine {
    time: String,
    text: String,
    warn: bool,
}

impl SeeStarApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cmd: UnboundedSender<Command>,
        evt: Receiver<Event>,
        config: Config,
    ) -> Self {
        apply_theme(&cc.egui_ctx);
        let focus_step = config.last_focus_step.to_string();
        let altaz_step = format_duration(config.last_altaz_step);
        let landscape_photo_s = exposure_field(config.landscape_photo_s, PHOTO_STOPS);
        let landscape_video_s = exposure_field(config.landscape_video_s, VIDEO_STOPS);
        let stellarium_port_s = config.stellarium_port.to_string();
        let mut app = Self {
            cmd,
            evt,
            ip: config.last_ip.clone(),
            port: config.last_port.to_string(),
            ra_input: config.last_ra.clone(),
            dec_input: config.last_dec.clone(),
            duration_s: exposure_field(config.last_exposure_s, TRIAL_STOPS),
            light: true,
            config,
            banner: Banner::Empty,
            banner_detail: String::new(),
            devices: Vec::new(),
            connected: false,
            slewing: false,
            exposing: false,
            preview_loading: false,
            status: TelescopeStatus::default(),
            telescope_label: String::new(),
            camera_label: String::new(),
            server_label: String::new(),
            connected_ip: String::new(),
            logs: Vec::new(),
            preview: None,
            preview_caption: String::new(),
            last_save: Instant::now(),
            focusers: Default::default(),
            cameras: Default::default(),
            selected_optics: 0,
            focus_step,
            altaz_step,
            focus_goto: String::new(),
            focuser_error: String::new(),
            page: Page::Connection,
            page_notice: String::new(),
            landscape_kind: LandscapeKind::Photo,
            landscape_photo_s,
            landscape_video_s,
            landscape_video: false,
            autofocusing: false,
            landscape_video_arm: false,
            stellarium_state: StellariumState::Offline,
            stellarium_detail: String::new(),
            stellarium_object: None,
            last_target: None,
            session_active: false,
            session_arm: false,
            tracking_before_landscape: None,
            camera_extras: CameraExtras::default(),
            preview_size: None,
            stellarium_port_s,
            click_feedback: None,
            resume_live_after_jog: false,
            stellarium_spawned_by_us: false,
            jsonrpc_ok: false,
            jsonrpc_detail: String::new(),
            dew_heater_on: false,
            dual_band_on: false,
            live_view_active: false,
            live_ae: true,
            live_ae_status: String::new(),
        };
        let duration = app.config.last_exposure_s.clamp(0.001, 30.0);
        app.send(Command::SetPreviewDuration {
            duration_s: duration,
        });
        if !app.config.last_save_dir.trim().is_empty() {
            app.send(Command::SetAutoSave {
                dir: Some(app.config.last_save_dir.clone()),
            });
        }
        if app.config.stellarium_autostart {
            app.ensure_stellarium();
        }
        app
    }

    fn ensure_stellarium(&mut self) {
        let port = self
            .stellarium_port_s
            .trim()
            .parse()
            .unwrap_or(self.config.stellarium_port);
        let cleaned = self.config.stellarium_path.trim().trim_matches('"').trim_matches('\'').trim();
        if cleaned != self.config.stellarium_path {
            self.config.stellarium_path = cleaned.to_string();
        }
        self.send(Command::StellariumEnsure {
            exe_path: self.config.stellarium_path.clone(),
            port,
            patch_config: true,
        });
    }

    fn send(&self, cmd: Command) {
        let _ = self.cmd.send(cmd);
    }

    fn log(&mut self, text: impl Into<String>, warn: bool) {
        self.logs.push(LogLine {
            time: chrono_lite(),
            text: text.into(),
            warn,
        });
        if self.logs.len() > 80 {
            let drop = self.logs.len() - 80;
            self.logs.drain(..drop);
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        // Coalesce les Preview : une seule upload texture, en respectant l’ordre
        // (ex. Disconnected après une Preview ne doit pas réafficher l’image).
        let mut pending_preview = None;
        while let Ok(ev) = self.evt.try_recv() {
            match ev {
                Event::Preview(frame) => {
                    pending_preview = Some(frame);
                    continue;
                }
                other => {
                    if let Some(frame) = pending_preview.take() {
                        self.apply_preview_frame(ctx, frame);
                    }
                    self.handle_event(ctx, other);
                }
            }
        }
        if let Some(frame) = pending_preview {
            self.apply_preview_frame(ctx, frame);
        }
    }

    fn handle_event(&mut self, _ctx: &egui::Context, ev: Event) {
            match ev {
                Event::ScanStarted => {
                    self.banner = Banner::Scanning;
                    self.banner_detail.clear();
                    self.log("Recherche Alpaca lancée.", false);
                }
                Event::ScanFinished { devices } => {
                    self.devices = devices;
                    if self.connected {
                        self.refresh_banner();
                    } else if self.devices.is_empty() {
                        self.banner = Banner::NotFound;
                        self.banner_detail.clear();
                        self.log("Aucun SeeStar trouvé sur le réseau.", true);
                    } else {
                        self.banner = Banner::Empty;
                        self.log(
                            format!("{} appareil(s) Alpaca trouvé(s).", self.devices.len()),
                            false,
                        );
                        if let Some(first) = self.devices.first() {
                            self.ip = first.ip.clone();
                            self.port = first.port.to_string();
                        }
                    }
                }
                Event::Connecting { ip, port } => {
                    self.banner = Banner::Connecting;
                    self.banner_detail = format!("{ip}:{port}");
                    self.log(format!("Connexion à {ip}:{port}…"), false);
                }
                Event::Connected {
                    ip,
                    port,
                    telescope,
                    camera,
                    server,
                } => {
                    self.connected = true;
                    self.connected_ip = format!("{ip}:{port}");
                    self.telescope_label = telescope;
                    self.camera_label = camera;
                    self.server_label = server;
                    self.ip = ip;
                    self.port = port.to_string();
                    self.refresh_banner();
                    self.log(
                        format!(
                            "Connecté : {} / {} ({})",
                            self.telescope_label, self.camera_label, self.server_label
                        ),
                        false,
                    );
                    self.persist();
                    if self.on_landscape() {
                        self.tracking_before_landscape = self.status.tracking;
                        self.send(Command::SetTracking { on: false });
                        self.arm_landscape_duration();
                    }
                    self.send(Command::ProbeCameraExtras);
                }
                Event::Disconnected => {
                    self.connected = false;
                    self.slewing = false;
                    self.exposing = false;
                    self.autofocusing = false;
                    self.status = TelescopeStatus::default();
                    self.focusers = Default::default();
                    self.cameras = Default::default();
                    self.selected_optics = 0;
                    self.landscape_video = false;
                    self.landscape_video_arm = false;
                    self.preview = None;
                    self.preview_caption.clear();
                    self.focuser_error.clear();
                    self.jsonrpc_ok = false;
                    self.jsonrpc_detail.clear();
                    self.dew_heater_on = false;
                    self.dual_band_on = false;
                    self.live_view_active = false;
                    self.banner = Banner::Empty;
                    self.log("Déconnecté.", false);
                }
                Event::Status(st) => {
                    self.status = st;
                    if let Some(s) = self.status.slewing {
                        self.slewing = s;
                    }
                    self.refresh_banner();
                }
                Event::Preview(_) => {}
                Event::PreviewUnavailable(msg) => {
                    self.preview_loading = false;
                    self.preview_caption = msg.clone();
                    self.log(msg, true);
                }
                Event::Slewing { active } => {
                    self.slewing = active;
                    if !active && self.resume_live_after_jog {
                        self.resume_live_after_jog = false;
                        self.landscape_kind = LandscapeKind::Video;
                        self.maybe_start_landscape_live();
                    }
                    self.refresh_banner();
                }
                Event::Exposing { active } => {
                    self.exposing = active;
                    if active && self.landscape_video_arm {
                        self.landscape_video = true;
                    }
                    if active && self.session_arm {
                        self.session_active = true;
                    }
                    if !active {
                        self.landscape_video = false;
                        self.landscape_video_arm = false;
                        self.session_active = false;
                        self.session_arm = false;
                    }
                    self.preview_loading = active && !self.landscape_video && !self.session_active;
                    self.refresh_banner();
                }
                Event::HttpError(msg) => {
                    self.banner = Banner::HttpError;
                    self.banner_detail = msg.clone();
                    self.log(msg, true);
                    if !self.exposing {
                        self.landscape_video = false;
                        self.landscape_video_arm = false;
                    }
                }
                Event::AlpacaDisabled(msg) => {
                    self.connected = false;
                    self.autofocusing = false;
                    self.landscape_video = false;
                    self.landscape_video_arm = false;
                    self.banner = Banner::AlpacaDisabled;
                    self.banner_detail = msg.clone();
                    self.log(msg, true);
                }
                Event::Info(msg) => self.log(msg, false),
                Event::Focusers(focusers) => {
                    self.focusers = focusers;
                    let idx = self.selected_optics as usize;
                    if let Some(pos) = self.focusers.get(idx).and_then(|f| f.position) {
                        if self.focus_goto.trim().is_empty() {
                            self.focus_goto = pos.to_string();
                        }
                    }
                }
                Event::FocuserError(msg) => {
                    self.focuser_error = msg.clone();
                    self.log(msg, true);
                }
                Event::Cameras(cameras) => {
                    self.cameras = cameras;
                    if let Some(cam) = self.cameras.get(self.selected_optics as usize) {
                        if !cam.name.is_empty() {
                            self.camera_label = cam.name.clone();
                        }
                    }
                    if self.on_landscape() {
                        self.select_wide_for_landscape();
                    }
                }
                Event::Autofocus { active } => {
                    self.autofocusing = active;
                    if !active {
                        self.exposing = false;
                        self.refresh_banner();
                    }
                }
                Event::Optics { index } => {
                    let prev = self.selected_optics;
                    self.selected_optics = paired_channel(index);
                    if prev != self.selected_optics {
                        self.preview = None;
                        self.preview_caption.clear();
                        self.focus_goto.clear();
                    }
                    if let Some(cam) = self.cameras.get(self.selected_optics as usize) {
                        if !cam.name.is_empty() {
                            self.camera_label = cam.name.clone();
                        }
                    }
                }
                Event::PreviewSaved(path) => {
                    self.log(format!("Image enregistrée : {path}"), false);
                }
                Event::CameraExtras(extras) => {
                    self.camera_extras = extras;
                }
                Event::Stellarium { state, detail } => {
                    self.stellarium_state = state;
                    self.stellarium_detail = detail;
                    match state {
                        StellariumState::Ready => {
                            self.log("Stellarium Remote Control prêt.", false)
                        }
                        StellariumState::Offline => {
                            self.log(
                                format!("Stellarium : {}", self.stellarium_detail),
                                true,
                            )
                        }
                        StellariumState::Starting => {}
                    }
                }
                Event::StellariumSpawned => {
                    self.stellarium_spawned_by_us = true;
                }
                Event::StellariumObject(obj) => {
                    self.stellarium_object = obj.clone();
                    if let Some(o) = obj {
                        self.ra_input = format!("{:.6}", o.ra_hours);
                        self.dec_input = format!("{:.5}", o.dec_deg);
                        self.last_target = Some(o);
                    }
                }
                Event::JsonRpcReady { ok, detail } => {
                    self.jsonrpc_ok = ok;
                    self.jsonrpc_detail = detail.clone();
                    self.log(
                        if ok {
                            format!("{} — {detail}", i18n::JSONRPC_OK)
                        } else {
                            format!("{} — {detail}", i18n::JSONRPC_DOWN)
                        },
                        !ok,
                    );
                }
                Event::DewHeater { on } => {
                    self.dew_heater_on = on;
                }
                Event::FilterPosition { pos } => {
                    self.dual_band_on = pos == 2;
                }
                Event::JsonRpcError(msg) => {
                    self.log(msg, true);
                }
                Event::LiveView { active } => {
                    self.live_view_active = active;
                    if active {
                        self.landscape_video = false;
                        self.landscape_video_arm = false;
                        self.session_active = false;
                        self.session_arm = false;
                    } else {
                        self.live_ae_status.clear();
                    }
                }
                Event::LiveAeStatus {
                    exp_ms,
                    gain,
                    mean,
                    enabled,
                } => {
                    self.live_ae = enabled;
                    if enabled {
                        self.live_ae_status = format!(
                            "AE : {exp_ms} ms · gain {gain} · niv. {:.0}%",
                            mean * 100.0
                        );
                    } else {
                        self.live_ae_status = "AE coupée".into();
                    }
                }
            }
    }

    fn apply_preview_frame(&mut self, ctx: &egui::Context, frame: crate::alpaca::PreviewFrame) {
        self.preview_loading = false;
        self.preview_size = Some((frame.width, frame.height));
        let img = ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.rgba,
        );
        self.preview = Some(ctx.load_texture("seestar-preview", img, TextureOptions::LINEAR));
        self.preview_caption = match frame.source {
            crate::alpaca::PreviewSource::Jpeg => {
                format!("JPEG {}×{}", frame.width, frame.height)
            }
            crate::alpaca::PreviewSource::ImageBytes => {
                format!("ImageBytes Alpaca {}×{}", frame.width, frame.height)
            }
            crate::alpaca::PreviewSource::Live => {
                format!("Viseur {}×{}", frame.width, frame.height)
            }
        };
        if !self.landscape_video
            && !self.landscape_video_arm
            && !self.session_active
            && !self.session_arm
            && !self.live_view_active
        {
            self.log("Aperçu mis à jour.", false);
        }
    }

    fn refresh_banner(&mut self) {
        if matches!(self.banner, Banner::HttpError | Banner::AlpacaDisabled) {
            return;
        }
        if !self.connected {
            return;
        }
        self.banner = if self.exposing {
            Banner::Exposing
        } else if self.slewing {
            Banner::Slewing
        } else {
            Banner::Connected
        };
        self.banner_detail.clear();
    }

    fn persist(&mut self) {
        self.config.last_ip = self.ip.clone();
        if let Ok(p) = self.port.parse() {
            self.config.last_port = p;
        }
        self.config.last_ra = self.ra_input.clone();
        self.config.last_dec = self.dec_input.clone();
        if let Ok(d) = config::parse_exposure_seconds(&self.duration_s) {
            if (0.001..=30.0).contains(&d) {
                self.config.last_exposure_s = d;
                if !self.on_landscape() {
                    self.send(Command::SetPreviewDuration { duration_s: d });
                }
            }
        }
        if let Ok(step) = self.focus_step.trim().parse::<i32>() {
            self.config.last_focus_step = step.clamp(1, 10_000);
        }
        if let Ok(step) = config::parse_float_field(&self.altaz_step) {
            self.config.last_altaz_step = step.clamp(0.05, 30.0);
        }
        store_day_exposure(&self.landscape_photo_s, &mut self.config.landscape_photo_s);
        store_day_exposure(&self.landscape_video_s, &mut self.config.landscape_video_s);
        if let Ok(p) = self.stellarium_port_s.trim().parse::<u16>() {
            self.config.stellarium_port = p;
        }
        self.config.save();
        self.last_save = Instant::now();
    }

    fn on_scan(&mut self) {
        let extra = if self.ip.trim().is_empty() {
            None
        } else {
            Some(self.ip.trim().to_string())
        };
        self.send(Command::Scan { extra_ip: extra });
    }

    fn on_connect(&mut self) {
        match config::parse_host_port(&self.ip, &self.port) {
            Ok((ip, port)) => {
                self.ip = ip.clone();
                self.port = port.to_string();
                self.banner = Banner::Connecting;
                self.send(Command::Connect {
                    ip,
                    port,
                    interop_pem: {
                        let p = self.config.interop_pem.trim();
                        if p.is_empty() {
                            None
                        } else {
                            Some(p.to_string())
                        }
                    },
                });
            }
            Err(err) => {
                self.banner = Banner::HttpError;
                self.banner_detail = err.clone();
                self.log(err, true);
            }
        }
    }

    fn on_goto(&mut self) {
        let ra = match config::parse_float_field(&self.ra_input) {
            Ok(v) if (0.0..24.0).contains(&v) => v,
            Ok(_) => {
                self.log("L’ascension droite doit être entre 0 et 24 h.", true);
                return;
            }
            Err(e) => {
                self.log(format!("AD : {e}"), true);
                return;
            }
        };
        let dec = match config::parse_float_field(&self.dec_input) {
            Ok(v) if (-90.0..=90.0).contains(&v) => v,
            Ok(_) => {
                self.log("La déclinaison doit être entre −90° et +90°.", true);
                return;
            }
            Err(e) => {
                self.log(format!("Déc : {e}"), true);
                return;
            }
        };
        self.persist();
        self.send(Command::Goto {
            ra_hours: ra,
            dec_deg: dec,
        });
    }

    fn on_expose(&mut self) {
        let duration = match self.trial_duration() {
            Ok(v) => v,
            Err(e) => {
                self.log(e, true);
                return;
            }
        };
        self.persist();
        self.preview_loading = false;
        self.send(Command::StartExposure {
            duration_s: duration,
            light: self.light,
            video: false,
            persist: true,
        });
    }
}

impl eframe::App for SeeStarApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist();
        if self.config.stellarium_close_on_exit && self.stellarium_spawned_by_us {
            crate::stellarium::terminate_stellarium_processes();
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if self.connected
            || self.session_active
            || self.landscape_video
            || matches!(
                self.banner,
                Banner::Scanning | Banner::Connecting | Banner::Slewing | Banner::Exposing
            )
            || self.stellarium_state == StellariumState::Starting
        {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if self.last_save.elapsed() > Duration::from_secs(20) {
            self.persist();
        }

        egui::TopBottomPanel::top("banner")
            .frame(
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .fill(banner_bg(self.banner)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(
                        RichText::new(format!("{}   {}", i18n::APP_HEADING, i18n::APP_VERSION))
                            .color(LABEL),
                    );
                    ui.label(
                        RichText::new(i18n::APP_SUBTITLE)
                            .italics()
                            .color(CONTROL),
                    );
                });
                ui.add_space(4.0);
                ui.label(RichText::new(banner_text(self.banner)).strong().color(LABEL));
                if !self.banner_detail.is_empty() {
                    ui.label(RichText::new(&self.banner_detail).color(LABEL));
                }
                if self.banner == Banner::AlpacaDisabled {
                    ui.label(RichText::new(i18n::BANNER_ALPACA_OFF).color(CONTROL));
                }
                ui.horizontal(|ui| {
                    let (stel, color) = match self.stellarium_state {
                        StellariumState::Ready => (i18n::STELLARIUM_READY, LABEL),
                        StellariumState::Starting => (i18n::STELLARIUM_STARTING, CONTROL),
                        StellariumState::Offline => (i18n::STELLARIUM_OFFLINE, CONTROL),
                    };
                    ui.label(RichText::new(stel).color(color));
                    if !self.stellarium_detail.is_empty() {
                        ui.weak(&self.stellarium_detail);
                    }
                    if let Some(ref obj) = self.stellarium_object {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("{} : {}", i18n::STELLARIUM_OBJECT, obj.name))
                                .color(LABEL),
                        );
                    }
                });
            });

        egui::TopBottomPanel::bottom("log")
            .resizable(true)
            .default_height(140.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(i18n::SECTION_LOG);
                    if ui.button(i18n::LOG_CLEAR).clicked() {
                        self.logs.clear();
                    }
                });
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.logs.is_empty() {
                            ui.weak("Les messages de connexion, de pointage et d’erreur s’affichent ici.");
                        }
                        for line in &self.logs {
                            let color = if line.warn { CONTROL } else { LABEL };
                            ui.horizontal(|ui| {
                                ui.weak(&line.time);
                                ui.colored_label(color, &line.text);
                            });
                        }
                    });
            });

        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(180.0)
            .frame(
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .fill(EXTREME),
            )
            .show(ctx, |ui| {
                self.ui_nav(ui);
            });

        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(380.0)
            .min_width(320.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.ui_page(ui);
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.ui_preview_panel(ui);
        });
    }
}

impl SeeStarApp {
    fn ui_nav(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new(i18n::NAV_SCREENS).small().weak());
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let width = ui.available_width();
        for page in Page::ALL {
            let selected = self.page == page;
            let clicked = ui
                .add_sized(
                    [width, 36.0],
                    egui::Button::selectable(selected, page.label()),
                )
                .clicked();
            if clicked && self.page != page {
                if self.page == Page::Landscape {
                    self.exit_landscape();
                }
                self.page = page;
                self.page_notice.clear();
                if self.page == Page::Landscape {
                    self.open_landscape();
                }
            }
        }
    }

    fn ui_page(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Connection => {
                self.ui_connection(ui);
                ui.separator();
                self.ui_status(ui);
            }
            Page::Settings => self.ui_settings(ui),
            Page::Trials => {
                ui.weak(i18n::TRIALS_INTRO);
                ui.add_space(6.0);
                self.ui_optics(ui);
                ui.separator();
                self.ui_goto(ui);
                ui.separator();
                self.ui_altaz(ui, i18n::SECTION_ALTAZ, i18n::ALTAZ_HINT);
                ui.separator();
                self.ui_live_view(ui);
                ui.separator();
                self.ui_focus(ui);
                ui.separator();
                self.ui_exposure(ui);
            }
            Page::DeepSky => self.ui_deep_sky(ui),
            Page::Planetary => self.ui_planetary(ui),
            Page::Landscape => self.ui_landscape(ui),
            Page::Other => self.ui_other(ui),
        }
    }

    fn ui_connection(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_CONNECTION);
        ui.horizontal(|ui| {
            ui.label(i18n::MANUAL_IP);
            ui.add(egui::TextEdit::singleline(&mut self.ip).desired_width(180.0));
        });
        ui.horizontal(|ui| {
            ui.label(i18n::PORT);
            ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(80.0));
        });
        ui.horizontal(|ui| {
            let scanning = self.banner == Banner::Scanning;
            ui.add_enabled_ui(!scanning, |ui| {
                if ui.button(i18n::SCAN).clicked() {
                    self.on_scan();
                }
            });
            if self.connected {
                if ui.button(i18n::DISCONNECT).clicked() {
                    self.send(Command::Disconnect);
                }
            } else {
                let connecting = self.banner == Banner::Connecting;
                ui.add_enabled_ui(!connecting, |ui| {
                    if ui.button(i18n::CONNECT).clicked() {
                        self.on_connect();
                    }
                });
            }
        });
        ui.add_space(6.0);
        ui.label(RichText::new(i18n::FOUND_DEVICES).strong());
        if self.devices.is_empty() {
            ui.weak(i18n::NO_DEVICE_YET);
        } else {
            let devices = self.devices.clone();
            for d in &devices {
                ui.horizontal(|ui| {
                    ui.label(format!("{}  {}:{}\n{}", d.label, d.ip, d.port, d.via));
                    if ui.small_button(i18n::USE_THIS).clicked() {
                        self.ip = d.ip.clone();
                        self.port = d.port.to_string();
                    }
                });
            }
        }
    }

    fn ui_status(&self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_STATUS);
        if self.connected {
            ui.label(format!(
                "{}  ·  {}",
                nonempty(&self.telescope_label, "Télescope"),
                nonempty(&self.camera_label, "Caméra")
            ));
            if !self.server_label.is_empty() {
                ui.weak(&self.server_label);
            }
            ui.weak(&self.connected_ip);
            ui.weak(format!(
                "Aperçu et pose : caméra {}",
                self.status.camera_index
            ));
            if self.jsonrpc_ok {
                ui.label(RichText::new(i18n::JSONRPC_OK).color(Color32::from_rgb(0x2e, 0x7d, 0x32)));
                ui.weak(i18n::THIRD_PARTY_VOICE);
            } else {
                ui.label(RichText::new(i18n::JSONRPC_DOWN).color(CONTROL));
                if !self.jsonrpc_detail.is_empty() {
                    ui.weak(&self.jsonrpc_detail);
                }
            }
            ui.add_space(6.0);
            ui.heading(i18n::ARM);
            ui.weak(i18n::ARM_HINT);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.connected, |ui| {
                    if ui.button(i18n::ARM_OPEN).clicked() {
                        self.send(Command::OpenArm);
                    }
                    if ui.button(i18n::ARM_CLOSE).clicked() {
                        self.send(Command::CloseArm);
                    }
                });
            });
        } else {
            ui.weak("Hors connexion.");
        }
        kv(
            ui,
            i18n::RA,
            self.status
                .ra_hours
                .map(config::format_ra)
                .unwrap_or_else(|| i18n::UNKNOWN.into()),
        );
        kv(
            ui,
            i18n::DEC,
            self.status
                .dec_deg
                .map(config::format_dec)
                .unwrap_or_else(|| i18n::UNKNOWN.into()),
        );
        kv(
            ui,
            i18n::ALT,
            self.status
                .altitude
                .map(config::format_deg)
                .unwrap_or_else(|| i18n::UNKNOWN.into()),
        );
        kv(
            ui,
            i18n::AZ,
            self.status
                .azimuth
                .map(config::format_deg)
                .unwrap_or_else(|| i18n::UNKNOWN.into()),
        );
        kv(ui, i18n::SLEWING, yn(self.status.slewing));
        kv(ui, i18n::TRACKING, yn(self.status.tracking));
        kv(ui, i18n::AT_PARK, yn(self.status.at_park));
        kv(
            ui,
            i18n::CCD_TEMP,
            self.status
                .ccd_temp
                .map(|t| format!("{t:.1} °C"))
                .unwrap_or_else(|| i18n::UNKNOWN.into()),
        );
        kv(
            ui,
            i18n::CAMERA_STATE,
            self.status
                .camera_state
                .map(camera_state_label)
                .unwrap_or(i18n::UNKNOWN)
                .to_string(),
        );
        if let (Some(x), Some(y)) = (self.status.camera_x, self.status.camera_y) {
            ui.weak(format!("Capteur {x}×{y}"));
        }
        if self.status.at_park == Some(true) {
            ui.label(RichText::new(i18n::UNPARK_HINT).small().weak());
        }
    }

    fn ui_goto(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_GOTO);
        ui.label(i18n::RA);
        ui.add(egui::TextEdit::singleline(&mut self.ra_input).desired_width(220.0));
        ui.weak(i18n::RA_HINT);
        ui.label(i18n::DEC);
        ui.add(egui::TextEdit::singleline(&mut self.dec_input).desired_width(220.0));
        ui.weak(i18n::DEC_HINT);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.connected && !self.slewing, |ui| {
                if ui.button(i18n::GOTO).clicked() {
                    self.on_goto();
                }
            });
            ui.add_enabled_ui(self.connected && self.slewing, |ui| {
                if ui.button(i18n::ABORT_SLEW).clicked() {
                    self.send(Command::AbortSlew);
                }
            });
        });
    }

    fn ui_optics(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_OPTICS);
        ui.weak(i18n::OPTICS_PAIR);
        let mut choice = self.selected_optics;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(
                !self.connected || self.cameras[0].present,
                |ui| {
                    ui.radio_value(&mut choice, 0, i18n::CAMERA_0);
                },
            );
            ui.add_enabled_ui(self.cameras[1].present, |ui| {
                ui.radio_value(&mut choice, 1, i18n::CAMERA_1);
            });
        });
        if choice != self.selected_optics {
            self.selected_optics = choice;
            self.preview = None;
            self.preview_caption.clear();
            self.send(Command::SelectOptics { index: choice });
        }
        if self.connected && !self.cameras[1].present {
            ui.weak(i18n::CAMERA_MISSING);
        } else if self.selected_optics == 1 {
            ui.weak(i18n::CAMERA_WIDE_HINT);
        }
        if let Some(cam) = self.cameras.get(self.selected_optics as usize) {
            if cam.present && !cam.name.is_empty() {
                ui.weak(&cam.name);
            }
        }
    }

    fn ui_settings(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_SETTINGS);
        ui.label(i18n::DURATION);
        let duration_edit =
            ui.add(egui::TextEdit::singleline(&mut self.duration_s).desired_width(120.0));
        if duration_edit.changed() {
            if let Ok(duration_s) = self.trial_duration() {
                self.send(Command::SetPreviewDuration { duration_s });
            }
        }
        ui.weak(i18n::DURATION_SETTINGS_HINT);
        ui.add_space(8.0);
        ui.separator();
        ui.heading(i18n::STELLARIUM);
        ui.checkbox(
            &mut self.config.stellarium_autostart,
            i18n::STELLARIUM_AUTOSTART,
        );
        ui.checkbox(
            &mut self.config.stellarium_close_on_exit,
            i18n::STELLARIUM_CLOSE_ON_EXIT,
        );
        ui.label(i18n::STELLARIUM_PATH);
        ui.add(
            egui::TextEdit::singleline(&mut self.config.stellarium_path)
                .desired_width(ui.available_width().min(320.0)),
        );
        ui.horizontal(|ui| {
            ui.label(i18n::STELLARIUM_PORT);
            ui.add(
                egui::TextEdit::singleline(&mut self.stellarium_port_s).desired_width(80.0),
            );
        });
        if ui.button(i18n::STELLARIUM_ENSURE).clicked() {
            if let Ok(p) = self.stellarium_port_s.trim().parse::<u16>() {
                self.config.stellarium_port = p;
            }
            self.persist();
            self.ensure_stellarium();
        }
        ui.add_space(8.0);
        ui.separator();
        ui.heading(i18n::INTEROP_PEM);
        ui.weak(i18n::INTEROP_PEM_HINT);
        ui.add(
            egui::TextEdit::singleline(&mut self.config.interop_pem)
                .desired_width(ui.available_width().min(320.0)),
        );
        ui.horizontal(|ui| {
            if ui.button(i18n::INTEROP_PEM_BROWSE).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PEM", &["pem", "key"])
                    .pick_file()
                {
                    self.config.interop_pem = path.display().to_string();
                    self.persist();
                }
            }
            if ui.button(i18n::SAVE_SETTINGS).clicked() {
                self.persist();
            }
        });
        ui.add_space(8.0);
        ui.separator();
        ui.heading(i18n::DEW_HEATER);
        ui.weak(i18n::DEW_HEATER_HINT);
        ui.label(if self.dew_heater_on {
            i18n::DEW_HEATER_STATE_ON
        } else {
            i18n::DEW_HEATER_STATE_OFF
        });
        ui.add_enabled_ui(self.connected && self.jsonrpc_ok, |ui| {
            ui.horizontal(|ui| {
                if ui.button(i18n::DEW_HEATER_ON).clicked() {
                    self.send(Command::SetDewHeater { on: true });
                }
                if ui.button(i18n::DEW_HEATER_OFF).clicked() {
                    self.send(Command::SetDewHeater { on: false });
                }
            });
        });
        if self.connected && !self.jsonrpc_ok {
            ui.weak(i18n::JSONRPC_REQUIRED);
        }
        ui.add_space(8.0);
        ui.separator();
        ui.heading(i18n::SAVE_DIR);
        ui.label(i18n::SAVE_DIR_FIELD);
        ui.add(
            egui::TextEdit::singleline(&mut self.config.last_save_dir)
                .desired_width(ui.available_width().min(320.0)),
        );
        ui.weak(i18n::SAVE_DIR_HINT);
        ui.horizontal(|ui| {
            if ui.button(i18n::SAVE_DIR_BROWSE).clicked() {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    self.config.last_save_dir = path.display().to_string();
                    self.send(Command::SetAutoSave {
                        dir: Some(self.config.last_save_dir.clone()),
                    });
                    self.persist();
                }
            }
            if ui.button(i18n::SAVE_PREVIEW).clicked() {
                self.save_current_preview();
            }
        });
        if self.connected {
            ui.separator();
            ui.heading(i18n::ARM);
            ui.horizontal(|ui| {
                if ui.button(i18n::ARM_OPEN).clicked() {
                    self.send(Command::OpenArm);
                }
                if ui.button(i18n::ARM_CLOSE).clicked() {
                    self.send(Command::CloseArm);
                }
            });
            if let Some(g) = self.camera_extras.gain {
                kv(ui, i18n::CAMERA_GAIN, g.to_string());
            }
            if let (Some(bx), Some(by)) = (self.camera_extras.binx, self.camera_extras.biny) {
                kv(ui, i18n::CAMERA_BIN, format!("{bx}×{by}"));
            }
            if let Some(on) = self.camera_extras.cooler_on {
                kv(ui, i18n::CAMERA_COOLER, yn(Some(on)));
            }
        }
        self.show_notice(ui);
    }

    fn ui_deep_sky(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_DEEP_SKY);
        ui.weak(i18n::DEEP_SKY_INTRO);
        ui.add_space(6.0);
        self.ui_stellarium_target(ui);
        ui.separator();
        ui.label(RichText::new(i18n::DEEP_SKY_CAPTURE).strong());
        if self.session_active || self.session_arm {
            ui.label(RichText::new(i18n::SESSION_LIVE).color(CONTROL));
        }
        ui.horizontal(|ui| {
            let can = self.connected && !self.exposing && !self.slewing && !self.autofocusing;
            ui.add_enabled_ui(can, |ui| {
                if ui.button(i18n::START_SESSION).clicked() {
                    self.start_sky_session();
                }
            });
            if ui.button(i18n::STOP_SESSION).clicked() {
                self.stop_sky_session();
            }
        });
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.connected && !self.slewing, |ui| {
                if ui.button(i18n::STELLARIUM_GOTO).clicked() {
                    self.goto_stellarium_object();
                }
                if ui.button(i18n::RECENTER).clicked() {
                    self.recenter_last_target();
                }
            });
        });
        ui.horizontal(|ui| {
            if ui.button(i18n::SYNC_MOUNT).clicked() {
                self.sync_mount_from_stellarium();
            }
            if ui.button(i18n::SYNC_STELLARIUM).clicked() {
                self.send(Command::SyncStellariumView);
            }
        });
        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new(i18n::DEEP_SKY_TOOLS).strong());
        self.ui_optics(ui);
        if ui.button(i18n::AUTOFOCUS).clicked() {
            self.on_autofocus();
        }
        ui.label(if self.dual_band_on {
            i18n::DUAL_BAND_ON
        } else {
            i18n::DUAL_BAND_OFF
        });
        ui.add_enabled_ui(self.connected && self.jsonrpc_ok, |ui| {
            let label = if self.dual_band_on {
                "Couper Dual-Band (IR-cut)"
            } else {
                i18n::DUAL_BAND
            };
            if ui.button(label).clicked() {
                self.send(Command::SetDualBand {
                    on: !self.dual_band_on,
                });
            }
        });
        if self.connected && !self.jsonrpc_ok {
            ui.weak(i18n::JSONRPC_REQUIRED);
        }
        ui.separator();
        self.ui_live_view(ui);
        ui.separator();
        self.ui_focus(ui);
        self.show_notice(ui);
    }

    fn ui_planetary(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_PLANETARY);
        ui.weak(i18n::PLANETARY_INTRO);
        ui.add_space(6.0);
        self.ui_stellarium_target(ui);
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading(i18n::SUN);
            ui.label(RichText::new(i18n::SUN_FILTER).color(CONTROL));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.connected && !self.slewing, |ui| {
                    if ui.button(i18n::START_SUN).clicked() {
                        self.planetary_goto("Sun");
                    }
                });
                if ui.button(i18n::STOP_SUN).clicked() {
                    self.stop_sky_session();
                    self.send(Command::AbortSlew);
                }
            });
        });
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading(i18n::MOON);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.connected && !self.slewing, |ui| {
                    if ui.button(i18n::START_MOON).clicked() {
                        self.planetary_goto("Moon");
                    }
                });
                if ui.button(i18n::STOP_MOON).clicked() {
                    self.stop_sky_session();
                    self.send(Command::AbortSlew);
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let can = self.connected && !self.exposing && !self.autofocusing;
            ui.add_enabled_ui(can, |ui| {
                if ui.button(i18n::START_PLANETARY_SESSION).clicked() {
                    self.start_sky_session();
                }
            });
            if ui.button(i18n::STOP_PLANETARY_SESSION).clicked() {
                self.stop_sky_session();
            }
        });
        ui.separator();
        self.ui_optics(ui);
        if ui.button(i18n::AUTOFOCUS).clicked() {
            self.on_autofocus();
        }
        self.show_notice(ui);
    }

    fn ui_other(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_OTHER);
        ui.weak(i18n::OTHER_INTRO);
        ui.add_space(8.0);
        ui.add_enabled_ui(false, |ui| {
            let _ = ui.button(i18n::MOSAIC);
            let _ = ui.button(i18n::STAR_TRAIL);
        });
        ui.weak(i18n::NOT_VIA_ALPACA);
        self.show_notice(ui);
    }

    fn ui_landscape(&mut self, ui: &mut Ui) {
        ui.heading(i18n::LANDSCAPE);
        ui.weak(i18n::LANDSCAPE_INTRO);
        ui.add_space(6.0);
        self.ui_optics(ui);
        ui.separator();

        ui.heading(i18n::LANDSCAPE_EXPOSURE);
        let mut kind = self.landscape_kind;
        ui.horizontal(|ui| {
            ui.radio_value(&mut kind, LandscapeKind::Photo, i18n::LANDSCAPE_PHOTO);
            ui.radio_value(&mut kind, LandscapeKind::Video, i18n::LANDSCAPE_VIDEO);
        });
        if kind != self.landscape_kind {
            if self.landscape_video || self.landscape_video_arm || self.exposing {
                self.stop_landscape_capture();
            }
            self.landscape_kind = kind;
            self.arm_landscape_duration();
        }
        ui.weak(match self.landscape_kind {
            LandscapeKind::Photo => i18n::LANDSCAPE_PHOTO_HINT,
            LandscapeKind::Video => i18n::LANDSCAPE_VIDEO_HINT,
        });

        let stops: &[(f64, &str)] = match self.landscape_kind {
            LandscapeKind::Photo => PHOTO_STOPS,
            LandscapeKind::Video => VIDEO_STOPS,
        };
        let mut edited = false;
        {
            let field = match self.landscape_kind {
                LandscapeKind::Photo => &mut self.landscape_photo_s,
                LandscapeKind::Video => &mut self.landscape_video_s,
            };
            let current = config::parse_exposure_seconds(field).ok();
            ui.horizontal_wrapped(|ui| {
                for (secs, label) in stops {
                    let on = current.is_some_and(|v| exposure_near(v, *secs));
                    if ui.selectable_label(on, *label).clicked() {
                        *field = (*label).to_string();
                        edited = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(i18n::DURATION);
                let resp = ui.add(egui::TextEdit::singleline(field).desired_width(120.0));
                if resp.changed() {
                    edited = true;
                }
            });
        }
        if edited {
            self.arm_landscape_duration();
        }
        match self.landscape_duration() {
            Ok(seconds) => {
                ui.weak(format!(
                    "{} : {}.",
                    i18n::LANDSCAPE_APPLIED,
                    config::format_exposure(seconds)
                ));
            }
            Err(err) => {
                ui.label(RichText::new(err).color(CONTROL));
            }
        }
        ui.weak(i18n::LANDSCAPE_EXPOSURE_HINT);
        ui.weak(i18n::LANDSCAPE_FOV_HINT);
        ui.add_space(4.0);
        ui.label(RichText::new(i18n::LANDSCAPE_SHUTTER).strong());
        self.ui_landscape_capture(ui);

        ui.separator();
        self.ui_live_view(ui);
        ui.separator();
        self.ui_altaz(ui, i18n::LANDSCAPE_FOV, i18n::ALTAZ_HINT);
        ui.separator();
        self.ui_focus(ui);
    }

    fn ui_live_view(&mut self, ui: &mut Ui) {
        ui.heading(i18n::LIVE_VIEW);
        ui.weak(i18n::LIVE_VIEW_HINT);
        if self.live_view_active {
            ui.label(RichText::new(i18n::LIVE_VIEW_ACTIVE).strong());
        }
        let mut ae = self.live_ae;
        if ui.checkbox(&mut ae, i18n::LIVE_VIEW_AE).changed() {
            self.live_ae = ae;
            if self.live_view_active {
                self.send(Command::SetLiveViewAe { enabled: ae });
            }
        }
        ui.weak(i18n::LIVE_VIEW_AE_HINT);
        if !self.live_ae_status.is_empty() {
            ui.label(&self.live_ae_status);
        }
        ui.add_enabled_ui(self.connected && self.jsonrpc_ok, |ui| {
            ui.horizontal(|ui| {
                if !self.live_view_active {
                    if ui.button(i18n::LIVE_VIEW_START).clicked() {
                        if self.landscape_video || self.landscape_video_arm || self.session_active {
                            self.send(Command::StopExposure);
                            self.landscape_video = false;
                            self.landscape_video_arm = false;
                            self.session_active = false;
                            self.session_arm = false;
                        }
                        let duration_s = self.landscape_duration().unwrap_or(0.002);
                        self.send(Command::StartLiveView {
                            duration_s,
                            auto_exposure: self.live_ae,
                        });
                    }
                } else if ui.button(i18n::LIVE_VIEW_STOP).clicked() {
                    self.send(Command::StopLiveView);
                }
            });
        });
        if self.connected && !self.jsonrpc_ok {
            ui.weak(i18n::JSONRPC_REQUIRED);
        }
    }

    fn ui_landscape_capture(&mut self, ui: &mut Ui) {
        let can_start = self.connected
            && !self.exposing
            && !self.slewing
            && !self.autofocusing
            && !self.landscape_video
            && !self.landscape_video_arm;
        match self.landscape_kind {
            LandscapeKind::Photo => {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(can_start, |ui| {
                        if ui
                            .add_sized(
                                [200.0, 36.0],
                                egui::Button::new(i18n::LANDSCAPE_TAKE_PHOTO),
                            )
                            .clicked()
                        {
                            self.start_landscape_capture(false);
                        }
                    });
                    ui.add_enabled_ui(self.connected && self.exposing, |ui| {
                        if ui.button(i18n::STOP_EXPOSURE).clicked() {
                            self.send(Command::StopExposure);
                        }
                    });
                });
            }
            LandscapeKind::Video => {
                let running = self.landscape_video || self.landscape_video_arm;
                if running {
                    if ui
                        .add_sized(
                            [200.0, 36.0],
                            egui::Button::new(i18n::LANDSCAPE_STOP_VIDEO),
                        )
                        .clicked()
                    {
                        self.stop_landscape_capture();
                    }
                } else {
                    ui.add_enabled_ui(can_start, |ui| {
                        if ui
                            .add_sized(
                                [200.0, 36.0],
                                egui::Button::new(i18n::LANDSCAPE_START_VIDEO),
                            )
                            .clicked()
                        {
                            self.start_landscape_capture(true);
                        }
                    });
                }
            }
        }
    }

    fn open_landscape(&mut self) {
        self.page_notice.clear();
        if self.session_active || self.session_arm {
            self.stop_sky_session();
        }
        if self.connected && self.exposing {
            self.send(Command::StopExposure);
        }
        if self.connected {
            self.tracking_before_landscape = self.status.tracking.or(Some(true));
            self.send(Command::SetTracking { on: false });
            self.select_wide_for_landscape();
        }
        // Pas de capture auto : l’utilisateur lance Photo ou Live explicitement.
        self.landscape_kind = LandscapeKind::Photo;
        self.arm_landscape_duration();
    }

    fn exit_landscape(&mut self) {
        if self.live_view_active {
            self.send(Command::StopLiveView);
        }
        if self.landscape_video || self.landscape_video_arm || self.exposing {
            self.stop_landscape_capture();
        }
        if self.connected {
            let restore = self.tracking_before_landscape.unwrap_or(true);
            self.send(Command::SetTracking { on: restore });
        }
        self.tracking_before_landscape = None;
        self.restore_trial_preview();
    }

    fn maybe_start_landscape_live(&mut self) {
        if !self.connected || self.exposing || self.slewing || self.autofocusing {
            return;
        }
        if self.live_view_active || self.landscape_video || self.landscape_video_arm {
            return;
        }
        if self.landscape_kind == LandscapeKind::Video {
            self.start_landscape_capture(true);
        }
    }

    fn stop_landscape_capture(&mut self) {
        self.landscape_video_arm = false;
        self.landscape_video = false;
        if self.connected {
            self.send(Command::StopExposure);
        }
    }

    fn start_landscape_capture(&mut self, video: bool) {
        let duration = match self.landscape_duration() {
            Ok(seconds) => seconds,
            Err(err) => {
                self.log(err, true);
                return;
            }
        };
        if !self.connected {
            return;
        }
        if self.live_view_active {
            self.send(Command::StopLiveView);
        }
        self.persist();
        if video {
            self.landscape_video_arm = true;
        }
        self.send(Command::StartExposure {
            duration_s: duration,
            light: true,
            video,
            // Live paysage = aperçu seulement ; Photo / session = JPEG si dossier défini.
            persist: !video,
        });
    }

    fn landscape_duration(&self) -> Result<f64, String> {
        let field = match self.landscape_kind {
            LandscapeKind::Photo => &self.landscape_photo_s,
            LandscapeKind::Video => &self.landscape_video_s,
        };
        let seconds = config::parse_exposure_seconds(field)?;
        if !(0.001..=2.0).contains(&seconds) {
            return Err(i18n::LANDSCAPE_RANGE.into());
        }
        Ok(seconds)
    }

    fn arm_landscape_duration(&self) {
        if let Ok(duration_s) = self.landscape_duration() {
            self.send(Command::SetPreviewDuration { duration_s });
            if self.live_view_active {
                self.send(Command::SetLiveViewExposure { duration_s });
            }
        }
    }

    fn restore_trial_preview(&self) {
        let parsed = config::parse_exposure_seconds(&self.duration_s).unwrap_or(2.0);
        self.send(Command::SetPreviewDuration {
            duration_s: parsed.clamp(0.001, 30.0),
        });
    }

    fn trial_duration(&self) -> Result<f64, String> {
        let seconds = config::parse_exposure_seconds(&self.duration_s)?;
        if !(0.001..=30.0).contains(&seconds) {
            return Err("Durée de pose : entre 1 ms et 30 s.".into());
        }
        Ok(seconds)
    }

    fn select_wide_for_landscape(&mut self) {
        if self.cameras.get(1).is_some_and(|cam| cam.present) && self.selected_optics != 1 {
            self.selected_optics = 1;
            self.preview = None;
            self.preview_caption.clear();
            self.send(Command::SelectOptics { index: 1 });
        }
    }

    fn on_landscape(&self) -> bool {
        self.page == Page::Landscape
    }

    fn show_notice(&self, ui: &mut Ui) {
        if self.page_notice.is_empty() {
            return;
        }
        ui.add_space(12.0);
        ui.label(
            RichText::new(&self.page_notice)
                .strong()
                .color(LABEL),
        );
    }

    fn ui_stellarium_target(&mut self, ui: &mut Ui) {
        ui.label(RichText::new(i18n::STELLARIUM).strong());
        match self.stellarium_state {
            StellariumState::Ready => {
                if let Some(ref obj) = self.stellarium_object {
                    kv(ui, i18n::STELLARIUM_OBJECT, obj.name.clone());
                    kv(ui, i18n::RA, config::format_ra(obj.ra_hours));
                    kv(ui, i18n::DEC, config::format_dec(obj.dec_deg));
                    if let Some(above) = obj.above_horizon {
                        kv(ui, "Au-dessus de l’horizon", yn(Some(above)));
                    }
                } else {
                    ui.weak(i18n::STELLARIUM_NO_OBJECT);
                }
            }
            StellariumState::Starting => {
                ui.label(i18n::STELLARIUM_STARTING);
            }
            StellariumState::Offline => {
                ui.label(RichText::new(i18n::STELLARIUM_OFFLINE).color(CONTROL));
                if ui.button(i18n::STELLARIUM_ENSURE).clicked() {
                    self.ensure_stellarium();
                }
            }
        }
    }

    fn ui_preview_panel(&mut self, ui: &mut Ui) {
        let cam = if self.selected_optics == 0 {
            i18n::CAMERA_0
        } else {
            i18n::CAMERA_1
        };
        ui.horizontal(|ui| {
            ui.heading(format!("{} — {cam}", i18n::SECTION_PREVIEW));
            if self.on_landscape() || self.page == Page::DeepSky || self.page == Page::Planetary {
                ui.weak(i18n::PREVIEW_CLICK_HINT);
            }
        });
        if self.landscape_video || self.landscape_video_arm {
            ui.label(i18n::LANDSCAPE_VIDEO_LIVE);
        } else if self.session_active || self.session_arm {
            ui.label(i18n::SESSION_LIVE);
        } else if self.preview_loading {
            ui.label(i18n::PREVIEW_LOADING);
        }
        if let Some(ref obj) = self.stellarium_object {
            if matches!(self.page, Page::DeepSky | Page::Planetary) {
                ui.label(
                    RichText::new(format!("{} — {}", obj.name, config::format_ra(obj.ra_hours)))
                        .color(LABEL),
                );
            }
        }
        let clickable = self.connected
            && self.preview.is_some()
            && !self.slewing
            && !self.autofocusing
            && (self.on_landscape()
                || matches!(self.page, Page::DeepSky | Page::Planetary | Page::Trials));
        if let Some(tex) = self.preview.clone() {
            ui.label(&self.preview_caption);
            let avail = ui.available_size();
            let size = tex.size_vec2();
            let scale = (avail.x / size.x).min(avail.y / size.y).min(1.0);
            let draw = Vec2::new(size.x * scale, size.y * scale);
            let (resp, painter) = ui.allocate_painter(draw, egui::Sense::click());
            let rect = resp.rect;
            painter.image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            // Réticule central
            let c = rect.center();
            let cross = 14.0;
            painter.line_segment(
                [egui::pos2(c.x - cross, c.y), egui::pos2(c.x + cross, c.y)],
                egui::Stroke::new(1.2_f32, LABEL),
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y - cross), egui::pos2(c.x, c.y + cross)],
                egui::Stroke::new(1.2_f32, LABEL),
            );
            if let Some((nx, ny, at)) = self.click_feedback {
                if at.elapsed() < Duration::from_millis(800) {
                    let p = egui::pos2(
                        rect.left() + nx * rect.width(),
                        rect.top() + ny * rect.height(),
                    );
                    painter.circle_stroke(p, 10.0, egui::Stroke::new(2.0_f32, CONTROL));
                } else {
                    self.click_feedback = None;
                }
            }
            if clickable && resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let nx = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let ny = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                    self.click_feedback = Some((nx, ny, Instant::now()));
                    let (w, h) = self.preview_size.unwrap_or((size.x as u32, size.y as u32));
                    let (daz, dalt) =
                        click_to_altaz_offset(nx as f64, ny as f64, w, h, self.selected_optics);
                    let resume_live = self.landscape_video || self.landscape_video_arm;
                    if resume_live {
                        self.stop_landscape_capture();
                        self.resume_live_after_jog = true;
                    }
                    self.send(Command::JogAltAz {
                        az_deg: daz,
                        alt_deg: dalt,
                    });
                    self.log(
                        format!("Centrage aperçu : az {daz:+.2}°, alt {dalt:+.2}°."),
                        false,
                    );
                }
            }
        } else if self.preview_loading
            || self.landscape_video
            || self.landscape_video_arm
            || self.session_active
        {
            ui.add_space(8.0);
        } else if !self.preview_caption.is_empty() {
            ui.label(RichText::new(&self.preview_caption).color(CONTROL));
            ui.add_space(8.0);
            ui.weak(i18n::PREVIEW_UNAVAILABLE);
        } else {
            ui.add_space(24.0);
            ui.label(i18n::PREVIEW_EMPTY);
        }
    }

    fn goto_stellarium_object(&mut self) {
        if self.selected_optics != 0 {
            self.selected_optics = 0;
            self.send(Command::SelectOptics { index: 0 });
        }
        self.send(Command::SetTracking { on: true });
        self.send(Command::GotoStellariumSelection);
        if let Some(ref obj) = self.stellarium_object {
            self.last_target = Some(obj.clone());
        }
    }

    fn recenter_last_target(&mut self) {
        if let Some(ref obj) = self.last_target.clone() {
            self.send(Command::SetTracking { on: true });
            self.send(Command::Goto {
                ra_hours: obj.ra_hours,
                dec_deg: obj.dec_deg,
            });
        } else {
            self.goto_stellarium_object();
        }
    }

    fn sync_mount_from_stellarium(&mut self) {
        let obj = self
            .stellarium_object
            .clone()
            .or_else(|| self.last_target.clone());
        if let Some(obj) = obj {
            self.send(Command::SyncCoords {
                ra_hours: obj.ra_hours,
                dec_deg: obj.dec_deg,
            });
        } else {
            self.log("Aucun objet Stellarium pour la sync.", true);
        }
    }

    fn planetary_goto(&mut self, name: &str) {
        if self.selected_optics != 0 {
            self.selected_optics = 0;
            self.send(Command::SelectOptics { index: 0 });
        }
        self.send(Command::StellariumFocus {
            target: name.into(),
        });
        self.send(Command::SetTracking { on: true });
        // Laisse le poll Stellarium mettre à jour, puis pointe
        self.send(Command::GotoStellariumSelection);
    }

    fn start_sky_session(&mut self) {
        let duration = match self.trial_duration() {
            Ok(v) => v,
            Err(e) => {
                self.log(e, true);
                return;
            }
        };
        if !self.connected {
            return;
        }
        self.persist();
        self.session_arm = true;
        if !self.config.last_save_dir.trim().is_empty() {
            self.send(Command::SetAutoSave {
                dir: Some(self.config.last_save_dir.clone()),
            });
        }
        self.send(Command::StartExposure {
            duration_s: duration,
            light: true,
            video: true,
            persist: true,
        });
    }

    fn stop_sky_session(&mut self) {
        self.session_arm = false;
        self.session_active = false;
        if self.connected {
            self.send(Command::StopExposure);
        }
    }

    fn save_current_preview(&mut self) {
        let dir = self.config.last_save_dir.trim();
        if dir.is_empty() {
            self.log("Choisissez un dossier de sauvegarde dans Réglages.", true);
            return;
        }
        self.send(Command::SavePreview {
            dir: dir.to_string(),
            prefix: "preview".into(),
        });
    }

    fn ui_exposure(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_EXPOSURE);
        let current = config::parse_exposure_seconds(&self.duration_s).ok();
        let mut edited = false;
        ui.horizontal_wrapped(|ui| {
            for (secs, label) in TRIAL_STOPS {
                let on = current.is_some_and(|v| exposure_near(v, *secs));
                if ui.selectable_label(on, *label).clicked() {
                    self.duration_s = (*label).to_string();
                    edited = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(i18n::DURATION);
            let resp =
                ui.add(egui::TextEdit::singleline(&mut self.duration_s).desired_width(120.0));
            if resp.changed() {
                edited = true;
            }
        });
        if edited {
            if let Ok(duration_s) = self.trial_duration() {
                self.send(Command::SetPreviewDuration { duration_s });
            }
        }
        match self.trial_duration() {
            Ok(seconds) => {
                ui.weak(format!(
                    "{} : {}.",
                    i18n::DURATION,
                    config::format_exposure(seconds)
                ));
            }
            Err(err) => {
                ui.label(RichText::new(err).color(CONTROL));
            }
        }
        ui.weak(i18n::DURATION_FROM_SETTINGS);
        ui.checkbox(&mut self.light, i18n::LIGHT_FRAME);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(
                self.connected && !self.exposing && !self.autofocusing,
                |ui| {
                    if ui.button(i18n::START_EXPOSURE).clicked() {
                        self.on_expose();
                    }
                },
            );
            ui.add_enabled_ui(self.connected && self.exposing, |ui| {
                if ui.button(i18n::STOP_EXPOSURE).clicked() {
                    self.send(Command::StopExposure);
                }
            });
            ui.add_enabled_ui(
                self.connected && !self.exposing && !self.autofocusing,
                |ui| {
                    if ui.button(i18n::REFRESH_PREVIEW).clicked() {
                        self.preview_loading = true;
                        self.send(Command::FetchPreview);
                    }
                },
            );
        });
    }

    fn ui_altaz(&mut self, ui: &mut Ui, heading: &str, hint: &str) {
        ui.heading(heading);
        ui.weak(hint);
        ui.horizontal(|ui| {
            ui.label(i18n::ALTAZ_STEP);
            ui.add(egui::TextEdit::singleline(&mut self.altaz_step).desired_width(70.0));
        });
        let enabled = self.connected && !self.slewing;
        ui.add_space(4.0);
        ui.vertical_centered(|ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if ui
                    .add_sized([148.0, 32.0], egui::Button::new(i18n::ALT_UP))
                    .clicked()
                {
                    self.on_altaz(0.0, 1.0);
                }
                ui.allocate_ui_with_layout(
                    egui::vec2(248.0, 32.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        if ui
                            .add_sized([120.0, 32.0], egui::Button::new(i18n::AZ_MINUS))
                            .clicked()
                        {
                            self.on_altaz(-1.0, 0.0);
                        }
                        if ui
                            .add_sized([120.0, 32.0], egui::Button::new(i18n::AZ_PLUS))
                            .clicked()
                        {
                            self.on_altaz(1.0, 0.0);
                        }
                    },
                );
                if ui
                    .add_sized([148.0, 32.0], egui::Button::new(i18n::ALT_DOWN))
                    .clicked()
                {
                    self.on_altaz(0.0, -1.0);
                }
            });
        });
    }

    fn on_altaz(&mut self, az_sign: f64, alt_sign: f64) {
        let step = match config::parse_float_field(&self.altaz_step) {
            Ok(v) if (0.05..=30.0).contains(&v) => v,
            Ok(_) => {
                self.log("Le pas doit être entre 0,05° et 30°.", true);
                return;
            }
            Err(err) => {
                self.log(err, true);
                return;
            }
        };
        let (Some(alt), Some(az)) = (self.status.altitude, self.status.azimuth) else {
            self.log("Altitude ou azimut encore inconnus.", true);
            return;
        };
        let Some((altitude, azimuth)) = target_altaz(alt, az, alt_sign * step, az_sign * step)
        else {
            self.log("Altitude déjà en butée.", true);
            return;
        };
        self.persist();
        let axis = if alt_sign.abs() > 1e-9 { 1 } else { 0 };
        let degrees = if axis == 1 {
            altitude - alt
        } else {
            signed_az_delta(az, azimuth)
        };
        self.send(Command::Jog { axis, degrees });
    }

    fn ui_focus(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_FOCUS);
        ui.weak(i18n::FOCUS_HINT);
        if !self.connected {
            ui.label(i18n::FOCUS_DISCONNECTED);
            return;
        }
        let present: Vec<u8> = self
            .focusers
            .iter()
            .filter(|f| f.present)
            .map(|f| f.index)
            .collect();
        if present.is_empty() {
            ui.label(RichText::new(i18n::FOCUS_MISSING).color(CONTROL));
            if let Some(err) = self
                .focusers
                .iter()
                .find_map(|f| f.error.as_ref())
            {
                ui.label(RichText::new(err).small().color(CONTROL));
            }
            if !self.focuser_error.is_empty() {
                ui.label(RichText::new(&self.focuser_error).color(CONTROL));
            }
            return;
        }
        let idx = self.selected_optics;
        let st = self.focusers[idx as usize].clone();
        ui.label(if idx == 0 {
            i18n::FOCUS_0
        } else {
            i18n::FOCUS_1
        });
        if !st.present {
            ui.label(RichText::new(i18n::FOCUS_MISSING).color(CONTROL));
            return;
        }
        if !st.name.trim().is_empty() {
            ui.weak(&st.name);
        }
        kv(
            ui,
            i18n::FOCUS_POSITION,
            st.position
                .map(|p| p.to_string())
                .unwrap_or_else(|| i18n::FOCUS_POS_UNKNOWN.into()),
        );
        if let Some(max) = st.max_step {
            kv(ui, i18n::FOCUS_MAX, max.to_string());
        }
        let moving = st.is_moving == Some(true);
        ui.label(if moving {
            RichText::new(i18n::FOCUS_MOVING).color(LABEL)
        } else {
            RichText::new(i18n::FOCUS_IDLE).weak()
        });
        if st.absolute == Some(false) {
            ui.weak(i18n::FOCUS_RELATIVE);
        }
        ui.horizontal(|ui| {
            ui.label(i18n::FOCUS_STEP);
            ui.add(egui::TextEdit::singleline(&mut self.focus_step).desired_width(70.0));
        });
        let locked = moving || self.autofocusing;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!locked, |ui| {
                if ui.button(i18n::FOCUS_IN).clicked() {
                    self.on_focus_nudge(-1);
                }
                if ui.button(i18n::FOCUS_OUT).clicked() {
                    self.on_focus_nudge(1);
                }
            });
            if self.autofocusing {
                if ui.button(i18n::FOCUS_HALT).clicked() {
                    self.focuser_error.clear();
                    self.send(Command::FocuserHalt {
                        index: self.selected_optics,
                    });
                }
            } else {
                ui.add_enabled_ui(!moving, |ui| {
                    if ui.button(i18n::AUTOFOCUS).clicked() {
                        self.on_autofocus();
                    }
                });
                ui.add_enabled_ui(moving, |ui| {
                    if ui.button(i18n::FOCUS_HALT).clicked() {
                        self.focuser_error.clear();
                        self.send(Command::FocuserHalt {
                            index: self.selected_optics,
                        });
                    }
                });
            }
        });
        ui.weak(i18n::AUTOFOCUS_HINT);
        if st.absolute != Some(false) {
            ui.horizontal(|ui| {
                ui.label(i18n::FOCUS_ABS);
                ui.add(egui::TextEdit::singleline(&mut self.focus_goto).desired_width(80.0));
                ui.add_enabled_ui(!locked, |ui| {
                    if ui.button(i18n::FOCUS_ABS_GO).clicked() {
                        self.on_focus_goto();
                    }
                });
            });
        }
        if !self.focuser_error.is_empty() {
            ui.label(RichText::new(&self.focuser_error).color(CONTROL));
        }
    }

    /// Focus = viseur : démarre le Live view si besoin (jamais une pose photo).
    fn ensure_live_for_focus(&mut self) {
        if self.live_view_active || !self.connected || !self.jsonrpc_ok {
            return;
        }
        if self.landscape_video || self.landscape_video_arm || self.session_active {
            self.send(Command::StopExposure);
            self.landscape_video = false;
            self.landscape_video_arm = false;
            self.session_active = false;
            self.session_arm = false;
        }
        let duration_s = self.landscape_duration().unwrap_or(0.002);
        self.send(Command::StartLiveView {
            duration_s,
            auto_exposure: self.live_ae,
        });
    }

    fn on_autofocus(&mut self) {
        let idx = self.selected_optics;
        let st = &self.focusers[idx as usize];
        if effective_focus_position(st).is_none() {
            let msg = "Position inconnue : autofocus impossible.".to_string();
            self.focuser_error = msg.clone();
            self.log(msg, true);
            return;
        }
        let step = match self.focus_step.trim().replace(',', ".").parse::<f64>() {
            Ok(v) if v >= 1.0 => v.round() as i32,
            _ => {
                self.focuser_error = "Le pas doit être un entier ≥ 1.".into();
                return;
            }
        };
        if !self.jsonrpc_ok {
            let msg = "Autofocus : viseur JSON-RPC requis.".to_string();
            self.focuser_error = msg.clone();
            self.log(msg, true);
            return;
        }
        self.ensure_live_for_focus();
        self.focuser_error.clear();
        self.persist();
        // Stabilisation avant lecture d’une trame live (pas une durée de pose).
        self.send(Command::Autofocus {
            index: idx,
            step,
            duration_s: 0.35,
        });
    }

    fn on_focus_nudge(&mut self, sign: i32) {
        let step = match self.focus_step.trim().replace(',', ".").parse::<f64>() {
            Ok(v) if v >= 1.0 => v.round() as i32,
            _ => {
                self.focuser_error = "Le pas doit être un entier ≥ 1.".into();
                return;
            }
        };
        let cap = self.focusers[self.selected_optics as usize]
            .max_increment
            .unwrap_or(10_000)
            .max(1);
        let delta = (step.clamp(1, cap)) * sign;
        self.ensure_live_for_focus();
        self.focuser_error.clear();
        self.persist();
        self.send(Command::FocuserNudge {
            index: self.selected_optics,
            delta,
        });
    }

    fn on_focus_goto(&mut self) {
        let pos = match self.focus_goto.trim().replace(',', ".").parse::<f64>() {
            Ok(v) => v.round() as i32,
            Err(_) => {
                self.focuser_error = "Position cible invalide.".into();
                return;
            }
        };
        self.ensure_live_for_focus();
        self.focuser_error.clear();
        self.send(Command::FocuserGoto {
            index: self.selected_optics,
            position: pos,
        });
    }
}

const BG: Color32 = Color32::from_rgb(0x16, 0x05, 0x05);
const EXTREME: Color32 = Color32::from_rgb(0x0e, 0x03, 0x03);
const CARD: Color32 = Color32::from_rgb(0x3d, 0x12, 0x10);
const LABEL: Color32 = Color32::from_rgb(0xff, 0xe1, 0x4d);
const CONTROL: Color32 = Color32::from_rgb(0xff, 0x93, 0x20);

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG;
    visuals.panel_fill = BG;
    visuals.extreme_bg_color = EXTREME;
    visuals.faint_bg_color = CARD;
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.fg_stroke.color = LABEL;
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x62, 0x20, 0x18);
    visuals.widgets.inactive.fg_stroke.color = CONTROL;
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x7a, 0x28, 0x20);
    visuals.widgets.hovered.fg_stroke.color = CONTROL;
    visuals.widgets.active.bg_fill = Color32::from_rgb(0x4a, 0x14, 0x14);
    visuals.widgets.active.fg_stroke.color = CONTROL;
    visuals.widgets.open.bg_fill = Color32::from_rgb(0x62, 0x20, 0x18);
    visuals.widgets.open.fg_stroke.color = CONTROL;
    visuals.selection.bg_fill = Color32::from_rgb(0xc4, 0x3a, 0x18);
    visuals.selection.stroke.color = CONTROL;
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 6.0);
    });
}

fn banner_bg(banner: Banner) -> Color32 {
    match banner {
        Banner::Empty => CARD,
        Banner::Scanning | Banner::Connecting => Color32::from_rgb(0x62, 0x20, 0x18),
        Banner::NotFound => Color32::from_rgb(0x6a, 0x18, 0x12),
        Banner::Connected => Color32::from_rgb(0x5c, 0x28, 0x10),
        Banner::Slewing => Color32::from_rgb(0x7a, 0x3a, 0x14),
        Banner::Exposing => Color32::from_rgb(0x8e, 0x32, 0x24),
        Banner::HttpError => Color32::from_rgb(0x8a, 0x14, 0x12),
        Banner::AlpacaDisabled => Color32::from_rgb(0x6a, 0x22, 0x0c),
    }
}

fn banner_text(banner: Banner) -> &'static str {
    match banner {
        Banner::Empty => i18n::BANNER_EMPTY,
        Banner::Scanning => i18n::BANNER_SCANNING,
        Banner::NotFound => i18n::BANNER_NOT_FOUND,
        Banner::Connecting => i18n::BANNER_CONNECTING,
        Banner::Connected => i18n::BANNER_CONNECTED,
        Banner::Slewing => i18n::BANNER_SLEWING,
        Banner::Exposing => i18n::BANNER_EXPOSING,
        Banner::HttpError => i18n::BANNER_HTTP,
        Banner::AlpacaDisabled => "Alpaca injoignable",
    }
}

fn kv(ui: &mut Ui, k: &str, v: String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).weak());
        ui.label(RichText::new(v).strong());
    });
}

fn yn(v: Option<bool>) -> String {
    match v {
        Some(true) => i18n::YES.into(),
        Some(false) => i18n::NO.into(),
        None => i18n::UNKNOWN.into(),
    }
}

fn nonempty<'a>(s: &'a str, fallback: &'a str) -> &'a str {
    if s.is_empty() {
        fallback
    } else {
        s
    }
}

fn format_duration(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

const TRIAL_STOPS: &[(f64, &str)] = &[
    (1.0 / 1000.0, "1/1000"),
    (1.0 / 500.0, "1/500"),
    (1.0 / 250.0, "1/250"),
    (1.0 / 125.0, "1/125"),
    (1.0 / 60.0, "1/60"),
    (1.0 / 30.0, "1/30"),
    (1.0 / 15.0, "1/15"),
    (1.0 / 8.0, "1/8"),
    (1.0 / 4.0, "1/4"),
    (1.0 / 2.0, "1/2"),
    (1.0, "1 s"),
    (2.0, "2 s"),
    (5.0, "5 s"),
    (10.0, "10 s"),
    (15.0, "15 s"),
    (30.0, "30 s"),
];

const PHOTO_STOPS: &[(f64, &str)] = &[
    (1.0 / 1000.0, "1/1000"),
    (1.0 / 500.0, "1/500"),
    (1.0 / 250.0, "1/250"),
    (1.0 / 125.0, "1/125"),
    (1.0 / 60.0, "1/60"),
    (1.0 / 30.0, "1/30"),
    (1.0 / 15.0, "1/15"),
    (1.0 / 8.0, "1/8"),
    (1.0 / 4.0, "1/4"),
    (1.0 / 2.0, "1/2"),
    (1.0, "1 s"),
];

const VIDEO_STOPS: &[(f64, &str)] = &[
    (1.0 / 250.0, "1/250"),
    (1.0 / 125.0, "1/125"),
    (1.0 / 60.0, "1/60"),
    (1.0 / 30.0, "1/30"),
    (1.0 / 15.0, "1/15"),
    (1.0 / 8.0, "1/8"),
    (1.0 / 4.0, "1/4"),
];

fn exposure_near(a: f64, b: f64) -> bool {
    let scale = a.abs().max(b.abs()).max(1e-9);
    (a - b).abs() / scale < 0.02
}

fn exposure_field(seconds: f64, stops: &[(f64, &str)]) -> String {
    for (value, label) in stops {
        if exposure_near(seconds, *value) {
            return (*label).to_string();
        }
    }
    if seconds < 0.1 {
        config::format_exposure(seconds)
    } else {
        let rounded = (seconds * 1000.0).round() / 1000.0;
        format!("{rounded}").replace('.', ",")
    }
}

fn store_day_exposure(field: &str, dest: &mut f64) {
    if let Ok(seconds) = config::parse_exposure_seconds(field) {
        if (0.001..=2.0).contains(&seconds) {
            *dest = seconds;
        }
    }
}

/// Cible Alt-Az. `None` si l’altitude est déjà en butée dans le sens demandé.
fn target_altaz(alt: f64, az: f64, d_alt: f64, d_az: f64) -> Option<(f64, f64)> {
    let altitude = (alt + d_alt).clamp(0.0, 90.0);
    if d_alt.abs() > 1e-9 && (altitude - alt).abs() < 1e-6 {
        return None;
    }
    let azimuth = (az + d_az).rem_euclid(360.0);
    Some((altitude, azimuth))
}

fn signed_az_delta(from: f64, to: f64) -> f64 {
    let mut d = to - from;
    if d > 180.0 {
        d -= 360.0;
    }
    if d < -180.0 {
        d += 360.0;
    }
    d
}

fn chrono_lite() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let h = (secs / 3600) % 24;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::{exposure_near, target_altaz};

    #[test]
    fn altaz_step_wraps_azimuth_and_stops_at_altitude_limits() {
        let (alt, az) = target_altaz(40.0, 359.0, 0.0, 2.0).unwrap();
        assert!((alt - 40.0).abs() < 1e-9);
        assert!((az - 1.0).abs() < 1e-9);
        let (alt, az) = target_altaz(40.0, 1.0, 0.0, -2.0).unwrap();
        assert!((alt - 40.0).abs() < 1e-9);
        assert!((az - 359.0).abs() < 1e-9);
        let (alt, az) = target_altaz(89.0, 10.0, 2.0, 0.0).unwrap();
        assert!((alt - 90.0).abs() < 1e-9);
        assert!((az - 10.0).abs() < 1e-9);
        assert!(target_altaz(90.0, 10.0, 1.0, 0.0).is_none());
        assert!(target_altaz(0.0, 10.0, -1.0, 0.0).is_none());
        assert!((super::signed_az_delta(359.0, 1.0) - 2.0).abs() < 1e-9);
        assert!((super::signed_az_delta(1.0, 359.0) + 2.0).abs() < 1e-9);
    }

    #[test]
    fn day_stops_match_their_labels() {
        assert!(exposure_near(1.0 / 125.0, 0.008));
        assert!(exposure_near(1.0 / 30.0, 0.033333));
        assert!(!exposure_near(0.008, 0.004));
    }
}
