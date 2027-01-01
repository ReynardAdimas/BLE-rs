mod agent;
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
    let allow_remote = matches!(std::env::var("WEBBLE_ALLOW_REMOTE").as_deref(), Ok("1"));
    bind_allowed(addr, allow_remote)?;
    let static_dir = std::env::var("WEBBLE_STATIC_DIR").unwrap_or_else(|_| "frontend/dist".into());

    let conn = zbus::Connection::system()
        .await
        .map_err(|e| format!("could not connect to the system D-Bus: {e}"))?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let state = state::AppState::new(conn);
    if let Err(err) = agent::register(&state).await {
        tracing::warn!("agent: could not register the BlueZ pairing agent: {err}");
    }
    if let Err(err) = bluez::start_event_loop(&state).await {
        if let Err(unregister_err) = agent::unregister(&state).await {
            tracing::warn!("agent: could not unregister the BlueZ pairing agent: {unregister_err}");
        }
        return Err(format!("could not subscribe to BlueZ signals: {err}").into());
    }

    let index = Path::new(&static_dir).join("index.html");
    if !index.exists() {
        tracing::warn!(
            "No frontend build found at {}. Run `make frontend` (or `cd frontend && npm run build`) first; API routes are still available.",
            index.display()
        );
    }
    let static_files = ServeDir::new(&static_dir).not_found_service(ServeFile::new(index));

    let shutdown_state = state.clone();
    let unregister_state = state.clone();
    let app = Router::new()
        .nest("/api", api::router())
        .fallback_service(static_files)
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    tracing::info!("WebBLE listening on http://{addr}");
    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            shutdown_state.shutdown();
        })
        .await;
    if let Err(err) = agent::unregister(&unregister_state).await {
        tracing::warn!("agent: could not unregister the BlueZ pairing agent: {err}");
    }
    serve_result?;
    Ok(())
}

fn bind_allowed(addr: SocketAddr, allow_remote: bool) -> Result<(), String> {
    if addr.ip().is_loopback() || allow_remote {
        return Ok(());
    }
    Err(format!(
        "WEBBLE_ADDR={addr} listens beyond loopback; set WEBBLE_ALLOW_REMOTE=1 to allow unauthenticated network access"
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_binds_by_default_and_remote_requires_opt_in() {
        assert!(bind_allowed("127.0.0.1:3000".parse().unwrap(), false).is_ok());
        assert!(bind_allowed("[::1]:3000".parse().unwrap(), false).is_ok());
        assert!(bind_allowed("0.0.0.0:3000".parse().unwrap(), false).is_err());
        assert!(bind_allowed("0.0.0.0:3000".parse().unwrap(), true).is_ok());
    }
}
