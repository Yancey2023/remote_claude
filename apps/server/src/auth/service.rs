use crate::{
    auth::jwt::{verify_token, Claims},
    config::Config,
    error::AppError,
    store::SqliteStore,
};

/// One policy for HTTP, WebSocket handshakes, and existing connections.
pub struct AuthService;

impl AuthService {
    pub async fn authenticate(
        token: &str,
        config: &Config,
        store: &SqliteStore,
    ) -> Result<Claims, AppError> {
        let claims = verify_token(token, &config.jwt_secret)
            .map_err(|_| AppError::Unauthorized("invalid or expired token".into()))?;
        Self::validate(&claims, config, store).await?;
        Ok(claims)
    }

    pub async fn validate(
        claims: &Claims,
        config: &Config,
        store: &SqliteStore,
    ) -> Result<(), AppError> {
        if claims.exp <= chrono::Utc::now().timestamp() as usize {
            return Err(AppError::Unauthorized("token expired".into()));
        }
        if claims.sub == "admin" {
            if claims.username != config.admin_user
                || claims.role != "Admin"
                || claims.token_version != 0
            {
                return Err(AppError::Unauthorized(
                    "administrator credentials changed".into(),
                ));
            }
            return Ok(());
        }
        let user = store
            .get_user(&claims.sub)
            .await?
            .ok_or_else(|| AppError::Unauthorized("user no longer exists".into()))?;
        if !user.enabled {
            return Err(AppError::Forbidden("account disabled".into()));
        }
        if user.token_version != claims.token_version || user.role.as_str() != claims.role {
            return Err(AppError::Unauthorized(
                "credentials or permissions changed".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        auth::jwt::create_token,
        models::{User, UserRole},
    };

    #[tokio::test]
    async fn disabling_or_changing_password_invalidates_existing_claims() {
        let state = crate::test_support::state().await;
        let user = User::new(
            "u".into(),
            "alice".into(),
            "test-hash".into(),
            UserRole::User,
        );
        state.store.create_user(user.clone()).await.unwrap();
        let token = create_token(
            "u",
            "alice",
            &UserRole::User,
            &state.config.jwt_secret,
            1,
            0,
        )
        .unwrap();
        let claims = AuthService::authenticate(&token, &state.config, &state.store)
            .await
            .unwrap();
        state.store.increment_token_version("u").await.unwrap();
        assert!(AuthService::validate(&claims, &state.config, &state.store)
            .await
            .is_err());
        let mut disabled = user;
        disabled.enabled = false;
        state.store.update_user(disabled).await.unwrap();
        assert!(matches!(
            AuthService::authenticate(&token, &state.config, &state.store).await,
            Err(AppError::Forbidden(_))
        ));
    }
}
