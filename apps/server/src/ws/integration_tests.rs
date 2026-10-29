use crate::{
    auth::jwt::create_token,
    models::{User, UserRole},
    ws::AppState,
};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn open(url: &str, token: &str) -> Socket {
    let (mut socket, _) = connect_async(url).await.unwrap();
    socket
        .send(Message::Text(
            json!({"type":"auth","payload":{"token":token}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(receive(&mut socket).await["type"], "auth_ok");
    socket
}

async fn receive(socket: &mut Socket) -> Value {
    loop {
        let next = tokio::time::timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = next {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

async fn server() -> (Arc<AppState>, String, tokio::task::JoinHandle<()>) {
    let state = crate::test_support::state().await;
    state
        .store
        .create_user(User::new(
            "alice".into(),
            "alice".into(),
            "test-hash".into(),
            UserRole::User,
        ))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws/web", listener.local_addr().unwrap());
    let app = crate::api::router()
        .route("/ws/{*path}", get(crate::ws_upgrade))
        .with_state(state.clone());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (state, url, task)
}

#[tokio::test]
async fn two_tabs_are_isolated_and_old_disconnect_cannot_remove_new_connection() {
    let (state, url, task) = server().await;
    let token = create_token(
        "alice",
        "alice",
        &UserRole::User,
        &state.config.jwt_secret,
        1,
        0,
    )
    .unwrap();
    let mut first = open(&url, &token).await;
    let mut second = open(&url, &token).await;
    assert_eq!(state.web_hub.sessions.read().await.len(), 2);
    first.close(None).await.unwrap();
    // A command/reply after closing the older connection must still reach tab 2.
    second
        .send(Message::Text(
            json!({"type":"create_session","payload":{"device_id":"missing"}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(receive(&mut second).await["type"], "error");
    second.close(None).await.unwrap();
    task.abort();
}

#[tokio::test]
async fn changed_password_is_enforced_on_existing_websocket_commands() {
    let (state, url, task) = server().await;
    let token = create_token(
        "alice",
        "alice",
        &UserRole::User,
        &state.config.jwt_secret,
        1,
        0,
    )
    .unwrap();
    let mut socket = open(&url, &token).await;
    state.store.increment_token_version("alice").await.unwrap();
    socket
        .send(Message::Text(
            json!({"type":"list_directory","payload":{"device_id":"missing"}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let next = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap();
    assert!(matches!(
        next,
        None | Some(Ok(Message::Close(_))) | Some(Err(_))
    ));
    task.abort();
}
