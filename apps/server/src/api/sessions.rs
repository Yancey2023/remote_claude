use axum::{
    routing::{get, post},
    Json, Router,
};

use std::sync::Arc;

use crate::auth::extractor::AuthUser;
use crate::error::AppError;
use crate::ws::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", post(create_session).get(list_sessions))
        .route("/{id}", get(get_session).delete(close_session))
}

pub use remote_claude_protocol::{
    CreateSessionPayload as CreateSessionRequest, SessionResponse as CreateSessionResponse,
};

pub use remote_claude_protocol::SessionInfo;

async fn create_session(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
    Json(req): Json<CreateSessionRequest>,
) -> Result<Json<CreateSessionResponse>, AppError> {
    let actor = state.session_service().create(&user.user_id, req).await?;
    Ok(Json(CreateSessionResponse {
        session_id: actor.id,
        ws_url: "/ws/web".into(),
    }))
}

async fn list_sessions(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
) -> Result<Json<Vec<SessionInfo>>, AppError> {
    let state = &state;
    let sessions = state.store.list_sessions(&user.user_id).await?;

    Ok(Json(
        sessions
            .into_iter()
            .map(|s| SessionInfo {
                id: s.id,
                device_id: s.device_id,
                device_name: s.device_name,
                user_id: s.user_id,
                created_at: s.created_at,
                cwd: s.cwd,
            })
            .collect(),
    ))
}

async fn get_session(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<SessionInfo>, AppError> {
    let state = &state;
    let s = state
        .store
        .get_session(&id)
        .await?
        .ok_or(AppError::NotFound("session not found".into()))?;

    if s.user_id != user.user_id {
        return Err(AppError::Forbidden("not your session".into()));
    }

    Ok(Json(SessionInfo {
        id: s.id,
        device_id: s.device_id,
        device_name: s.device_name,
        user_id: s.user_id,
        created_at: s.created_at,
        cwd: s.cwd,
    }))
}

async fn close_session(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    state.session_service().close(&user.user_id, &id).await?;
    Ok(Json(serde_json::json!({"message":"session closed"})))
}
