use crate::{
    error::AppError,
    models::Session,
    store::SqliteStore,
    ws::{client_hub::ClientHub, session::SessionActor, web_hub::WebHub},
};
use remote_claude_protocol::{CreateSessionPayload, SessionPhase};

#[derive(Clone)]
pub struct SessionService {
    store: SqliteStore,
    devices: ClientHub,
    web: WebHub,
}

impl SessionService {
    pub fn new(store: SqliteStore, devices: ClientHub, web: WebHub) -> Self {
        Self {
            store,
            devices,
            web,
        }
    }

    fn actor(session: &Session, phase: SessionPhase) -> SessionActor {
        SessionActor {
            id: session.id.clone(),
            device_id: session.device_id.clone(),
            user_id: session.user_id.clone(),
            cwd: session.cwd.clone(),
            program: session.program.clone(),
            phase,
            created: std::time::Instant::now(),
            delivery: std::sync::Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub async fn restore(&self) -> Result<(), AppError> {
        for session in self
            .store
            .list_all_sessions()
            .await?
            .into_iter()
            .filter(|s| !s.closed)
        {
            self.web
                .session_registry
                .register(Self::actor(&session, SessionPhase::Disconnected))
                .await;
            self.store
                .set_session_state(&session.id, "disconnected")
                .await?;
        }
        sqlx::query("UPDATE devices SET online=0")
            .execute(&self.store.pool)
            .await
            .map_err(crate::store::StoreError::from)?;
        Ok(())
    }

    pub async fn create(
        &self,
        user_id: &str,
        request: CreateSessionPayload,
    ) -> Result<SessionActor, AppError> {
        self.create_for_connection(user_id, request, None).await
    }

    pub async fn create_for_connection(
        &self,
        user_id: &str,
        request: CreateSessionPayload,
        connection: Option<&str>,
    ) -> Result<SessionActor, AppError> {
        if !self
            .store
            .device_belongs_to_user(&request.device_id, user_id)
            .await?
        {
            return Err(AppError::Forbidden("not your device".into()));
        }
        if !self.devices.is_device_online(&request.device_id).await {
            return Err(AppError::Conflict("device offline".into()));
        }
        let actor = SessionActor::new(request.device_id.clone(), user_id.into());
        let mut session = Session::new(
            actor.id,
            request.device_id.clone(),
            user_id.into(),
            request.cwd.clone(),
        );
        session.program = request.program.clone();
        let (session, created) = self
            .store
            .create_session_once(session, request.request_id.as_deref())
            .await?;
        let actor = if let Some(actor) = self.web.session_registry.get(&session.id).await {
            actor
        } else {
            let actor = Self::actor(&session, SessionPhase::Starting);
            self.web.session_registry.register(actor.clone()).await;
            actor
        };
        // The browser must learn the session ID before a short-lived process
        // can emit output or exit. Enqueue acknowledgement before starting it.
        if let Some(connection) = connection {
            let reply = serde_json::json!({"type":"session_created","payload":{"session_id":actor.id,"device_id":actor.device_id,"cwd":actor.cwd,"program":actor.program,"request_id":request.request_id}});
            if let Err(error) = self
                .web
                .send_to_connection(connection, &reply.to_string())
                .await
            {
                if created {
                    self.store.close_session(&actor.id).await?;
                    self.web.session_registry.unregister(&actor.id).await;
                }
                return Err(AppError::Conflict(error));
            }
        }
        if created {
            let start = serde_json::json!({"type":"terminal_input","payload":{"session_id":actor.id,"data":"","cwd":actor.cwd,"program":actor.program}});
            if let Err(error) = self
                .devices
                .send_to_device(&actor.device_id, &start.to_string())
                .await
            {
                self.store.close_session(&actor.id).await?;
                self.web.session_registry.unregister(&actor.id).await;
                let closed =
                    serde_json::json!({"type":"session_closed","payload":{"session_id":actor.id}});
                let _ = self.web.send_to_user(user_id, &closed.to_string()).await;
                return Err(AppError::Conflict(error));
            }
        }
        Ok(actor)
    }

    pub async fn owned(&self, user_id: &str, id: &str) -> Result<SessionActor, AppError> {
        let actor = self
            .web
            .session_registry
            .get(id)
            .await
            .ok_or_else(|| AppError::NotFound("session not found".into()))?;
        if actor.user_id != user_id {
            return Err(AppError::Forbidden("not your session".into()));
        }
        Ok(actor)
    }

    pub async fn close(&self, user_id: &str, id: &str) -> Result<(), AppError> {
        let record = self
            .store
            .get_session(id)
            .await?
            .ok_or_else(|| AppError::NotFound("session not found".into()))?;
        if record.user_id != user_id {
            return Err(AppError::Forbidden("not your session".into()));
        }
        if !record.closed {
            self.store.close_session(id).await?;
        }
        self.web.session_registry.unregister(id).await;
        let message =
            serde_json::json!({"type":"session_closed","payload":{"session_id":id}}).to_string();
        if let Err(error) = self
            .devices
            .send_to_device(&record.device_id, &message)
            .await
        {
            tracing::debug!(%error, "device will reconcile closed session on reconnect");
        }
        self.web
            .send_to_user(user_id, &message)
            .await
            .map_err(AppError::Conflict)?;
        Ok(())
    }

    pub async fn remove_device(&self, id: &str, owner: Option<&str>) -> Result<(), AppError> {
        let _transition = self.devices.lifecycle.lock().await;
        let sessions = self.web.session_registry.list_by_device(id).await;
        self.store.remove_device(id, owner).await?;
        for session in sessions {
            self.web.session_registry.unregister(&session.id).await;
            let event =
                serde_json::json!({"type":"session_closed","payload":{"session_id":session.id}})
                    .to_string();
            let _ = self.devices.send_to_device(id, &event).await;
            let _ = self.web.send_to_user(&session.user_id, &event).await;
        }
        self.devices.kick_and_unregister(id).await;
        Ok(())
    }

    pub async fn reconcile(
        &self,
        device_id: &str,
        active: &[String],
        connected_at: std::time::Instant,
    ) -> Result<Vec<String>, AppError> {
        let records = self.web.session_registry.list_by_device(device_id).await;
        let mut allowed = Vec::new();
        for session in records {
            if !active.contains(&session.id)
                && session.phase == SessionPhase::Starting
                && session.created >= connected_at
            {
                allowed.push(session.id.clone());
                continue;
            }
            if active.contains(&session.id) {
                allowed.push(session.id.clone());
                self.web
                    .session_registry
                    .set_phase(&session.id, SessionPhase::Running)
                    .await;
                self.store.set_session_state(&session.id, "running").await?;
            } else {
                self.close(&session.user_id, &session.id).await?;
            }
        }
        Ok(allowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Device;
    #[tokio::test]
    async fn removing_a_device_revokes_credentials_and_closes_its_sessions() {
        let state = crate::test_support::state().await;
        state
            .store
            .create_client_token("device-token", "admin")
            .await
            .unwrap();
        state
            .store
            .register_device("device-token", "d", "Desk", "test")
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        state
            .client_hub
            .register("device-token", "Desk", "test", "d", tx)
            .await;
        let service = state.session_service();
        let actor = service
            .create(
                "admin",
                CreateSessionPayload {
                    device_id: "d".into(),
                    cwd: None,
                    program: None,
                    request_id: None,
                },
            )
            .await
            .unwrap();
        rx.recv().await.unwrap();
        assert!(service.remove_device("d", Some("other")).await.is_err());
        assert!(state.client_hub.is_device_online("d").await);
        service.remove_device("d", Some("admin")).await.unwrap();
        assert!(!state.client_hub.is_device_online("d").await);
        assert!(
            state
                .store
                .get_session(&actor.id)
                .await
                .unwrap()
                .unwrap()
                .closed
        );
        assert!(state
            .web_hub
            .session_registry
            .get(&actor.id)
            .await
            .is_none());
        assert!(state
            .store
            .register_device("device-token", "d", "Desk", "test")
            .await
            .is_err());
    }
    #[tokio::test]
    async fn creation_is_idempotent_and_close_checks_ownership_even_after_exit() {
        let state = crate::test_support::state().await;
        state
            .store
            .upsert_device(Device::new(
                "d".into(),
                "Desk".into(),
                "test".into(),
                "alice".into(),
            ))
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        state
            .client_hub
            .register("fixture-token", "Desk", "test", "d", tx)
            .await;
        let service = state.session_service();
        let request = CreateSessionPayload {
            device_id: "d".into(),
            cwd: Some("/workspace".into()),
            program: Some("bash".into()),
            request_id: Some("same-request".into()),
        };
        let first = service.create("alice", request.clone()).await.unwrap();
        let second = service.create("alice", request).await.unwrap();
        assert_eq!(first.id, second.id);
        assert!(rx.recv().await.unwrap().contains("terminal_input"));
        assert!(
            rx.try_recv().is_err(),
            "idempotent retry must not spawn another process"
        );
        assert!(matches!(
            service.close("other", &first.id).await,
            Err(AppError::Forbidden(_))
        ));
        service.close("alice", &first.id).await.unwrap();
        service.close("alice", &first.id).await.unwrap();
        assert!(matches!(
            service.close("other", &first.id).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(service
            .create(
                "alice",
                CreateSessionPayload {
                    device_id: "d".into(),
                    cwd: None,
                    program: None,
                    request_id: Some("same-request".into())
                }
            )
            .await
            .is_err());
    }
    #[tokio::test]
    async fn restart_reconciliation_preserves_reported_sessions_and_closes_missing_ones() {
        let state = crate::test_support::state().await;
        for id in ["survivor", "missing"] {
            state
                .store
                .create_session(Session::new(id.into(), "d".into(), "alice".into(), None))
                .await
                .unwrap();
        }
        let service = state.session_service();
        service.restore().await.unwrap();
        assert_eq!(
            service.owned("alice", "survivor").await.unwrap().phase,
            SessionPhase::Disconnected
        );
        let allowed = service
            .reconcile("d", &["survivor".into()], std::time::Instant::now())
            .await
            .unwrap();
        assert_eq!(allowed, vec!["survivor"]);
        assert!(
            state
                .store
                .get_session("missing")
                .await
                .unwrap()
                .unwrap()
                .closed
        );
        assert!(
            !state
                .store
                .get_session("survivor")
                .await
                .unwrap()
                .unwrap()
                .closed
        );
    }
    #[tokio::test]
    async fn output_ack_and_exit_are_atomic_and_duplicates_do_not_reopen_sessions() {
        let state = crate::test_support::state().await;
        state
            .store
            .create_session(Session::new("s".into(), "d".into(), "alice".into(), None))
            .await
            .unwrap();
        assert!(!state
            .store
            .accept_output("s", "wrong-device", 1, false)
            .await
            .unwrap());
        assert!(state.store.accept_output("s", "d", 1, false).await.unwrap());
        assert!(!state.store.accept_output("s", "d", 1, false).await.unwrap());
        assert!(state.store.accept_output("s", "d", 2, true).await.unwrap());
        assert!(!state.store.accept_output("s", "d", 2, true).await.unwrap());
        assert!(!state.store.accept_output("s", "d", 3, false).await.unwrap());
        assert!(state.store.get_session("s").await.unwrap().unwrap().closed);
    }
}
