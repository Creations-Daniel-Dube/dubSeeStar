use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, RichText, TextureHandle, TextureOptions, Ui, Vec2,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::alpaca::{
    camera_state_label, paired_channel, CameraStatus, DiscoveredDevice, FocuserStatus,
    TelescopeStatus,
};
use crate::config::{self, Config};
use crate::i18n;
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
    Other,
}

impl Page {
    const ALL: [Page; 6] = [
        Page::Connection,
        Page::Settings,
        Page::Trials,
        Page::DeepSky,
        Page::Planetary,
        Page::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Connection => i18n::PAGE_CONNECTION,
            Page::Settings => i18n::PAGE_SETTINGS,
            Page::Trials => i18n::PAGE_TRIALS,
            Page::DeepSky => i18n::PAGE_DEEP_SKY,
            Page::Planetary => i18n::PAGE_PLANETARY,
            Page::Other => i18n::PAGE_OTHER,
        }
    }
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
        Self {
            cmd,
            evt,
            ip: config.last_ip.clone(),
            port: config.last_port.to_string(),
            ra_input: config.last_ra.clone(),
            dec_input: config.last_dec.clone(),
            duration_s: format_duration(config.last_exposure_s),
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
        }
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
        while let Ok(ev) = self.evt.try_recv() {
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
                }
                Event::Disconnected => {
                    self.connected = false;
                    self.slewing = false;
                    self.exposing = false;
                    self.status = TelescopeStatus::default();
                    self.focusers = Default::default();
                    self.cameras = Default::default();
                    self.selected_optics = 0;
                    self.preview = None;
                    self.preview_caption.clear();
                    self.focuser_error.clear();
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
                Event::Preview(frame) => {
                    self.preview_loading = false;
                    let img = ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    );
                    self.preview =
                        Some(ctx.load_texture("seestar-preview", img, TextureOptions::LINEAR));
                    self.preview_caption = match frame.source {
                        crate::alpaca::PreviewSource::Jpeg => {
                            format!("JPEG {}×{}", frame.width, frame.height)
                        }
                        crate::alpaca::PreviewSource::ImageBytes => {
                            format!("ImageBytes Alpaca {}×{}", frame.width, frame.height)
                        }
                    };
                    self.log("Aperçu mis à jour.", false);
                }
                Event::PreviewUnavailable(msg) => {
                    self.preview_loading = false;
                    self.preview_caption = msg.clone();
                    self.log(msg, true);
                }
                Event::Slewing { active } => {
                    self.slewing = active;
                    self.refresh_banner();
                }
                Event::Exposing { active } => {
                    self.exposing = active;
                    self.preview_loading = active;
                    self.refresh_banner();
                }
                Event::HttpError(msg) => {
                    self.banner = Banner::HttpError;
                    self.banner_detail = msg.clone();
                    self.log(msg, true);
                }
                Event::AlpacaDisabled(msg) => {
                    self.connected = false;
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
            }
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
        if let Ok(d) = config::parse_float_field(&self.duration_s) {
            self.config.last_exposure_s = d;
        }
        if let Ok(step) = self.focus_step.trim().parse::<i32>() {
            self.config.last_focus_step = step.clamp(1, 10_000);
        }
        if let Ok(step) = config::parse_float_field(&self.altaz_step) {
            self.config.last_altaz_step = step.clamp(0.05, 30.0);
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
                self.send(Command::Connect { ip, port });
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
        let duration = match config::parse_float_field(&self.duration_s) {
            Ok(v) if v > 0.0 && v <= 360.0 => v,
            Ok(_) => {
                self.log("Durée de pose : entre 0,1 s et 360 s.", true);
                return;
            }
            Err(e) => {
                self.log(format!("Durée : {e}"), true);
                return;
            }
        };
        self.persist();
        self.preview_loading = false;
        self.send(Command::StartExposure {
            duration_s: duration,
            light: self.light,
        });
    }
}

