use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use tokio::sync::{mpsc, RwLock};

use tracing::{error, info, warn};
use uuid::Uuid;

use crate::config::Config;
use crate::store::SqliteStore;

use super::client_hub::ClientHub;
use super::session::SessionRegistry;

/// Represents a connected web UI client with an authenticated user.
pub struct WebSession {
    pub user_id: String,
    pub tx: mpsc::Sender<String>,
}

/// Manages all web UI WebSocket connections.
#[derive(Clone)]
pub struct WebHub {
    pub sessions: Arc<RwLock<HashMap<String, WebSession>>>,
    pub session_registry: SessionRegistry,
}

impl WebHub {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            session_registry: SessionRegistry::new(),
        }
    }

    pub async fn register(
        &self,
        user_id: String,
        _username: String,
    ) -> (String, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel(256);
        let connection_id = Uuid::new_v4().to_string();
        self.sessions
            .write()
            .await
            .insert(connection_id.clone(), WebSession { user_id, tx });
        (connection_id, rx)
    }

    pub async fn unregister(&self, connection_id: &str) {
        self.sessions.write().await.remove(connection_id);
    }

    pub async fn send_to_connection(&self, connection_id: &str, msg: &str) -> Result<(), String> {
        let tx = self
            .sessions
            .read()
            .await
            .get(connection_id)
            .map(|s| s.tx.clone())
            .ok_or("connection closed")?;
        // This may be called by the task consuming this same queue. Never wait
        // for capacity here: a slow consumer is disconnected instead of deadlocking.
        tx.try_send(msg.to_owned())
            .map_err(|_| "web output queue full or closed".into())
    }

    pub async fn send_to_user(&self, user_id: &str, msg: &str) -> Result<(), String> {
        let targets: Vec<_> = self
            .sessions
            .read()
            .await
            .iter()
            .filter(|(_, s)| s.user_id == user_id)
            .map(|(id, s)| (id.clone(), s.tx.clone()))
            .collect();
        for (id, tx) in targets {
            if tx.try_send(msg.to_owned()).is_err() {
                self.unregister(&id).await;
            }
        }
        Ok(())
    }

    pub async fn disconnect_user(&self, user_id: &str) {
        self.sessions
            .write()
            .await
            .retain(|_, s| s.user_id != user_id);
    }
}

/// Handle a web UI WebSocket connection.
pub async fn handle_web_ws(
    ws: WebSocket,
    hub: WebHub,
    client_hub: ClientHub,
    store: SqliteStore,
    config: Config,
    pending_dir_requests: super::requests::RequestBroker,
    shutdown: tokio_util::sync::CancellationToken,
) {
    let (mut ws_sender, mut ws_receiver) = ws.split();

    let claims = match receive_auth(&mut ws_receiver, &config, &store).await {
        Some(auth) => auth,
        None => {
            let error = serde_json::json!({"type":"error","payload":{"code":"ERR_UNAUTHORIZED","message":"authentication failed"}});
            let _ = crate::ws::send(&mut ws_sender, Message::Text(error.to_string().into())).await;
            let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
            warn!("web ws disconnected before auth");
            return;
        }
    };

    let user_id = claims.sub.clone();
    let username = claims.username.clone();
    info!(user_id = %user_id, username = %username, "web UI connected");

    let (connection_id, rx) = hub.register(user_id.clone(), username.clone()).await;
    let ack = serde_json::json!({"type":"auth_ok","payload":{"connection_id":connection_id,"protocol_version":2}});
    if crate::ws::send(&mut ws_sender, Message::Text(ack.to_string().into()))
        .await
        .is_err()
    {
        hub.unregister(&connection_id).await;
        return;
    }
    let mut rx = rx;

    let hub_clone = hub.clone();
    let client_hub_clone = client_hub.clone();
    let store_clone = store.clone();
    let user_id_clone = user_id.clone();
    let pending_reqs_clone = pending_dir_requests.clone();

    let connection_id_clone = connection_id.clone();
    let recv_handle = tokio::spawn(async move {
        let mut validation = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                _=shutdown.cancelled()=>{let _=crate::ws::send(&mut ws_sender, Message::Close(None)).await;break;}
                _ = validation.tick() => {
                    if crate::auth::service::AuthService::validate(&claims, &config, &store_clone).await.is_err() {
                        let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
                        break;
                    }
                }
                next = rx.recv() => {
                    let Some(msg) = next else { let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await; break; };
                    if crate::ws::send(&mut ws_sender, Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                }
                msg = ws_receiver.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            if text.len() > 1_048_576 {
                                warn!("web ws message too large ({} bytes)", text.len());
                                let _ = crate::ws::send(&mut ws_sender, Message::Text(
                                    serde_json::json!({"type":"error","payload":{"code":"ERR_MSG_TOO_LARGE","message":"message too large"}}).to_string().into()
                                )).await;
                                continue;
                            }
                            if crate::auth::service::AuthService::validate(&claims, &config, &store_clone).await.is_err() {
                                let _ = crate::ws::send(&mut ws_sender, Message::Close(None)).await;
                                break;
                            }
                            if let Err(e) = handle_web_message(
                                &text, &user_id_clone, &connection_id_clone, &hub_clone, &client_hub_clone, &store_clone, &pending_reqs_clone
                            ).await {
                                let request_id=serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v|v["payload"]["request_id"].as_str().map(str::to_owned));
                                let reply = serde_json::json!({"type":"error","payload":{"code":"ERR_REQUEST","message":e,"request_id":request_id}});
                                let _ = crate::ws::send(&mut ws_sender, Message::Text(reply.to_string().into())).await;
                            }
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Err(e)) => {
                            error!(error = %e, "web ws error");
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    recv_handle.await.ok();

    // Sessions persist across disconnects; PTY keeps running
    pending_dir_requests.remove_connection(&connection_id);
    hub.unregister(&connection_id).await;
    info!(user_id = %user_id, "web UI disconnected");
}

async fn receive_auth(
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
    config: &Config,
    store: &SqliteStore,
) -> Option<crate::auth::jwt::Claims> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let msg = tokio::time::timeout_at(deadline, receiver.next())
            .await
            .ok()??;
        match msg {
            Ok(Message::Text(text)) => {
                if text.len() > 1_048_576 {
                    warn!("web ws auth message too large ({} bytes)", text.len());
                    return None;
                }
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                    if parsed.get("type").and_then(|t| t.as_str()) == Some("auth") {
                        let payload = parsed.get("payload")?;
                        let token = payload.get("token")?.as_str()?;
                        match crate::auth::service::AuthService::authenticate(token, config, store)
                            .await
                        {
                            Ok(claims) => return Some(claims),
                            Err(e) => {
                                warn!(error = %e, "web ws auth failed");
                                return None;
                            }
                        }
                    }
                }
            }
            Ok(Message::Close(_)) | Err(_) => return None,
            _ => {}
        }
    }
}

