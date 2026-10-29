use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

use crate::ws::AppState;

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: String,
    pub username: String,
    pub role: String,
}

#[derive(Debug, Serialize)]
struct AuthError {
    code: String,
    message: String,
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        (StatusCode::UNAUTHORIZED, Json(self)).into_response()
    }
}

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token_str = extract_token(&parts.headers).ok_or_else(|| {
            AuthError {
                code: "ERR_MISSING_TOKEN".into(),
                message: "missing authentication token".into(),
            }
            .into_response()
        })?;

        let claims =
            super::service::AuthService::authenticate(&token_str, &state.config, &state.store)
                .await
                .map_err(IntoResponse::into_response)?;

        Ok(AuthUser {
            user_id: claims.sub,
            username: claims.username,
            role: claims.role,
        })
    }
}

pub fn extract_token(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned)
        .or_else(|| {
            axum_extra::extract::CookieJar::from_headers(headers)
                .get("token")
                .map(|cookie| cookie.value().to_owned())
        })
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.role == "Admin"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_admin_returns_true_when_role_is_admin() {
        let user = AuthUser {
            user_id: "1".into(),
            username: "admin".into(),
            role: "Admin".into(),
        };
        assert!(user.is_admin());
    }

    #[test]
    fn test_is_admin_returns_false_when_role_is_user() {
        let user = AuthUser {
            user_id: "2".into(),
            username: "user".into(),
            role: "User".into(),
        };
        assert!(!user.is_admin());
    }

    #[test]
    fn test_is_admin_returns_false_when_role_is_empty() {
        let user = AuthUser {
            user_id: "3".into(),
            username: "guest".into(),
            role: "".into(),
        };
        assert!(!user.is_admin());
    }
}
