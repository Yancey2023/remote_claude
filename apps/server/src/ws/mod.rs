pub mod client_hub;
#[cfg(test)]
mod integration_tests;
pub mod requests;
pub mod session;
pub mod web_hub;

use std::sync::Arc;

use axum::extract::ws::WebSocket;
use std::net::IpAddr;
use tracing::Instrument;

use crate::api::rate_limit::LoginRateLimiter;
use crate::config::Config;

pub struct AppState {
    pub shutdown: tokio_util::sync::CancellationToken,
    pub tasks: tokio_util::task::TaskTracker,
    pub config: Arc<Config>,
    pub client_hub: client_hub::ClientHub,
    pub web_hub: web_hub::WebHub,
    pub store: crate::store::SqliteStore,
    pub login_rate_limiter: LoginRateLimiter,
    pub ws_rate_limiter: Arc<LoginRateLimiter>,
    pub register_rate_limiter: Arc<LoginRateLimiter>,
    /// Maps list_directory request_id → web user_id for routing responses back
    pub pending_dir_requests: requests::RequestBroker,
}

impl AppState {
    pub fn session_service(&self) -> crate::services::sessions::SessionService {
        crate::services::sessions::SessionService::new(
            self.store.clone(),
            self.client_hub.clone(),
            self.web_hub.clone(),
        )
    }
}

/// Handle a raw WebSocket connection, routing by URL path.
pub async fn ws_handler(ws: WebSocket, path: String, client_ip: IpAddr, state: Arc<AppState>) {
    let s = &state;
    match path.as_str() {
        "/ws/client" => {
            let client_hub = s.client_hub.clone();
            let web_hub = s.web_hub.clone();
            let store = s.store.clone();
            let config = s.config.clone();
            let register_limiter = s.register_rate_limiter.clone();
            let pending_reqs = s.pending_dir_requests.clone();
            client_hub::handle_client_ws(
                ws,
                client_hub,
                web_hub,
                store,
                (*config).clone(),
                register_limiter,
                client_ip,
                pending_reqs,
                s.shutdown.clone(),
            )
            .instrument(tracing::info_span!("client_ws"))
            .await;
        }
        "/ws/web" => {
            let web_hub = s.web_hub.clone();
            let client_hub = s.client_hub.clone();
            let store = s.store.clone();
            let config = s.config.clone();
            let pending_reqs = s.pending_dir_requests.clone();
            web_hub::handle_web_ws(
                ws,
                web_hub,
                client_hub,
                store,
                (*config).clone(),
                pending_reqs,
                s.shutdown.clone(),
            )
            .instrument(tracing::info_span!("web_ws"))
            .await;
        }
        _ => {
            tracing::warn!("unknown ws path: {}", path);
        }
    }
}

/// Bound socket writes so a peer that stops reading cannot strand a task.
pub async fn send(
    socket: &mut futures_util::stream::SplitSink<WebSocket, axum::extract::ws::Message>,
    message: axum::extract::ws::Message,
) -> Result<(), String> {
    use futures_util::SinkExt;
    tokio::time::timeout(std::time::Duration::from_secs(5), socket.send(message))
        .await
        .map_err(|_| "socket write timed out".to_owned())?
        .map_err(|e| e.to_string())
}
