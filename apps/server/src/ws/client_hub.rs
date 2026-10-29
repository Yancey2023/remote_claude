use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use tokio::sync::{mpsc, RwLock};
use tokio::time::Instant;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::api::rate_limit::LoginRateLimiter;
use crate::config::Config;
use crate::store::SqliteStore;

use super::web_hub::WebHub;

/// Maximum age for pending directory listing requests before cleanup (30 seconds)

#[derive(Clone)]
pub struct ClientHub {
    /// Single lock protecting both maps. Both indices are always mutated together,
    /// so keeping them behind one lock makes lookups/removals atomic and avoids
    /// lock-ordering deadlocks between the two maps.
    inner: Arc<RwLock<HubInner>>,
    pub(crate) lifecycle: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct HubInner {
    /// device_id → device info + sender channel (primary map for hot-path lookups)
    connections: HashMap<String, OnlineDeviceEntry>,
    /// token → device_id (reverse index for registration/unregister)
    token_to_device_id: HashMap<String, String>,
}

#[derive(Clone)]
pub struct OnlineDeviceEntry {
    pub id: String,
    pub token: String,
    /// Unique identifier for this specific WebSocket connection. Used to make
    /// unregistration conditional so a stale connection's cleanup can never
    /// remove a newer connection that has already taken over.
    pub connection_id: String,
    pub cancel: tokio_util::sync::CancellationToken,
    #[allow(dead_code)]
    pub name: String,
    #[allow(dead_code)]
    pub version: String,
    pub tx: mpsc::Sender<String>,
    pub last_pong: Arc<RwLock<Instant>>,
}

impl ClientHub {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(HubInner::default())),
            lifecycle: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub async fn register(
        &self,
        token: &str,
        name: &str,
        version: &str,
        device_id: &str,
        tx: mpsc::Sender<String>,
    ) -> OnlineDeviceEntry {
        let id = device_id.to_string();
        let token_owned = token.to_string();
        let connection_id = Uuid::new_v4().to_string();
        let entry = OnlineDeviceEntry {
            id: id.clone(),
            token: token_owned.clone(),
            connection_id: connection_id.clone(),
            cancel: tokio_util::sync::CancellationToken::new(),
            name: name.to_string(),
            version: version.to_string(),
            tx,
            last_pong: Arc::new(RwLock::new(Instant::now())),
        };

        let mut inner = self.inner.write().await;
        inner.connections.insert(id.clone(), entry.clone());
        inner.token_to_device_id.insert(token_owned, id.clone());

        info!(device_id = %id, name = %name, connection_id = %connection_id, "device registered");
        entry
    }

    /// Unregister a connection ONLY if it is still the current connection for its
    /// device/token.
    ///
    /// Returns the removed entry when this connection was still the active one, and
    /// `None` when a newer connection has already taken over. This is the key guard
    /// against the reconnect race: a stale connection's delayed cleanup must never
    /// evict the freshly-registered connection, write an offline state, or notify
    /// the frontend that the device went offline.
    pub async fn unregister_if_current(
        &self,
        token: &str,
        connection_id: &str,
    ) -> Option<OnlineDeviceEntry> {
        let mut inner = self.inner.write().await;
        let device_id = inner.token_to_device_id.get(token)?.clone();
        let current = inner.connections.get(&device_id)?;
        if current.connection_id != connection_id {
            warn!(
                device_id = %device_id,
                connection_id = %connection_id,
                current_connection_id = %current.connection_id,
                "stale connection cleanup skipped; a newer connection already owns the device"
            );
            return None;
        }
        inner.token_to_device_id.remove(token);
        let entry = inner.connections.remove(&device_id);
        if let Some(ref e) = entry {
            info!(device_id = %e.id, connection_id = %connection_id, "device unregistered");
        }
        entry
    }

