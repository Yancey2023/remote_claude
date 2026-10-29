use crate::{
    api::rate_limit::LoginRateLimiter,
    config::Config,
    store::SqliteStore,
    ws::{client_hub::ClientHub, web_hub::WebHub, AppState},
};
use std::sync::Arc;

pub async fn state() -> Arc<AppState> {
    let config = Config {
        admin_user: "admin".into(),
        admin_pass: "test-admin-password".into(),
        jwt_secret: "test-only-secret".into(),
        database_url: "sqlite::memory:".into(),
        host: "127.0.0.1".into(),
        port: 0,
        jwt_expiry_hours: 24,
        heartbeat_interval_secs: 1,
        heartbeat_timeout_secs: 5,
        allowed_origin: String::new(),
        downloads_dir: "downloads".into(),
    };
    Arc::new(AppState {
        store: SqliteStore::new(&config.database_url).await.unwrap(),

        config: Arc::new(config),
        client_hub: ClientHub::new(),
        web_hub: WebHub::new(),
        login_rate_limiter: LoginRateLimiter::new(10, 300),
        ws_rate_limiter: Arc::new(LoginRateLimiter::new(30, 60)),
        register_rate_limiter: Arc::new(LoginRateLimiter::new(5, 60)),
        pending_dir_requests: crate::ws::requests::RequestBroker::default(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        tasks: tokio_util::task::TaskTracker::new(),
    })
}
