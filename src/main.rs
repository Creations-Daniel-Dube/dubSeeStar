mod alpaca;
mod app;
mod config;
mod i18n;
mod imaging;
mod jsonrpc;
mod stellarium;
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
    if let Some(pos) = args.iter().position(|a| a == "--jsonrpc-ping") {
        let ip = args.get(pos + 1).cloned();
        return jsonrpc_ping(ip);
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

/// Sonde TCP 4700 sans fenêtre — valide le JSON-RPC sur le S30 Pro.
fn jsonrpc_ping(ip: Option<String>) -> eframe::Result<()> {
    let Some(ip) = ip.filter(|s| !s.trim().is_empty()) else {
        eprintln!("Usage : dub-seestar --jsonrpc-ping <IP>");
        std::process::exit(2);
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime tokio");
    rt.block_on(async move {
        let pem = std::env::var("SEESTAR_KEY_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| jsonrpc::discover_interop_pem(None));
        match jsonrpc::JsonRpcClient::connect_with(
            ip.trim(),
            jsonrpc::ConnectOptions {
                interop_pem: pem,
                ..jsonrpc::ConnectOptions::default()
            },
        )
        .await
        {
            Ok(c) => match c.ping().await {
                Ok(state) => {
                    println!("JSON-RPC OK sur {ip}:{}", jsonrpc::CONTROL_PORT);
                    println!("{state}");
                }
                Err(e) => {
                    eprintln!("Connecté mais ping échoué : {e}");
                    std::process::exit(1);
                }
            },
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    });
    Ok(())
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
