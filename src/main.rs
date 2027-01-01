mod api;
mod bluez;
mod error;
mod hexutil;
mod state;
mod uuid_names;

#[cfg(test)]
#[path = "../tests/mock_bluez/mod.rs"]
mod mock_bluez;

use std::net::SocketAddr;
use std::path::Path;

use axum::Router;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("webble: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("webble=info,tower_http=warn")),
        )
        .compact()
        .try_init()
        .map_err(|e| format!("could not initialise logging: {e}"))?;

    let addr: SocketAddr = std::env::var("WEBBLE_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:3000".into())
        .parse()?;
    let static_dir = std::env::var("WEBBLE_STATIC_DIR").unwrap_or_else(|_| "frontend/dist".into());

    let conn = zbus::Connection::system()
        .await
        .map_err(|e| format!("could not connect to the system D-Bus: {e}"))?;
    let state = state::AppState::new(conn);
    bluez::start_event_loop(&state)
        .await
        .map_err(|e| format!("could not subscribe to BlueZ signals: {e}"))?;

    let index = Path::new(&static_dir).join("index.html");
    if !index.exists() {
        tracing::warn!(
            "No frontend build found at {}. Run `make frontend` (or `cd frontend && npm run build`) first; API routes are still available.",
            index.display()
        );
    }
    let static_files = ServeDir::new(&static_dir).not_found_service(ServeFile::new(index));

    let shutdown_state = state.clone();
    let app = Router::new()
        .nest("/api", api::router())
        .fallback_service(static_files)
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("WebBLE listening on http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            shutdown_state.shutdown();
        })
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