async fn handle_web_message(
    text: &str,
    user_id: &str,
    connection_id: &str,
    hub: &WebHub,
    client_hub: &ClientHub,
    store: &SqliteStore,
    pending_reqs: &super::requests::RequestBroker,
) -> Result<(), String> {
    use remote_claude_protocol::WebRequest;
    let request: WebRequest =
        serde_json::from_str(text).map_err(|e| format!("invalid message: {e}"))?;
    let service = crate::services::sessions::SessionService::new(
        store.clone(),
        client_hub.clone(),
        hub.clone(),
    );
    match request {
        WebRequest::AttachSession(payload) => {
            let session = service
                .owned(user_id, &payload.session_id)
                .await
                .map_err(|e| e.to_string())?;
            let _delivery = session.delivery.lock().await;
            if let Some(history) = hub.session_registry.get_history(&session.id).await {
                {
                    let replay = serde_json::json!({"type":"result_chunk","payload":{"session_id":session.id,"chunk":history,"done":false,"replay":true,"sequence":hub.session_registry.history_sequence(&session.id).await}});
                    hub.send_to_connection(connection_id, &replay.to_string())
                        .await?;
                }
            }
            let reply = serde_json::json!({"type":"session_attached","payload":{"session_id":session.id,"state":session.phase}});
            hub.send_to_connection(connection_id, &reply.to_string())
                .await?;
        }
        WebRequest::CreateSession(payload) => {
            service
                .create_for_connection(user_id, payload, Some(connection_id))
                .await
                .map_err(|e| e.to_string())?;
        }
        WebRequest::CloseSession(payload) => {
            service
                .close(user_id, &payload.session_id)
                .await
                .map_err(|e| e.to_string())?;
        }
        WebRequest::TerminalInput(payload) => {
            let session = service
                .owned(user_id, &payload.session_id)
                .await
                .map_err(|e| e.to_string())?;
            let message = serde_json::json!({"type":"terminal_input","payload":{"session_id":session.id,"data":payload.data,"cwd":session.cwd,"program":session.program}});
            client_hub
                .send_to_device(&session.device_id, &message.to_string())
                .await?;
        }
        WebRequest::TerminalResize(payload) => {
            let session = service
                .owned(user_id, &payload.session_id)
                .await
                .map_err(|e| e.to_string())?;
            if payload.cols == 0 || payload.rows == 0 {
                return Err("invalid terminal size".into());
            }
            client_hub.send_to_device(&session.device_id, text).await?;
        }
        WebRequest::Command(payload) => {
            let session = service
                .owned(user_id, &payload.session_id)
                .await
                .map_err(|e| e.to_string())?;
            client_hub.send_to_device(&session.device_id, text).await?;
        }
        WebRequest::ListDirectory(payload) => {
            if !store
                .device_belongs_to_user(&payload.device_id, user_id)
                .await
                .map_err(|e| e.to_string())?
            {
                return Err("not your device".into());
            }
            let id = Uuid::new_v4().to_string();
            pending_reqs.insert(
                id.clone(),
                connection_id.into(),
                payload.device_id.clone(),
                payload.request_id,
            )?;
            let message = serde_json::json!({"type":"list_directory","payload":{"path":payload.path,"request_id":id}});
            if let Err(error) = client_hub
                .send_to_device(&payload.device_id, &message.to_string())
                .await
            {
                pending_reqs.remove(&id);
                return Err(error);
            }
        }
        WebRequest::Auth(_) => return Err("already authenticated".into()),
    }
    Ok(())
}
