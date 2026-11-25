//! Strandlings server binary.
//!
//!   strandlings-server serve          start the API + dashboard (default)
//!   strandlings-server demo [pace_ms] run the 15-step Genesis demo headlessly and print a JSON report

use std::sync::Arc;

use strandlings_agent::SystemClock;
use strandlings_core::model::Actor;
use strandlings_server::{api, build_state, config_from_env, demo, flow, pump};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,strands=warn".into())).with_writer(std::io::stderr).json().init();
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    let cfg = config_from_env();
    match cmd.as_str() {
        "demo" => {
            let mut cfg = cfg;
            cfg.pace_ms = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            let tmp = std::env::temp_dir().join(format!("strandlings-demo-{}", std::process::id()));
            cfg.data_dir = if std::env::var("STRANDLINGS_DATA").is_ok() { cfg.data_dir } else { tmp };
            let (st, _store) = build_state(cfg, Arc::new(SystemClock));
            let pace = st.config.pace_ms;
            let report = demo::run(&st, Actor::Presenter("cli".into()), pace).await;
            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            if !report.ok {
                eprintln!("DEMO FAILED: {:?}", report.checks.iter().filter(|(_, ok)| !ok).collect::<Vec<_>>());
                std::process::exit(1);
            }
        }
        _ => {
            let addr = cfg.addr.clone();
            let (st, store) = build_state(cfg, Arc::new(SystemClock));
            tokio::spawn(pump(st.clone(), store));
            tokio::spawn(flow::scheduler(st.clone()));
            let app = api::router(st.clone());
            let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind address");
            tracing::info!("Strandlings Genesis server on http://{addr} (brain: {}, dashboard: /dashboard.html, simulator: /sim.html)", st.primary_brain.name());
            axum::serve(listener, app).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await.expect("server");
        }
    }
}
