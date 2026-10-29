use super::{StoreError, StoreResult};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use sqlx::Row;
use std::path::Path;
use std::str::FromStr;
use tracing::info;

use crate::models::{ClientToken, Device, Session, User, UserRole};

#[derive(Clone)]
pub struct SqliteStore {
    pub pool: SqlitePool,
}

impl SqliteStore {
    pub async fn new(database_url: &str) -> StoreResult<Self> {
        let connect_options = SqliteConnectOptions::from_str(database_url)?
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(std::time::Duration::from_secs(5));

        Self::ensure_parent_dir(&connect_options)?;

        let pool = SqlitePoolOptions::new()
            .max_connections(10)
            .connect_with(connect_options)
            .await?;

        let store = Self { pool };
        store.migrate().await?;
        info!("SQLite store initialized: {}", database_url);
        Ok(store)
    }

    fn ensure_parent_dir(options: &SqliteConnectOptions) -> Result<(), sqlx::Error> {
        let filename = options.get_filename();
        if filename == Path::new(":memory:") {
            return Ok(());
        }

        if let Some(parent) = filename.parent() {
            if parent.as_os_str().is_empty() {
                return Ok(());
            }
            std::fs::create_dir_all(parent).map_err(|e| sqlx::Error::Configuration(Box::new(e)))?;
        }

        Ok(())
    }