    /// Kick and unregister a device by its device_id.
    /// Returns the device token if found, so callers can await cleanup.
    pub async fn kick_and_unregister(&self, device_id: &str) -> Option<String> {
        let mut inner = self.inner.write().await;
        let entry = inner.connections.get(device_id)?;
        let token = entry.token.clone();
        entry.cancel.cancel();
        // Use try_send so a blocked receiver can never stall the hub lock; the
        // connection will be reaped by heartbeat timeout otherwise.
        let _ = entry.tx.try_send("__kick__".to_string());
        inner.connections.remove(device_id);
        inner.token_to_device_id.remove(&token);
        info!(device_id = %device_id, "device kicked and unregistered");
        Some(token)
    }

    pub async fn get_by_token(&self, token: &str) -> Option<OnlineDeviceEntry> {
        let inner = self.inner.read().await;
        let device_id = inner.token_to_device_id.get(token)?;
        inner.connections.get(device_id).cloned()
    }

    pub async fn get_by_device_id(&self, device_id: &str) -> Option<OnlineDeviceEntry> {
        self.inner.read().await.connections.get(device_id).cloned()
    }

    pub async fn list_online(&self) -> Vec<OnlineDeviceEntry> {
        self.inner
            .read()
            .await
            .connections
            .values()
            .cloned()
            .collect()
    }

    pub async fn is_device_online(&self, device_id: &str) -> bool {
        self.inner.read().await.connections.contains_key(device_id)
    }

    pub async fn send_to_device(&self, device_id: &str, msg: &str) -> Result<(), String> {
        let entry = self
            .get_by_device_id(device_id)
            .await
            .ok_or_else(|| "device offline".to_string())?;
        match tokio::time::timeout(Duration::from_secs(2), entry.tx.send(msg.to_owned())).await {
            Ok(Ok(())) => Ok(()),
            _ => {
                entry.cancel.cancel();
                Err("device channel unavailable".into())
            }
        }
    }
}