impl eframe::App for SeeStarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if self.connected
            || matches!(
                self.banner,
                Banner::Scanning | Banner::Connecting | Banner::Slewing | Banner::Exposing
            )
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
                    ui.heading(RichText::new(i18n::APP_HEADING).color(LABEL));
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
            let cam = if self.selected_optics == 0 {
                i18n::CAMERA_0
            } else {
                i18n::CAMERA_1
            };
            ui.heading(format!("{} — {cam}", i18n::SECTION_PREVIEW));
            if self.preview_loading {
                ui.label(i18n::PREVIEW_LOADING);
            } else if let Some(tex) = &self.preview {
                ui.label(&self.preview_caption);
                let avail = ui.available_size();
                let size = tex.size_vec2();
                let scale = (avail.x / size.x).min(avail.y / size.y).min(1.0);
                let draw = Vec2::new(size.x * scale, size.y * scale);
                ui.image((tex.id(), draw));
            } else if !self.preview_caption.is_empty() {
                ui.label(RichText::new(&self.preview_caption).color(CONTROL));
                ui.add_space(8.0);
                ui.weak(i18n::PREVIEW_UNAVAILABLE);
            } else {
                ui.add_space(24.0);
                ui.label(i18n::PREVIEW_EMPTY);
            }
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
                self.page = page;
                self.page_notice.clear();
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
                self.ui_altaz(ui);
                ui.separator();
                self.ui_focus(ui);
                ui.separator();
                self.ui_exposure(ui);
            }
            Page::DeepSky => self.ui_deep_sky(ui),
            Page::Planetary => self.ui_planetary(ui),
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
        ui.add(egui::TextEdit::singleline(&mut self.duration_s).desired_width(80.0));
        ui.weak(i18n::DURATION_SETTINGS_HINT);
        ui.add_space(8.0);
        ui.separator();
        ui.heading(i18n::DEW_HEATER);
        ui.weak(i18n::DEW_HEATER_HINT);
        if ui.button(i18n::DEW_HEATER_ON).clicked() {
            self.coming_soon(i18n::DEW_HEATER_ON);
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
        if ui.button(i18n::SAVE_DIR_BROWSE).clicked() {
            self.coming_soon(i18n::SAVE_DIR_BROWSE);
        }
        self.show_notice(ui);
    }

    fn ui_deep_sky(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_DEEP_SKY);
        ui.weak(i18n::DEEP_SKY_INTRO);
        ui.add_space(8.0);
        ui.label(RichText::new(i18n::DEEP_SKY_CAPTURE).strong());
        ui.horizontal(|ui| {
            if ui.button(i18n::START_SESSION).clicked() {
                self.coming_soon(i18n::START_SESSION);
            }
            if ui.button(i18n::STOP_SESSION).clicked() {
                self.coming_soon(i18n::STOP_SESSION);
            }
        });
        if ui.button(i18n::RECENTER).clicked() {
            self.coming_soon(i18n::RECENTER);
        }
        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new(i18n::DEEP_SKY_TOOLS).strong());
        if ui.button(i18n::AUTOFOCUS).clicked() {
            self.coming_soon(i18n::AUTOFOCUS);
        }
        if ui.button(i18n::DUAL_BAND).clicked() {
            self.coming_soon(i18n::DUAL_BAND);
        }
        self.show_notice(ui);
    }

    fn ui_planetary(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_PLANETARY);
        ui.weak(i18n::PLANETARY_INTRO);
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading(i18n::SUN);
            ui.label(RichText::new(i18n::SUN_FILTER).color(CONTROL));
            ui.horizontal(|ui| {
                if ui.button(i18n::START_SUN).clicked() {
                    self.coming_soon(i18n::START_SUN);
                }
                if ui.button(i18n::STOP_SUN).clicked() {
                    self.coming_soon(i18n::STOP_SUN);
                }
            });
        });
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading(i18n::MOON);
            ui.horizontal(|ui| {
                if ui.button(i18n::START_MOON).clicked() {
                    self.coming_soon(i18n::START_MOON);
                }
                if ui.button(i18n::STOP_MOON).clicked() {
                    self.coming_soon(i18n::STOP_MOON);
                }
            });
        });
        self.show_notice(ui);
    }

    fn ui_other(&mut self, ui: &mut Ui) {
        ui.heading(i18n::PAGE_OTHER);
        ui.weak(i18n::OTHER_INTRO);
        ui.add_space(8.0);
        if ui.button(i18n::MOSAIC).clicked() {
            self.coming_soon(i18n::MOSAIC);
        }
        if ui.button(i18n::LANDSCAPE).clicked() {
            self.coming_soon(i18n::LANDSCAPE);
        }
        if ui.button(i18n::STAR_TRAIL).clicked() {
            self.coming_soon(i18n::STAR_TRAIL);
        }
        self.show_notice(ui);
    }

    fn coming_soon(&mut self, name: &str) {
        let msg = format!("{name} : {}", i18n::COMING_SOON);
        self.page_notice = msg.clone();
        self.log(msg, false);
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

    fn ui_exposure(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_EXPOSURE);
        let shown = if self.duration_s.trim().is_empty() {
            i18n::UNKNOWN.to_string()
        } else {
            format!("{} s", self.duration_s.trim())
        };
        kv(ui, i18n::DURATION, shown);
        ui.weak(i18n::DURATION_FROM_SETTINGS);
        ui.checkbox(&mut self.light, i18n::LIGHT_FRAME);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.connected && !self.exposing, |ui| {
                if ui.button(i18n::START_EXPOSURE).clicked() {
                    self.on_expose();
                }
            });
            ui.add_enabled_ui(self.connected && self.exposing, |ui| {
                if ui.button(i18n::STOP_EXPOSURE).clicked() {
                    self.send(Command::StopExposure);
                }
            });
            ui.add_enabled_ui(self.connected && !self.exposing, |ui| {
                if ui.button(i18n::REFRESH_PREVIEW).clicked() {
                    self.preview_loading = true;
                    self.send(Command::FetchPreview);
                }
            });
        });
    }

    fn ui_altaz(&mut self, ui: &mut Ui) {
        ui.heading(i18n::SECTION_ALTAZ);
        ui.weak(i18n::ALTAZ_HINT);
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
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!moving, |ui| {
                if ui.button(i18n::FOCUS_IN).clicked() {
                    self.on_focus_nudge(-1);
                }
                if ui.button(i18n::FOCUS_OUT).clicked() {
                    self.on_focus_nudge(1);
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
        });
        if st.absolute != Some(false) {
            ui.horizontal(|ui| {
                ui.label(i18n::FOCUS_ABS);
                ui.add(egui::TextEdit::singleline(&mut self.focus_goto).desired_width(80.0));
                ui.add_enabled_ui(!moving, |ui| {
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
    use super::target_altaz;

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
}