    async fn migrate(&self) -> StoreResult<()> {
        // Baseline databases created before versioned migrations. Inspect each
        // legacy column instead of swallowing arbitrary ALTER TABLE errors.
        let mut transaction = self.pool.begin().await?;
        for (table, column, alter) in [
            (
                "users",
                "token_version",
                "ALTER TABLE users ADD COLUMN token_version INTEGER NOT NULL DEFAULT 0",
            ),
            (
                "devices",
                "user_id",
                "ALTER TABLE devices ADD COLUMN user_id TEXT NOT NULL DEFAULT ''",
            ),
            (
                "sessions",
                "cwd",
                "ALTER TABLE sessions ADD COLUMN cwd TEXT",
            ),
            (
                "client_tokens",
                "device_id",
                "ALTER TABLE client_tokens ADD COLUMN device_id TEXT",
            ),
        ] {
            let columns = sqlx::query("SELECT name FROM pragma_table_info(?)")
                .bind(table)
                .fetch_all(&mut *transaction)
                .await?;
            if !columns.is_empty()
                && !columns
                    .iter()
                    .any(|row| row.get::<String, _>("name") == column)
            {
                sqlx::query(alter).execute(&mut *transaction).await?;
            }
        }
        transaction.commit().await?;
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    // ── Users ──

    pub async fn create_user(&self, user: User) -> StoreResult<()> {
        let role_str = user.role.as_str().to_string();
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role, enabled, created_at, token_version) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&user.id)
        .bind(&user.username)
        .bind(&user.password_hash)
        .bind(&role_str)
        .bind(user.enabled as i32)
        .bind(user.created_at)
        .bind(user.token_version)
        .execute(&self.pool)
        .await
        .map_err(|error| if error.as_database_error().is_some_and(|e| e.is_unique_violation()) { StoreError::Conflict("username already exists") } else { StoreError::Database(error) })?;
        Ok(())
    }

    pub async fn get_user(&self, id: &str) -> StoreResult<Option<User>> {
        Ok(sqlx::query("SELECT id, username, password_hash, role, enabled, created_at, token_version FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?.map(row_to_user))
    }

    pub async fn get_user_by_username(&self, username: &str) -> StoreResult<Option<User>> {
        Ok(sqlx::query("SELECT id, username, password_hash, role, enabled, created_at, token_version FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?.map(row_to_user))
    }

    pub async fn list_users(&self) -> StoreResult<Vec<User>> {
        Ok(sqlx::query("SELECT id, username, password_hash, role, enabled, created_at, token_version FROM users ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?.into_iter().map(row_to_user).collect())
    }

    #[cfg(test)]
    pub async fn update_user(&self, user: User) -> StoreResult<()> {
        let role_str = user.role.as_str().to_string();
        let affected = sqlx::query(
            "UPDATE users SET username = ?, password_hash = ?, role = ?, enabled = ?, token_version = ? WHERE id = ?",
        )
        .bind(&user.username)
        .bind(&user.password_hash)
        .bind(&role_str)
        .bind(user.enabled as i32)
        .bind(user.token_version)
        .bind(&user.id)
        .execute(&self.pool)
        .await
        ?
        .rows_affected();

        if affected == 0 {
            return Err("user not found".into());
        }
        Ok(())
    }

    /// Increment token_version for a user, invalidating all existing JWTs.
    #[cfg(test)]
    pub async fn increment_token_version(&self, id: &str) -> StoreResult<()> {
        let affected =
            sqlx::query("UPDATE users SET token_version = token_version + 1 WHERE id = ?")
                .bind(id)
                .execute(&self.pool)
                .await?
                .rows_affected();

        if affected == 0 {
            return Err("user not found".into());
        }
        Ok(())
    }

    pub async fn delete_user(&self, id: &str) -> StoreResult<()> {
        let affected = sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();

        if affected == 0 {
            return Err("user not found".into());
        }
        Ok(())
    }

    // ── Devices ──

    #[cfg(test)]
    pub async fn upsert_device(&self, device: Device) -> StoreResult<()> {
        let result=sqlx::query(
            "INSERT INTO devices (id, name, version, online, busy, last_seen, registered_at, user_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                version = excluded.version,
                online = excluded.online,
                busy = excluded.busy,
                last_seen = excluded.last_seen WHERE devices.user_id = excluded.user_id",
        )
        .bind(&device.id)
        .bind(&device.name)
        .bind(&device.version)
        .bind(device.online as i32)
        .bind(device.busy as i32)
        .bind(device.last_seen)
        .bind(device.registered_at)
        .bind(&device.user_id)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(crate::store::StoreError::Conflict(
                "device belongs to another user",
            ));
        }
        Ok(())
    }

    pub async fn list_devices(&self, user_id: Option<&str>) -> StoreResult<Vec<Device>> {
        Ok(sqlx::query("SELECT d.id, d.name, d.version, d.online, d.busy, d.last_seen, d.registered_at, d.user_id, COALESCE(u.username, '') AS username FROM devices d LEFT JOIN users u ON d.user_id = u.id WHERE (? IS NULL OR d.user_id = ?) ORDER BY d.last_seen DESC").bind(user_id).bind(user_id).fetch_all(&self.pool).await?.into_iter().map(row_to_device).collect())
    }

    pub async fn set_device_online(&self, id: &str, online: bool) -> StoreResult<()> {
        let now = chrono::Utc::now().timestamp();
        sqlx::query("UPDATE devices SET online = ?, last_seen = ? WHERE id = ?")
            .bind(online as i32)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Delete a device by id. Admin-only: no ownership check.
    /// Revoke a removed device and close its records atomically.
    pub async fn remove_device(&self, id: &str, owner: Option<&str>) -> StoreResult<()> {
        let mut tx = self.pool.begin().await?;
        let affected = sqlx::query("DELETE FROM devices WHERE id=? AND (? IS NULL OR user_id=?)")
            .bind(id)
            .bind(owner)
            .bind(owner)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if affected == 0 {
            return Err(StoreError::NotFound("device not found"));
        }
        sqlx::query("DELETE FROM client_tokens WHERE device_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE sessions SET closed=1,state='closed' WHERE device_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn device_belongs_to_user(
        &self,
        device_id: &str,
        user_id: &str,
    ) -> StoreResult<bool> {
        Ok(
            sqlx::query("SELECT 1 FROM devices WHERE id = ? AND user_id = ?")
                .bind(device_id)
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?
                .is_some(),
        )
    }

    // ── Sessions ──

    #[cfg(test)]
    pub async fn create_session(&self, session: Session) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO sessions (id, device_id, user_id, created_at, closed, cwd, program, state) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&session.id)
        .bind(&session.device_id)
        .bind(&session.user_id)
        .bind(session.created_at)
        .bind(session.closed as i32)
        .bind(&session.cwd)
        .bind(&session.program)
        .bind(&session.state)
        .execute(&self.pool)
        .await
        ?;
        Ok(())
    }

    pub async fn create_session_once(
        &self,
        session: Session,
        request: Option<&str>,
    ) -> StoreResult<(Session, bool)> {
        let created = sqlx::query("INSERT INTO sessions (id,device_id,user_id,created_at,closed,cwd,program,state,request_id) SELECT ?,?,?,?,0,?,?,?,? WHERE EXISTS (SELECT 1 FROM devices WHERE id=? AND user_id=?) ON CONFLICT(user_id,request_id) WHERE request_id IS NOT NULL DO NOTHING")
            .bind(&session.id).bind(&session.device_id).bind(&session.user_id).bind(session.created_at)
            .bind(&session.cwd).bind(&session.program).bind(&session.state).bind(request)
            .bind(&session.device_id).bind(&session.user_id).execute(&self.pool).await?.rows_affected() == 1;
        if created {
            return Ok((session, true));
        }
        let id = sqlx::query_scalar::<_, String>(
            "SELECT id FROM sessions WHERE user_id=? AND request_id=?",
        )
        .bind(&session.user_id)
        .bind(request)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StoreError::NotFound("device or original session not found"))?;
        let existing = self
            .get_session(&id)
            .await?
            .ok_or(StoreError::NotFound("session not found"))?;
        if existing.device_id != session.device_id || existing.closed {
            return Err(StoreError::Conflict("request already completed"));
        }
        Ok((existing, false))
    }

    pub async fn set_session_state(&self, id: &str, phase: &str) -> StoreResult<()> {
        sqlx::query("UPDATE sessions SET state=? WHERE id=? AND closed=0")
            .bind(phase)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn accept_output(
        &self,
        id: &str,
        device_id: &str,
        sequence: u64,
        done: bool,
    ) -> StoreResult<bool> {
        let sequence =
            i64::try_from(sequence).map_err(|_| StoreError::Conflict("invalid output sequence"))?;
        Ok(sqlx::query("UPDATE sessions SET last_sequence=?, closed=?, state=CASE WHEN ? THEN 'closed' ELSE 'running' END WHERE id=? AND device_id=? AND closed=0 AND last_sequence < ?")
            .bind(sequence).bind(done).bind(done).bind(id).bind(device_id).bind(sequence).execute(&self.pool).await?.rows_affected() == 1)
    }

    pub async fn close_session(&self, id: &str) -> StoreResult<()> {
        let affected = sqlx::query("UPDATE sessions SET closed = 1, state = 'closed' WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();

        if affected == 0 {
            return Err("session not found".into());
        }
        Ok(())
    }

    pub async fn list_sessions(&self, user_id: &str) -> StoreResult<Vec<Session>> {
        Ok(sqlx::query(
            "SELECT s.id, s.device_id, COALESCE(d.name, '') AS device_name, s.user_id, '' AS username, s.created_at, s.closed, s.cwd, s.program, s.state FROM sessions s LEFT JOIN devices d ON s.device_id = d.id WHERE s.user_id = ? AND s.closed = 0 ORDER BY s.created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?.into_iter().map(row_to_session).collect())
    }

    pub async fn get_session(&self, id: &str) -> StoreResult<Option<Session>> {
        Ok(sqlx::query(
            "SELECT s.id, s.device_id, COALESCE(d.name, '') AS device_name, s.user_id, COALESCE(u.username, '') AS username, s.created_at, s.closed, s.cwd, s.program, s.state FROM sessions s LEFT JOIN devices d ON s.device_id = d.id LEFT JOIN users u ON s.user_id = u.id WHERE s.id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?.map(row_to_session))
    }

    pub async fn list_all_sessions(&self) -> StoreResult<Vec<Session>> {
        Ok(sqlx::query(
            "SELECT s.id, s.device_id, COALESCE(d.name, '') AS device_name, s.user_id, COALESCE(u.username, '') AS username, s.created_at, s.closed, s.cwd, s.program, s.state FROM sessions s LEFT JOIN devices d ON s.device_id = d.id LEFT JOIN users u ON s.user_id = u.id ORDER BY s.created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?.into_iter().map(row_to_session).collect())
    }

    // ── Client Tokens ──

    pub async fn register_device(
        &self,
        token: &str,
        id: &str,
        name: &str,
        version: &str,
    ) -> StoreResult<ClientToken> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("UPDATE client_tokens SET device_id = ? WHERE token = ? AND (device_id IS NULL OR device_id = ?) RETURNING token, created_at, user_id, device_id")
            .bind(id).bind(token).bind(id).fetch_optional(&mut *tx).await?
            .ok_or(StoreError::Conflict("token invalid or bound to another device"))?;
        let credential = row_to_client_token(row);
        if credential.user_id != "admin" {
            let enabled = sqlx::query_scalar::<_, bool>("SELECT enabled FROM users WHERE id = ?")
                .bind(&credential.user_id)
                .fetch_optional(&mut *tx)
                .await?;
            if enabled != Some(true) {
                return Err(StoreError::Conflict("token owner disabled or missing"));
            }
        }
        let now = chrono::Utc::now().timestamp();
        let affected = sqlx::query("INSERT INTO devices (id,name,version,online,busy,last_seen,registered_at,user_id) VALUES (?,?,?,1,0,?,?,?) ON CONFLICT(id) DO UPDATE SET name=excluded.name,version=excluded.version,online=1,last_seen=excluded.last_seen WHERE devices.user_id=excluded.user_id")
            .bind(id).bind(name).bind(version).bind(now).bind(now).bind(&credential.user_id)
            .execute(&mut *tx).await?.rows_affected();
        if affected != 1 {
            return Err(StoreError::Conflict("device belongs to another user"));
        }
        tx.commit().await?;
        Ok(credential)
    }

    pub async fn device_token_valid(&self, token: &str, device_id: &str) -> StoreResult<bool> {
        Ok(sqlx::query("SELECT 1 FROM client_tokens t LEFT JOIN users u ON t.user_id=u.id WHERE t.token=? AND t.device_id=? AND (t.user_id='admin' OR u.enabled=1)")
            .bind(token).bind(device_id).fetch_optional(&self.pool).await?.is_some())
    }

    pub async fn set_user_enabled(&self, id: &str, enabled: bool) -> StoreResult<()> {
        let result =
            sqlx::query("UPDATE users SET enabled=?, token_version=token_version+1 WHERE id=?")
                .bind(enabled)
                .bind(id)
                .execute(&self.pool)
                .await?;
        if result.rows_affected() == 0 {
            return Err(crate::store::StoreError::NotFound("user not found"));
        }
        Ok(())
    }

    pub async fn update_password(&self, id: &str, hash: &str) -> StoreResult<()> {
        let count = sqlx::query(
            "UPDATE users SET password_hash=?, token_version=token_version+1 WHERE id=?",
        )
        .bind(hash)
        .bind(id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if count != 1 {
            return Err(StoreError::NotFound("user not found"));
        }
        Ok(())
    }

    pub async fn create_client_token(&self, token: &str, user_id: &str) -> StoreResult<()> {
        let now = chrono::Utc::now().timestamp();
        sqlx::query("INSERT INTO client_tokens (token, created_at, user_id) VALUES (?, ?, ?)")
            .bind(token)
            .bind(now)
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    #[cfg(test)]
    pub async fn get_client_token(&self, token: &str) -> StoreResult<Option<ClientToken>> {
        Ok(sqlx::query(
            "SELECT token, created_at, user_id, device_id FROM client_tokens WHERE token = ?",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await?
        .map(row_to_client_token))
    }

    pub async fn list_client_tokens(&self, user_id: &str) -> StoreResult<Vec<ClientToken>> {
        Ok(sqlx::query(
            "SELECT token, created_at, user_id, device_id FROM client_tokens WHERE user_id = ? ORDER BY created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?.into_iter().map(row_to_client_token).collect())
    }

    pub async fn delete_client_token(&self, token: &str, user_id: &str) -> StoreResult<()> {
        let affected = sqlx::query("DELETE FROM client_tokens WHERE token = ? AND user_id = ?")
            .bind(token)
            .bind(user_id)
            .execute(&self.pool)
            .await?
            .rows_affected();

        if affected == 0 {
            return Err("token not found".into());
        }
        Ok(())
    }

    /// Bind a token to a specific device_id after first successful registration.
    /// Subsequent registration attempts with the same token but different device_id will be rejected.
    #[cfg(test)]
    pub async fn bind_client_token_device(&self, token: &str, device_id: &str) -> StoreResult<()> {
        let count = sqlx::query("UPDATE client_tokens SET device_id = ? WHERE token = ? AND (device_id IS NULL OR device_id = ?)")
            .bind(device_id).bind(token).bind(device_id).execute(&self.pool).await?.rows_affected();
        if count != 1 {
            return Err(StoreError::Conflict(
                "token missing or already bound to another device",
            ));
        }
        Ok(())
    }
}

// ── Row mappers ──

fn row_to_session(row: sqlx::sqlite::SqliteRow) -> Session {
    let device_name: String = row.get("device_name");
    Session {
        id: row.get("id"),
        device_id: row.get("device_id"),
        device_name: if device_name.is_empty() {
            None
        } else {
            Some(device_name)
        },
        user_id: row.get("user_id"),
        username: row.get("username"),
        created_at: row.get("created_at"),
        closed: row.get::<i32, _>("closed") != 0,
        cwd: row.get("cwd"),
        program: row.get("program"),
        state: row.get("state"),
    }
}

fn row_to_user(row: sqlx::sqlite::SqliteRow) -> User {
    let role_str: String = row.get("role");
    let role = match role_str.as_str() {
        "Admin" => UserRole::Admin,
        _ => UserRole::User,
    };
    User {
        id: row.get("id"),
        username: row.get("username"),
        password_hash: row.get("password_hash"),
        role,
        enabled: row.get::<i32, _>("enabled") != 0,
        created_at: row.get("created_at"),
        token_version: row.get("token_version"),
    }
}

fn row_to_device(row: sqlx::sqlite::SqliteRow) -> Device {
    Device {
        id: row.get("id"),
        name: row.get("name"),
        version: row.get("version"),
        online: row.get::<i32, _>("online") != 0,
        busy: row.get::<i32, _>("busy") != 0,
        last_seen: row.get("last_seen"),
        registered_at: row.get("registered_at"),
        user_id: row.get("user_id"),
        username: row.get("username"),
    }
}

fn row_to_client_token(row: sqlx::sqlite::SqliteRow) -> ClientToken {
    ClientToken {
        token: row.get("token"),
        created_at: row.get("created_at"),
        user_id: row.get("user_id"),
        device_id: row.get("device_id"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::UserRole;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn query_failure_is_not_an_empty_list() {
        let store = test_store().await;
        store.pool.close().await;
        assert!(matches!(
            store.list_users().await,
            Err(StoreError::Database(_))
        ));
    }

    #[tokio::test]
    async fn legacy_database_is_migrated_without_losing_users() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.db");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE users (id TEXT PRIMARY KEY, username TEXT NOT NULL UNIQUE, password_hash TEXT NOT NULL, role TEXT NOT NULL DEFAULT 'User', enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL)").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO users VALUES ('legacy','alice','old-hash','User',1,1)")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        let store = SqliteStore::new(&format!("sqlite://{}", path.display()))
            .await
            .unwrap();
        let user = store.get_user("legacy").await.unwrap().unwrap();
        assert_eq!(user.password_hash, "old-hash");
        assert_eq!(user.token_version, 0);
        store.migrate().await.unwrap();
        assert_eq!(store.list_users().await.unwrap().len(), 1);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn concurrent_token_claim_has_exactly_one_winner() {
        let store = test_store().await;
        store
            .create_user(User::new(
                "owner".into(),
                "owner".into(),
                "hash".into(),
                UserRole::User,
            ))
            .await
            .unwrap();
        store
            .create_client_token("race-token", "owner")
            .await
            .unwrap();
        let (a, b) = tokio::join!(
            store.register_device("race-token", "a", "A", "1"),
            store.register_device("race-token", "b", "B", "1"),
        );
        assert_ne!(a.is_ok(), b.is_ok());
        assert_eq!(store.list_devices(None).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn registration_cannot_take_over_another_users_device_and_rolls_back_token() {
        let store = test_store().await;
        for id in ["a", "b"] {
            store
                .create_user(User::new(
                    id.into(),
                    id.into(),
                    "hash".into(),
                    UserRole::User,
                ))
                .await
                .unwrap();
            store.create_client_token(id, id).await.unwrap();
        }
        store
            .register_device("a", "device", "A", "1")
            .await
            .unwrap();
        assert!(store
            .register_device("b", "device", "B", "1")
            .await
            .is_err());
        assert!(store
            .get_client_token("b")
            .await
            .unwrap()
            .unwrap()
            .device_id
            .is_none());
    }

    async fn test_store() -> SqliteStore {
        SqliteStore::new("sqlite::memory:").await.unwrap()
    }

    #[test]
    fn test_ensure_parent_dir_creates_missing_dir() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("remote-claude-server-store-dir-{nanos}"));
        let db_path = root.join("nested").join("data.db");
        let parent = db_path.parent().unwrap();
        let options = SqliteConnectOptions::new().filename(&db_path);

        assert!(!parent.exists());

        SqliteStore::ensure_parent_dir(&options).unwrap();

        assert!(parent.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_new_creates_db_file_when_missing() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("remote-claude-server-store-db-{nanos}"));
        let db_path = root.join("data.db");

        assert!(!db_path.exists(), "database file should not exist yet");

        // This should create the file and all parent directories
        let store = SqliteStore::new(&format!("sqlite:{}", db_path.display()))
            .await
            .unwrap();

        assert!(
            db_path.exists(),
            "database file should have been auto-created"
        );

        // Verify the store is functional
        store.create_client_token("test-token", "").await.unwrap();

        // Clean up
        store.pool.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_new_creates_db_with_relative_path() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("remote-claude-server-rel-{nanos}"));
        let _ = std::fs::create_dir_all(&root);
        let old_dir = std::env::current_dir().unwrap();

        // Switch to temp dir so relative "data.db" resolves there
        std::env::set_current_dir(&root).unwrap();

        // Use the same relative format as the default config: "sqlite:data.db"
        let store = SqliteStore::new("sqlite:data.db").await.unwrap();
        let db_file = root.join("data.db");
        assert!(
            db_file.exists(),
            "relative sqlite:data.db should create the file"
        );

        store.pool.close().await;
        std::env::set_current_dir(&old_dir).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_create_and_get_user() {
        let store = test_store().await;
        let user = User::new("u1".into(), "alice".into(), "hash".into(), UserRole::User);
        store.create_user(user).await.unwrap();
        let found = store.get_user("u1").await.unwrap().unwrap();
        assert_eq!(found.username, "alice");
    }

    #[tokio::test]
    async fn test_get_user_by_username() {
        let store = test_store().await;
        let user = User::new("u1".into(), "bob".into(), "hash".into(), UserRole::User);
        store.create_user(user).await.unwrap();
        let found = store.get_user_by_username("bob").await.unwrap().unwrap();
        assert_eq!(found.id, "u1");
    }

    #[tokio::test]
    async fn test_duplicate_username_fails() {
        let store = test_store().await;
        let u1 = User::new("u1".into(), "alice".into(), "hash".into(), UserRole::User);
        let u2 = User::new("u2".into(), "alice".into(), "hash2".into(), UserRole::User);
        store.create_user(u1).await.unwrap();
        let result = store.create_user(u2).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_update_user() {
        let store = test_store().await;
        let mut user = User::new("u1".into(), "alice".into(), "hash".into(), UserRole::User);
        store.create_user(user.clone()).await.unwrap();
        user.enabled = false;
        store.update_user(user).await.unwrap();
        let found = store.get_user("u1").await.unwrap().unwrap();
        assert!(!found.enabled);
    }

    #[tokio::test]
    async fn test_delete_user() {
        let store = test_store().await;
        let user = User::new("u1".into(), "alice".into(), "hash".into(), UserRole::User);
        store.create_user(user).await.unwrap();
        store.delete_user("u1").await.unwrap();
        assert!(store.get_user("u1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_list_users() {
        let store = test_store().await;
        store
            .create_user(User::new(
                "u1".into(),
                "a".into(),
                "h".into(),
                UserRole::User,
            ))
            .await
            .unwrap();
        store
            .create_user(User::new(
                "u2".into(),
                "b".into(),
                "h".into(),
                UserRole::Admin,
            ))
            .await
            .unwrap();
        assert_eq!(store.list_users().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_device_upsert_and_list() {
        let store = test_store().await;
        store
            .upsert_device(Device::new(
                "dev-1".into(),
                "pc1".into(),
                "1.0".into(),
                "user-1".into(),
            ))
            .await
            .unwrap();
        let devices = store.list_devices(None).await.unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "pc1");
    }

    #[tokio::test]
    async fn test_device_list_by_user() {
        let store = test_store().await;
        store
            .upsert_device(Device::new(
                "dev-1".into(),
                "pc1".into(),
                "1.0".into(),
                "user-a".into(),
            ))
            .await
            .unwrap();
        store
            .upsert_device(Device::new(
                "dev-2".into(),
                "pc2".into(),
                "1.0".into(),
                "user-b".into(),
            ))
            .await
            .unwrap();
        let user_a_devices = store.list_devices(Some("user-a")).await.unwrap();
        assert_eq!(user_a_devices.len(), 1);
        assert_eq!(user_a_devices[0].id, "dev-1");
    }

    #[tokio::test]
    async fn test_device_online_status() {
        let store = test_store().await;
        store
            .upsert_device(Device::new(
                "dev-1".into(),
                "pc1".into(),
                "1.0".into(),
                "user-1".into(),
            ))
            .await
            .unwrap();
        store.set_device_online("dev-1", false).await.unwrap();
        let devices = store.list_devices(None).await.unwrap();
        let device = devices.iter().find(|d| d.id == "dev-1").unwrap();
        assert!(!device.online);
    }

    #[tokio::test]
    async fn test_create_and_close_session() {
        let store = test_store().await;
        let session = Session::new(
            "s1".into(),
            "dev-1".into(),
            "u1".into(),
            Some("/tmp".into()),
        );
        store.create_session(session).await.unwrap();
        store.close_session("s1").await.unwrap();
        store.close_session("nonexistent").await.unwrap_err();
    }

    #[tokio::test]
    async fn test_list_sessions() {
        let store = test_store().await;
        store
            .create_session(Session::new("s1".into(), "dev-1".into(), "u1".into(), None))
            .await
            .unwrap();
        store
            .create_session(Session::new(
                "s2".into(),
                "dev-1".into(),
                "u1".into(),
                Some("/home".into()),
            ))
            .await
            .unwrap();
        let list = store.list_sessions("u1").await.unwrap();
        assert_eq!(list.len(), 2);
        let s = store.get_session("s1").await.unwrap().unwrap();
        assert_eq!(s.id, "s1");
    }

    // ── Registration Token Tests ──

    #[tokio::test]
    async fn test_get_client_token() {
        let store = test_store().await;
        store
            .create_client_token("get-me", "user-42")
            .await
            .unwrap();
        let rt = store.get_client_token("get-me").await.unwrap().unwrap();
        assert_eq!(rt.token, "get-me");
        assert_eq!(rt.user_id, "user-42");
    }

    #[tokio::test]
    async fn test_get_client_token_not_found() {
        let store = test_store().await;
        assert!(store
            .get_client_token("nonexistent")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn test_delete_client_token() {
        let store = test_store().await;
        store
            .create_client_token("del-token", "owner-1")
            .await
            .unwrap();
        store
            .create_client_token("keep-token", "owner-1")
            .await
            .unwrap();

        // Delete one token
        store
            .delete_client_token("del-token", "owner-1")
            .await
            .unwrap();

        let tokens = store.list_client_tokens("owner-1").await.unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].token, "keep-token");
    }

    #[tokio::test]
    async fn test_delete_client_token_wrong_owner() {
        let store = test_store().await;
        store
            .create_client_token("shared-token", "owner-a")
            .await
            .unwrap();

        // owner-b cannot delete owner-a's token
        let result = store.delete_client_token("shared-token", "owner-b").await;
        assert!(result.is_err());

        // Token still exists
        assert!(store
            .get_client_token("shared-token")
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn test_device_belongs_to_user() {
        let store = test_store().await;
        store
            .upsert_device(Device::new(
                "dev-1".into(),
                "pc1".into(),
                "1.0".into(),
                "user-a".into(),
            ))
            .await
            .unwrap();

        assert!(store
            .device_belongs_to_user("dev-1", "user-a")
            .await
            .unwrap());
        assert!(!store
            .device_belongs_to_user("dev-1", "user-b")
            .await
            .unwrap());
        assert!(!store
            .device_belongs_to_user("nonexistent", "user-a")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn test_delete_nonexistent_token() {
        let store = test_store().await;
        let result = store.delete_client_token("ghost", "nobody").await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_increment_token_version() {
        let store = test_store().await;
        let user = User::new(
            "u-tv".into(),
            "tvuser".into(),
            "hash".into(),
            UserRole::User,
        );
        store.create_user(user).await.unwrap();

        let u = store.get_user("u-tv").await.unwrap().unwrap();
        assert_eq!(u.token_version, 0);

        store.increment_token_version("u-tv").await.unwrap();
        let u = store.get_user("u-tv").await.unwrap().unwrap();
        assert_eq!(u.token_version, 1);

        store.increment_token_version("u-tv").await.unwrap();
        let u = store.get_user("u-tv").await.unwrap().unwrap();
        assert_eq!(u.token_version, 2);
    }

    #[tokio::test]
    async fn test_increment_token_version_nonexistent_user() {
        let store = test_store().await;
        let result = store.increment_token_version("ghost").await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_bind_client_token_device() {
        let store = test_store().await;
        store
            .create_client_token("bind-me", "user-1")
            .await
            .unwrap();

        // Initially device_id is None
        let t = store.get_client_token("bind-me").await.unwrap().unwrap();
        assert!(t.device_id.is_none());

        // Bind to a device
        store
            .bind_client_token_device("bind-me", "dev-42")
            .await
            .unwrap();
        let t = store.get_client_token("bind-me").await.unwrap().unwrap();
        assert_eq!(t.device_id.as_deref(), Some("dev-42"));

        // Second bind with same token should be a no-op (device_id already set)
        assert!(store
            .bind_client_token_device("bind-me", "dev-99")
            .await
            .is_err());
        let t = store.get_client_token("bind-me").await.unwrap().unwrap();
        assert_eq!(t.device_id.as_deref(), Some("dev-42"));
    }

    #[tokio::test]
    async fn test_bind_client_token_device_not_found() {
        let store = test_store().await;
        // Binding a non-existent token should succeed silently (no-op)
        assert!(store
            .bind_client_token_device("ghost", "dev-1")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn test_list_client_tokens() {
        let store = test_store().await;
        store.create_client_token("tok-a", "owner").await.unwrap();
        store.create_client_token("tok-b", "owner").await.unwrap();
        store.create_client_token("tok-c", "other").await.unwrap();
        let owner_tokens = store.list_client_tokens("owner").await.unwrap();
        assert_eq!(owner_tokens.len(), 2);
        assert!(owner_tokens.iter().any(|t| t.token == "tok-a"));
        assert!(owner_tokens.iter().any(|t| t.token == "tok-b"));
        let other_tokens = store.list_client_tokens("other").await.unwrap();
        assert_eq!(other_tokens.len(), 1);
    }
}