/// Handle a client (desktop) WebSocket connection.
/// Reads registration, then loops: server sends pings, receives pongs and result_chunks.
pub async fn handle_client_ws(
    ws: WebSocket,
    hub: ClientHub,
    web_hub: WebHub,
    store: SqliteStore,
    config: Config,
    register_rate_limiter: Arc<LoginRateLimiter>,
    client_ip: IpAddr,
    pending_dir_requests: super::requests::RequestBroker,
    shutdown: tokio_util::sync::CancellationToken,
) {
    let connected_at = std::time::Instant::now();
    let (mut ws_sender, mut ws_receiver) = ws.split();

    // Wait for register message
    let (token, name, version, device_id, protocol_version) =
        match receive_register(&mut ws_receiver).await {
            Some(t) => t,
            None => {
                warn!("client disconnected before registration");
                return;
            }
        };

    // Rate limit registration attempts per IP
    if !register_rate_limiter.check_and_record(client_ip) {
        warn!(ip = %client_ip, "registration rate limit exceeded");
        let err = serde_json::json!({
            "type": "error",
            "payload": { "code": "ERR_RATE_LIMITED", "message": "too many registration attempts" }
        });
        let _ = crate::ws::send(&mut ws_sender, Message::Text(err.to_string().into())).await;
        let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
        return;
    }

    let lifecycle = hub.lifecycle.lock().await;
    // Claim the token and device ownership in one transaction before publishing
    // the connection or acknowledging registration.
    let client_token = match store
        .register_device(&token, &device_id, &name, &version)
        .await
    {
        Ok(credential) => credential,
        Err(error) => {
            warn!(error = %error, "device registration rejected");
            let reply = serde_json::json!({"type":"error","payload":{"code":"ERR_REGISTRATION","message":"invalid registration credentials"}});
            let _ = crate::ws::send(&mut ws_sender, Message::Text(reply.to_string().into())).await;
            let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
            return;
        }
    };

    // Check if token already registered — kick old connection.
    // Only remove the old connection if it is still the current one; if its cleanup
    // already ran (or it was already superseded), `register` below simply overwrites.
    if let Some(old) = hub.get_by_token(&token).await {
        warn!("duplicate registration, replacing old connection");
        old.cancel.cancel();
        let _ = old.tx.try_send("__kick__".to_string());
        hub.unregister_if_current(&token, &old.connection_id).await;
    }

    let (tx, mut rx) = mpsc::channel::<String>(256);

    let entry = hub.register(&token, &name, &version, &device_id, tx).await;

    if protocol_version < 2 {
        let service = crate::services::sessions::SessionService::new(
            store.clone(),
            hub.clone(),
            web_hub.clone(),
        );
        if let Err(error) = service.reconcile(&device_id, &[], connected_at).await {
            error!(%error,"legacy session cleanup failed");
        }
    }
    // Tell client it's registered
    let registered = serde_json::json!({
        "type": "registered",
        "payload": { "device_id": entry.id, "protocol_version": remote_claude_protocol::PROTOCOL_VERSION }
    });
    if crate::ws::send(&mut ws_sender, Message::Text(registered.to_string().into()))
        .await
        .is_err()
    {
        hub.unregister_if_current(&token, &entry.connection_id)
            .await;
        let _ = store.set_device_online(&device_id, false).await;
        return;
    }

    // Notify web UI that device is online
    let online_msg =
        serde_json::json!({"type":"device_status","payload":{"device_id":entry.id,"online":true}})
            .to_string();
    let _ = web_hub
        .send_to_user(&client_token.user_id, &online_msg)
        .await;

    drop(lifecycle);
    let device_id = entry.id.clone();
    let last_pong = entry.last_pong.clone();
    let heartbeat_interval = Duration::from_secs(config.heartbeat_interval_secs);
    let heartbeat_timeout = Duration::from_secs(config.heartbeat_timeout_secs);

    // Main loop: relay messages from server → client and client → server
    let device_id_fwd = device_id.clone();
    let connection_id_fwd = entry.connection_id.clone();
    let last_pong_fwd = last_pong.clone();
    let web_hub_fwd = web_hub.clone();
    let cancel = entry.cancel.clone();
    let pending_reqs_fwd = pending_dir_requests.clone();
    let auth_token = token.clone();
    let forward_handle = tokio::spawn(async move {
        let mut ping_timer = tokio::time::interval(heartbeat_interval);
        ping_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _=shutdown.cancelled()=>{let _=crate::ws::send(&mut ws_sender, Message::Close(None)).await;break;}
                _=cancel.cancelled()=>{let _=crate::ws::send(&mut ws_sender, Message::Close(None)).await;break;}
                // Periodic heartbeat: check timeout and send ping
                _ = ping_timer.tick() => {
                    if !matches!(store.device_token_valid(&auth_token, &device_id_fwd).await, Ok(true)) {
                        let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
                        break;
                    }
                    let elapsed = last_pong_fwd.read().await.elapsed();
                    if elapsed > heartbeat_timeout {
                        warn!(device_id = %device_id_fwd, elapsed_secs = %elapsed.as_secs(), "heartbeat timeout, marking offline");
                        break;
                    }
                    // Send WebSocket ping; client's tungstenite auto-replies with Pong
                    if crate::ws::send(&mut ws_sender, Message::Ping(vec![].into())).await.is_err() {
                        break;
                    }
                }
                // Messages from web (relayed through server) → client
                Some(msg) = rx.recv() => {
                    if msg == "__kick__" {
                        info!("connection replaced by new registration");
                        let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
                        break;
                    }
                    if crate::ws::send(&mut ws_sender, Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                }
                // Messages from client → server
                msg = ws_receiver.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            if text.len()>1_048_576 { break; }
                            *last_pong_fwd.write().await=Instant::now();
                            let event=match serde_json::from_str::<remote_claude_protocol::DeviceEvent>(&text) {Ok(event)=>event,Err(error)=>{warn!(%error,"invalid device event");break;}};
                            match event {
                                remote_claude_protocol::DeviceEvent::ResultChunk(payload)=>{
                                    let actor=web_hub_fwd.session_registry.get(&payload.session_id).await;
                                    let _delivery=match actor.as_ref() {Some(actor)=>Some(actor.delivery.lock().await),None=>None};
                                    let record=match store.get_session(&payload.session_id).await {Ok(record)=>record,Err(error)=>{error!(%error,"cannot accept output");break;}};
                                    if let Some(record)=record {
                                        if record.device_id!=device_id_fwd { warn!("output from wrong device");break; }
                                        let fresh=if let Some(sequence)=payload.sequence {match store.accept_output(&record.id,&device_id_fwd,sequence,payload.done).await {Ok(fresh)=>fresh,Err(error)=>{error!(%error,"cannot acknowledge output");break;}}}else{!record.closed};
                                        if fresh {
                                            web_hub_fwd.session_registry.record_output(&record.id,&payload.chunk,payload.sequence).await;
                                            web_hub_fwd.session_registry.set_phase(&record.id,remote_claude_protocol::SessionPhase::Running).await;
                                            let _=web_hub_fwd.send_to_user(&record.user_id,&text).await;
                                            if payload.done {
                                                if payload.sequence.is_none() { if let Err(error)=store.close_session(&record.id).await {error!(%error,"cannot persist exit");break;} }
                                                web_hub_fwd.session_registry.unregister(&record.id).await;
                                                let closed=serde_json::json!({"type":"session_closed","payload":{"session_id":record.id}});
                                                let _=web_hub_fwd.send_to_user(&record.user_id,&closed.to_string()).await;
                                            }
                                        }
                                    }
                                    if let Some(sequence)=payload.sequence {
                                        let ack=serde_json::json!({"type":"result_ack","payload":{"session_id":payload.session_id,"sequence":sequence}});
                                        if crate::ws::send(&mut ws_sender, Message::Text(ack.to_string().into())).await.is_err(){break;}
                                    }
                                }
                                remote_claude_protocol::DeviceEvent::SessionSnapshot(payload)=>{
                                    if payload.session_ids.len()>64{break;}
                                    let service=crate::services::sessions::SessionService::new(store.clone(),hub.clone(),web_hub_fwd.clone());
                                    match service.reconcile(&device_id_fwd,&payload.session_ids,connected_at).await {
                                        Ok(allowed)=>{let reply=serde_json::json!({"type":"sync_sessions","payload":{"session_ids":allowed}});if crate::ws::send(&mut ws_sender, Message::Text(reply.to_string().into())).await.is_err(){break;}}
                                        Err(error)=>{error!(%error,"session reconciliation failed");break;}
                                    }
                                }
                                remote_claude_protocol::DeviceEvent::DirectoryList(mut payload)=>{
                                    if let Some(request)=pending_reqs_fwd.complete(&payload.request_id,&device_id_fwd){
                                        if let Some(id)=request.client_request_id{payload.request_id=id;}
                                        let reply=serde_json::json!({"type":"directory_list","payload":payload});
                                        let _=web_hub_fwd.send_to_connection(&request.connection_id,&reply.to_string()).await;
                                    }
                                }
                                remote_claude_protocol::DeviceEvent::StatusUpdate(payload)=>{
                                    if let Err(error)=sqlx::query("UPDATE devices SET busy=? WHERE id=?").bind(payload.busy).bind(&device_id_fwd).execute(&store.pool).await {error!(%error,"cannot persist device status");break;}
                                }
                                remote_claude_protocol::DeviceEvent::Pong(_)=>{},
                                remote_claude_protocol::DeviceEvent::Register(_)=>break,
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {
                            // Client auto-replied to our Ping, update heartbeat
                            *last_pong_fwd.write().await = Instant::now();
                        }
                        Some(Ok(Message::Close(_))) => {
                            info!(device_id = %device_id_fwd, "client disconnected");
                            break;
                        }
                        None => {
                            info!(device_id = %device_id_fwd, "client stream ended");
                            break;
                        }
                        Some(Err(e)) => {
                            error!(device_id = %device_id_fwd, error = %e, "client ws error");
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }

        use std::collections::HashSet;

        // Cleanup on exit. A reconnecting client may have already registered a NEW
        // connection for the same device/token by the time this stale task unwinds.
        // Only take the device offline if THIS connection is still the current one;
        // otherwise the newer connection must be left untouched and the device must
        // stay online.
        let _lifecycle = hub.lifecycle.lock().await;
        match hub.unregister_if_current(&token, &connection_id_fwd).await {
            Some(_) => {
                // We removed our own connection. Double-check nobody re-registered
                // between our unregister and now before pushing the offline state.
                if hub.is_device_online(&device_id_fwd).await {
                    warn!(
                        device_id = %device_id_fwd,
                        connection_id = %connection_id_fwd,
                        "old connection removed but a newer connection is active; skipping offline marking"
                    );
                } else {
                    info!(device_id = %device_id_fwd, connection_id = %connection_id_fwd, "device going offline (last connection closed)");
                    let sessions = web_hub_fwd
                        .session_registry
                        .list_by_device(&device_id_fwd)
                        .await;
                    for session in &sessions {
                        web_hub_fwd
                            .session_registry
                            .set_phase(
                                &session.id,
                                remote_claude_protocol::SessionPhase::Disconnected,
                            )
                            .await;
                        if let Err(error) =
                            store.set_session_state(&session.id, "disconnected").await
                        {
                            error!(%error,"cannot persist session state");
                        }
                    }
                    let notified: HashSet<&str> =
                        sessions.iter().map(|s| s.user_id.as_str()).collect();
                    let status_msg = serde_json::json!({"type":"device_status","payload":{"device_id":device_id_fwd,"online":false}}).to_string();
                    for user_id in notified {
                        let _ = web_hub_fwd.send_to_user(user_id, &status_msg).await;
                    }
                    if let Err(error) = store.set_device_online(&device_id_fwd, false).await {
                        error!(error = %error, "failed to persist device status");
                    }
                }
            }
            None => {
                info!(
                    device_id = %device_id_fwd,
                    connection_id = %connection_id_fwd,
                    "stale connection cleanup skipped; superseded by a newer connection"
                );
            }
        }
    });

    // Wait for forward handle to finish
    let _ = forward_handle.await;
    info!(device_id = %device_id, "client session ended");
}

async fn receive_register(
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
) -> Option<(String, String, String, String, u16)> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let msg = tokio::time::timeout_at(deadline, receiver.next())
            .await
            .ok()??;
        match msg {
            Ok(Message::Text(text)) => {
                if text.len() > 1_048_576 {
                    return None;
                }
                let event =
                    serde_json::from_str::<remote_claude_protocol::DeviceEvent>(&text).ok()?;
                if let remote_claude_protocol::DeviceEvent::Register(payload) = event {
                    let id = payload
                        .device_id
                        .filter(|id| !id.is_empty())
                        .unwrap_or_else(|| Uuid::new_v4().to_string());
                    if payload.token.is_empty()
                        || payload.token.len() > 4096
                        || payload.name.trim().is_empty()
                        || payload.name.len() > 256
                        || payload.version.len() > 128
                        || id.len() > 256
                    {
                        return None;
                    }
                    return Some((
                        payload.token,
                        payload.name,
                        payload.version,
                        id,
                        payload.protocol_version.unwrap_or(1),
                    ));
                }
                return None;
            }
            Ok(Message::Close(_)) | Err(_) => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn test_new_hub_empty() {
        let hub = ClientHub::new();
        assert!(hub.list_online().await.is_empty());
    }

    #[tokio::test]
    async fn test_register_and_lookup() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        let entry = hub.register("token-1", "pc-1", "1.0", "dev-1", tx).await;
        assert_eq!(entry.id, "dev-1");
        assert_eq!(entry.name, "pc-1");
        assert_eq!(entry.version, "1.0");

        let found = hub.get_by_token("token-1").await;
        assert!(found.is_some());
        assert_eq!(found.as_ref().unwrap().id, entry.id);

        let found_by_id = hub.get_by_device_id(&entry.id).await;
        assert!(found_by_id.is_some());
        assert_eq!(found_by_id.unwrap().id, entry.id);
    }

    #[tokio::test]
    async fn test_get_by_token_not_found() {
        let hub = ClientHub::new();
        let found = hub.get_by_token("nonexistent").await;
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_get_by_device_id_not_found() {
        let hub = ClientHub::new();
        let found = hub.get_by_device_id("nonexistent").await;
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_unregister_removes_entry() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        let entry = hub.register("token-2", "pc-2", "1.0", "dev-2", tx).await;
        assert_eq!(hub.list_online().await.len(), 1);

        let removed = hub
            .unregister_if_current("token-2", &entry.connection_id)
            .await;
        assert!(removed.is_some());
        assert_eq!(removed.unwrap().name, "pc-2");

        assert!(hub.list_online().await.is_empty());
        assert!(hub.get_by_token("token-2").await.is_none());
    }

    #[tokio::test]
    async fn test_unregister_nonexistent() {
        let hub = ClientHub::new();
        let removed = hub.unregister_if_current("nonexistent", "whatever").await;
        assert!(removed.is_none());
    }

    #[tokio::test]
    async fn test_list_online_returns_all() {
        let hub = ClientHub::new();
        let (tx1, _rx1) = mpsc::channel(256);
        let (tx2, _rx2) = mpsc::channel(256);
        let (tx3, _rx3) = mpsc::channel(256);

        hub.register("token-a", "pc-a", "1.0", "dev-a", tx1).await;
        hub.register("token-b", "pc-b", "2.0", "dev-b", tx2).await;
        hub.register("token-c", "pc-c", "3.0", "dev-c", tx3).await;

        let list = hub.list_online().await;
        assert_eq!(list.len(), 3);

        let names: std::collections::HashSet<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains("pc-a"));
        assert!(names.contains("pc-b"));
        assert!(names.contains("pc-c"));
    }

    #[tokio::test]
    async fn test_send_to_device_offline() {
        let hub = ClientHub::new();
        let result = hub.send_to_device("unknown-device", "hello").await;
        assert!(result.is_err());
        assert_eq!(result.unwrap_err(), "device offline");
    }

    #[tokio::test]
    async fn test_send_to_device_success() {
        let hub = ClientHub::new();
        let (tx, mut rx) = mpsc::channel(256);

        let entry = hub
            .register("token-send", "pc-send", "1.0", "dev-send", tx)
            .await;

        let result = hub.send_to_device(&entry.id, "test message").await;
        assert!(result.is_ok());

        let received = rx.recv().await;
        assert!(received.is_some());
        assert_eq!(received.unwrap(), "test message");
    }

    #[tokio::test]
    async fn test_is_device_online() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        assert!(!hub.is_device_online("dev-1").await);
        hub.register("token-1", "pc-1", "1.0", "dev-1", tx).await;
        assert!(hub.is_device_online("dev-1").await);
    }

    #[tokio::test]
    async fn test_registration_uses_provided_device_id() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        let entry = hub
            .register("token-1", "pc-1", "1.0", "my-fixed-device-id", tx)
            .await;
        assert_eq!(entry.id, "my-fixed-device-id");
    }

    #[tokio::test]
    async fn test_connection_ids_are_unique() {
        let hub = ClientHub::new();
        let (tx1, _rx1) = mpsc::channel(256);
        let (tx2, _rx2) = mpsc::channel(256);

        let a = hub.register("token-1", "pc-1", "1.0", "dev-1", tx1).await;
        let b = hub.register("token-2", "pc-2", "1.0", "dev-2", tx2).await;

        assert!(!a.connection_id.is_empty());
        assert!(!b.connection_id.is_empty());
        assert_ne!(a.connection_id, b.connection_id);
    }

    /// The reconnect race: old connection A drops (TLS EOF / network / proxy), the
    /// client immediately reconnects as connection B for the same token/device, and
    /// only afterwards does A's delayed cleanup run. A's stale cleanup must NOT evict
    /// B, must NOT mark the device offline, and B must stay reachable for commands.
    #[tokio::test]
    async fn test_stale_cleanup_does_not_affect_new_connection() {
        let hub = ClientHub::new();

        // Connection A registers first.
        let (tx_a, mut rx_a) = mpsc::channel(256);
        let entry_a = hub
            .register("token-race", "pc", "1.0", "dev-race", tx_a)
            .await;

        // Connection B reconnects (same token + device_id) BEFORE A's cleanup runs.
        let (tx_b, mut rx_b) = mpsc::channel(256);
        let entry_b = hub
            .register("token-race", "pc", "1.0", "dev-race", tx_b)
            .await;
        assert_ne!(entry_a.connection_id, entry_b.connection_id);
        assert!(hub.is_device_online("dev-race").await);

        // A's delayed cleanup runs with A's stale connection_id.
        let removed = hub
            .unregister_if_current("token-race", &entry_a.connection_id)
            .await;
        assert!(
            removed.is_none(),
            "stale cleanup must not remove the new connection"
        );

        // B is still online and can receive commands routed by device_id.
        assert!(hub.is_device_online("dev-race").await);
        assert!(hub.get_by_token("token-race").await.is_some());
        assert!(hub.send_to_device("dev-race", "ls -la").await.is_ok());
        assert_eq!(rx_b.recv().await.as_deref(), Some("ls -la"));

        // A's own channel is gone (its sender was dropped when B replaced it).
        assert!(rx_a.try_recv().is_err());
    }

    /// If no newer connection took over, the current connection MUST be able to
    /// unregister itself (e.g. genuine device shutdown) so the device goes offline.
    #[tokio::test]
    async fn test_current_connection_can_unregister() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        let entry = hub
            .register("token-solo", "pc", "1.0", "dev-solo", tx)
            .await;
        assert!(hub.is_device_online("dev-solo").await);

        let removed = hub
            .unregister_if_current("token-solo", &entry.connection_id)
            .await;
        assert!(
            removed.is_some(),
            "the current connection must be able to unregister"
        );
        assert!(!hub.is_device_online("dev-solo").await);
        assert!(hub.get_by_token("token-solo").await.is_none());
    }

    /// Cleanup from an already-superseded connection for a DIFFERENT token/device
    /// must also be a no-op (defensive: stale connection id never matches anything).
    #[tokio::test]
    async fn test_unregister_if_current_wrong_connection_id() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        let entry = hub.register("token-x", "pc", "1.0", "dev-x", tx).await;
        let removed = hub
            .unregister_if_current("token-x", "some-other-connection-id")
            .await;
        assert!(removed.is_none());
        assert!(hub.is_device_online("dev-x").await);
        assert_eq!(
            entry.connection_id,
            hub.get_by_token("token-x").await.unwrap().connection_id
        );
    }

    #[tokio::test]
    async fn test_kick_and_unregister() {
        let hub = ClientHub::new();
        let (tx, _rx) = mpsc::channel(256);

        hub.register("token-kick", "pc", "1.0", "dev-kick", tx)
            .await;
        assert!(hub.is_device_online("dev-kick").await);

        let token = hub.kick_and_unregister("dev-kick").await;
        assert_eq!(token.as_deref(), Some("token-kick"));
        assert!(!hub.is_device_online("dev-kick").await);
        assert!(hub.get_by_token("token-kick").await.is_none());
    }
}
