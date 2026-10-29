mod api;
mod auth;
mod config;
mod error;
mod models;
mod network;
mod services;
mod store;
#[cfg(test)]
mod test_support;
mod ws;

use std::sync::Arc;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing::{error, info};

use ws::client_hub::ClientHub;
use ws::web_hub::WebHub;
use ws::AppState;

#[tokio::main]
async fn main() {
    // Initialize tracing
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "remote_claude_server=debug,tower_http=debug".into()),
        )
        .with_target(true)
        .init();

    // Set panic hook — catch panics, log them, keep running
    std::panic::set_hook(Box::new(|panic_info| {
        let msg = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic".to_string()
        };
        let location = panic_info
            .location()
            .map(|l| l.to_string())
            .unwrap_or_default();
        error!(message = %msg, location = %location, "PANIC caught");
    }));

    let mut config = config::Config::load();

    // Auto-generate jwt_secret if empty (first run)
    config.ensure_jwt_secret();

    let store = store::SqliteStore::new(&config.database_url)
        .await
        .expect("failed to initialize database");
    let client_hub = ClientHub::new();
    let web_hub = WebHub::new();

    let login_rate_limiter = api::rate_limit::LoginRateLimiter::new(10, 300); // 10 attempts per 5 min per IP
    let ws_rate_limiter = Arc::new(api::rate_limit::LoginRateLimiter::new(30, 60)); // 30 WS upgrades per min per IP
    let register_rate_limiter = Arc::new(api::rate_limit::LoginRateLimiter::new(5, 60)); // 5 registration attempts per min per IP

    let state = Arc::new(AppState {
        config: Arc::new(config.clone()),
        client_hub,
        web_hub,
        store,
        login_rate_limiter,
        ws_rate_limiter,
        register_rate_limiter,
        pending_dir_requests: crate::ws::requests::RequestBroker::default(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        tasks: tokio_util::task::TaskTracker::new(),
    });

    state
        .session_service()
        .restore()
        .await
        .expect("failed to restore sessions");

    // Build router
    let app = api::router()
        .route("/ws/{*path}", get(ws_upgrade))
        .route("/", get(|| async { "Remote Claude Server" }))
        .layer({
            use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
            use axum::http::Method;

            let cors = CorsLayer::new()
                .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::PATCH])
                .allow_headers([CONTENT_TYPE, AUTHORIZATION]);
            if config.allowed_origin.is_empty() {
                cors
            } else {
                cors.allow_origin(
                    config
                        .allowed_origin
                        .parse::<axum::http::HeaderValue>()
                        .map(AllowOrigin::exact)
                        .unwrap_or(AllowOrigin::any()),
                )
            }
        })
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    let addr = format!("{}:{}", config.host, config.port);
    info!("remote-claude-server starting on {}", addr);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("failed to bind address");

    let shutdown = state.shutdown.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            shutdown.cancel();
        })
        .await
        .expect("server error");
    state.tasks.close();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), state.tasks.wait()).await;
    state.store.pool.close().await;
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    Path(path): Path<String>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
) -> Response {
    let client_ip = network::extract_client_ip(&headers);
    let path = format!("/ws/{path}");

    // Rate limit WebSocket upgrades per IP (prevents connection flood)
    {
        let s = &state;
        if !s.ws_rate_limiter.check_and_record(client_ip) {
            return (StatusCode::TOO_MANY_REQUESTS, "too many connections").into_response();
        }
    }

    info!(%path, "WebSocket upgrade request");
    let tracker = state.tasks.clone();
    ws.on_upgrade(move |socket| async move {
        let _ = tracker
            .spawn(ws::ws_handler(socket, path, client_ip, state))
            .await;
    })
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! { _=tokio::signal::ctrl_c()=>{}, _=term.recv()=>{} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
