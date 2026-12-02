//! AgentCore Runtime container entrypoint: serves `GET /ping` and `POST /invocations` on port 8080.
use std::net::SocketAddr;
use std::sync::Arc;

use strandlings_lambda::cloud::{env_or, runtime_from_env};
use strandlings_lambda::runtime_server::router;
use strandlings_lambda::turn::TurnCtx;

async fn shutdown_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = term.recv() => {},
        _ = tokio::signal::ctrl_c() => {},
    }
    tracing::info!("shutting down");
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    strandlings_lambda::init_logging();
    // Same stance as the Lambda: the harness writes nothing (no sessions, memory or skills); /tmp is the only writable place.
    let _ = std::env::set_current_dir("/tmp");
    let timeout: u64 = env_or("MODEL_TIMEOUT_S", "25").parse().unwrap_or(25);
    let rt = runtime_from_env(false, timeout).await?;
    let ctx = Arc::new(TurnCtx { store: rt.store, st: rt.st });
    let port: u16 = env_or("PORT", "8080").parse().unwrap_or(8080);
    // 0.0.0.0 on purpose: AgentCore routes to the container internally. The port is never exposed to the internet.
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "strandlings runtime ready");
    axum::serve(listener, router(ctx)).with_graceful_shutdown(shutdown_signal()).await?;
    Ok(())
}
