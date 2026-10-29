use axum::{
    extract::Path,
    routing::{delete, post},
    Json, Router,
};

use std::sync::Arc;
use uuid::Uuid;

use crate::auth::extractor::AuthUser;
use crate::error::AppError;
use crate::ws::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", post(generate_token).get(list_tokens))
        .route("/{token}", delete(revoke_token))
}

pub use remote_claude_protocol::TokenResponse;

/// Create a registration token bound to the authenticated user.
async fn generate_token(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
) -> Result<Json<TokenResponse>, AppError> {
    let token = Uuid::new_v4().to_string();

    let state = &state;
    state
        .store
        .create_client_token(&token, &user.user_id)
        .await
        .map_err(AppError::from)?;

    Ok(Json(TokenResponse {
        token,
        created_at: chrono::Utc::now().timestamp(),
    }))
}

/// List registration tokens owned by the authenticated user.
async fn list_tokens(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
) -> Result<Json<Vec<TokenResponse>>, AppError> {
    let state = &state;
    let tokens = state.store.list_client_tokens(&user.user_id).await?;
    Ok(Json(
        tokens
            .into_iter()
            .map(|t| TokenResponse {
                token: t.token,
                created_at: t.created_at,
            })
            .collect(),
    ))
}

/// Revoke a registration token owned by the authenticated user.
async fn revoke_token(
    state: axum::extract::State<Arc<AppState>>,
    user: AuthUser,
    Path(token): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let state = &state;
    state
        .store
        .delete_client_token(&token, &user.user_id)
        .await
        .map_err(AppError::from)?;

    Ok(Json(serde_json::json!({ "message": "token revoked" })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_token_response_serialization() {
        let resp = TokenResponse {
            token: "abc-123".into(),
            created_at: 1700000000,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["token"], "abc-123");
        assert_eq!(json["created_at"], 1700000000);
    }
}
