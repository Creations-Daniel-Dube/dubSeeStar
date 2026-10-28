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
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title(i18n::WINDOW_TITLE),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        i18n::WINDOW_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(app::SeeStarApp::new(cc, cmd_tx, evt_rx, config)))),
    )
}
