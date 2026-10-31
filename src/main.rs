mod alpaca;
mod app;
mod config;
mod i18n;
mod worker;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "dub_seestar=info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--scan-once") {
        let extra = args.into_iter().find(|a| a != "--scan-once");
        return scan_once(extra);
    }

    let config = config::Config::load();
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let (evt_tx, evt_rx) = std::sync::mpsc::channel();

    std::thread::Builder::new()
        .name("seestar-alpaca".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("seestar-rt")
                .build()
                .expect("runtime tokio");
            rt.block_on(worker::run(cmd_rx, evt_tx));
        })
        .expect("thread alpaca");

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([1040.0, 640.0])
            .with_title(i18n::WINDOW_TITLE)
            .with_icon(load_icon()),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        i18n::WINDOW_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(app::SeeStarApp::new(cc, cmd_tx, evt_rx, config)))),
    )
}

fn load_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../images/dubSeeStar.png"))
        .expect("icône PNG de l'application")
}

/// Découverte réseau sans fenêtre — pour vérifier la recherche sans bloquer l’UI.
fn scan_once(extra: Option<String>) -> eframe::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime tokio");
    rt.block_on(async move {
        let devices = alpaca::discover(extra.as_deref()).await;
        if devices.is_empty() {
            eprintln!("Aucun appareil Alpaca trouvé.");
            std::process::exit(1);
        }
        for d in &devices {
            let kinds: Vec<String> = d
                .devices
                .iter()
                .map(|x| format!("{} {}", x.device_type, x.device_number))
                .collect();
            println!(
                "{}\t{}:{}\t{}\t{}",
                d.label,
                d.ip,
                d.port,
                d.via,
                kinds.join(", ")
            );
        }
    });
    Ok(())
}
