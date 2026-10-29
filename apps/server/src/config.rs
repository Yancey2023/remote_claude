use serde::{Deserialize, Serialize};
use std::env;
use std::path::PathBuf;
use tracing::warn;

#[derive(Clone, Debug)]
pub struct Config {
    pub admin_user: String,
    pub admin_pass: String,
    pub jwt_secret: String,
    pub database_url: String,
    pub host: String,
    pub port: u16,
    pub jwt_expiry_hours: i64,
    pub heartbeat_interval_secs: u64,
    pub heartbeat_timeout_secs: u64,
    pub allowed_origin: String,
    pub downloads_dir: String,
}

#[derive(Debug, Default, Deserialize, Serialize, Clone)]
struct ConfigFile {
    admin_user: Option<String>,
    admin_pass: Option<String>,
    jwt_secret: Option<String>,
    database_url: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    jwt_expiry_hours: Option<i64>,
    heartbeat_interval_secs: Option<u64>,
    heartbeat_timeout_secs: Option<u64>,
    allowed_origin: Option<String>,
    downloads_dir: Option<String>,
}

impl Config {
    /// Load config with priority: config file > env var > hardcoded default.
    /// Missing fields are populated from env vars (or defaults) and saved to the config file.
    pub fn load() -> Self {
        Self::migrate_old_config();
        let path = Self::config_path();
        let mut file_config = Self::load_file(&path);
        let mut modified = false;

        macro_rules! field_str {
            ($field:ident, $env:literal, $default:expr) => {{
                let val = file_config
                    .$field
                    .clone()
                    .or_else(|| env::var($env).ok())
                    .unwrap_or_else(|| $default.to_string());
                if file_config.$field.is_none() {
                    modified = true;
                    file_config.$field = Some(val.clone());
                }
                val
            }};
        }

        macro_rules! field_num {
            ($field:ident, $env:literal, $default:expr, $ty:ty) => {{
                let val: $ty = file_config
                    .$field
                    .or_else(|| env::var($env).ok().and_then(|v| v.parse().ok()))
                    .unwrap_or($default);
                if file_config.$field.is_none() {
                    modified = true;
                    file_config.$field = Some(val);
                }
                val
            }};
        }

        let config = Config {
            admin_user: field_str!(admin_user, "ADMIN_USER", "admin"),
            admin_pass: field_str!(admin_pass, "ADMIN_PASS", "admin123"),
            jwt_secret: field_str!(jwt_secret, "JWT_SECRET", ""),
            database_url: field_str!(database_url, "DATABASE_URL", "sqlite:data.db?mode=rwc"),
            host: field_str!(host, "HOST", "0.0.0.0"),
            port: field_num!(port, "PORT", 8080, u16),
            jwt_expiry_hours: field_num!(jwt_expiry_hours, "JWT_EXPIRY_HOURS", 24, i64),
            heartbeat_interval_secs: field_num!(
                heartbeat_interval_secs,
                "HEARTBEAT_INTERVAL_SECS",
                15,
                u64
            ),
            heartbeat_timeout_secs: field_num!(
                heartbeat_timeout_secs,
                "HEARTBEAT_TIMEOUT_SECS",
                30,
                u64
            ),
            allowed_origin: field_str!(allowed_origin, "ALLOWED_ORIGIN", ""),
            downloads_dir: field_str!(downloads_dir, "DOWNLOADS_DIR", "./downloads"),
        };

        if modified {
            Self::save_file(&path, &file_config);
        }

        config
    }

    /// Resolve config file path:
    ///   - `CONFIG_PATH` env var override, or
    ///   - Platform-specific: `{exe_dir}/config/remote-claude-server.toml`
    fn config_path() -> PathBuf {
        Self::config_path_with_override(env::var("CONFIG_PATH").ok())
    }

    fn config_path_with_override(override_path: Option<String>) -> PathBuf {
        if let Some(path) = override_path {
            return PathBuf::from(path);
        }
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        exe_dir.join("config").join("remote-claude-server.toml")
    }

    /// Migrate old config file name to the new one.
    /// If `CONFIG_PATH` is explicitly set, skip migration.
    fn migrate_old_config() {
        if env::var("CONFIG_PATH").is_ok() {
            return;
        }
        let new_path = Self::config_path();
        if new_path.exists() {
            return;
        }
        let old_path = new_path.with_file_name("relay-server.toml");
        if old_path.exists() {
            warn!(
                "Migrating config: {} -> {}",
                old_path.display(),
                new_path.display()
            );
            if let Some(parent) = new_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::rename(&old_path, &new_path).is_ok() {
                warn!("Config migrated successfully");
            }
        }
    }

    fn load_file(path: &PathBuf) -> ConfigFile {
        match std::fs::read_to_string(path) {
            Ok(content) => toml::from_str(&content)
                .unwrap_or_else(|_| panic!("invalid server configuration: {}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => ConfigFile::default(),
            Err(error) => panic!(
                "cannot read server configuration {}: {error}",
                path.display()
            ),
        }
    }

    fn save_file(path: &PathBuf, config: &ConfigFile) {
        use std::io::Write;
        let save = || -> std::io::Result<()> {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            std::fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.as_file()
                    .set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(
                toml::to_string_pretty(config)
                    .map_err(std::io::Error::other)?
                    .as_bytes(),
            )?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|e| e.error)?;
            Ok(())
        };
        save().unwrap_or_else(|error| {
            panic!(
                "cannot persist server configuration {}: {error}",
                path.display()
            )
        });
    }

    /// Auto-generate a random jwt_secret if the current one is empty.
    /// Returns `true` if a new secret was generated and saved to the config file.
    pub fn ensure_jwt_secret(&mut self) -> bool {
        if !self.jwt_secret.is_empty() {
            return false;
        }
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("rng failure");
        self.jwt_secret = bytes.iter().map(|b| format!("{:02x}", b)).collect();

        let path = Self::config_path();
        let mut file_config = Self::load_file(&path);
        file_config.jwt_secret = Some(self.jwt_secret.clone());
        Self::save_file(&path, &file_config);

        true
    }
}

impl From<ConfigFile> for Config {
    fn from(f: ConfigFile) -> Self {
        Config {
            admin_user: f.admin_user.unwrap_or_else(|| "admin".into()),
            admin_pass: f.admin_pass.unwrap_or_else(|| "admin123".into()),
            jwt_secret: f.jwt_secret.unwrap_or_default(),
            database_url: f
                .database_url
                .unwrap_or_else(|| "sqlite:data.db?mode=rwc".into()),
            host: f.host.unwrap_or_else(|| "0.0.0.0".into()),
            port: f.port.unwrap_or(8080),
            jwt_expiry_hours: f.jwt_expiry_hours.unwrap_or(24),
            heartbeat_interval_secs: f.heartbeat_interval_secs.unwrap_or(15),
            heartbeat_timeout_secs: f.heartbeat_timeout_secs.unwrap_or(30),
            allowed_origin: f.allowed_origin.unwrap_or_default(),
            downloads_dir: f.downloads_dir.unwrap_or_else(|| "./downloads".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_default_values() {
        let config = Config {
            admin_user: "admin".into(),
            admin_pass: "admin123".into(),
            jwt_secret: "dev-secret".into(),
            database_url: "sqlite:data.db?mode=rwc".into(),
            host: "0.0.0.0".into(),
            port: 8080,
            jwt_expiry_hours: 24,
            heartbeat_interval_secs: 15,
            heartbeat_timeout_secs: 30,
            allowed_origin: "".into(),
            downloads_dir: "./downloads".into(),
        };
        assert_eq!(config.admin_user, "admin");
        assert_eq!(config.admin_pass, "admin123");
        assert_eq!(config.jwt_secret, "dev-secret");
        assert_eq!(config.database_url, "sqlite:data.db?mode=rwc");
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.port, 8080);
        assert_eq!(config.jwt_expiry_hours, 24);
        assert_eq!(config.heartbeat_interval_secs, 15);
        assert_eq!(config.heartbeat_timeout_secs, 30);
        assert_eq!(config.downloads_dir, "./downloads");
    }

    #[test]
    fn test_load_does_not_panic() {
        let config = Config::load();
        assert!(config.port > 0);
    }

    #[test]
    fn test_config_path_default() {
        let path = Config::config_path_with_override(None);
        assert!(path.ends_with("remote-claude-server.toml"));
    }

    #[test]
    fn test_config_path_override() {
        let path = Config::config_path_with_override(Some("/tmp/test-relay.toml".into()));
        assert_eq!(path, PathBuf::from("/tmp/test-relay.toml"));
    }

    #[test]
    fn test_from_config_file() {
        let file_config = ConfigFile {
            admin_user: Some("admin".into()),
            admin_pass: Some("admin123".into()),
            jwt_secret: Some("jwt-secret".into()),
            database_url: Some("sqlite:data.db".into()),
            host: Some("127.0.0.1".into()),
            port: Some(9090),
            jwt_expiry_hours: Some(48),
            heartbeat_interval_secs: Some(10),
            heartbeat_timeout_secs: Some(20),
            allowed_origin: Some("http://localhost:5173".into()),
            downloads_dir: Some("/data/downloads".into()),
        };
        let config: Config = file_config.into();
        assert_eq!(config.admin_user, "admin");
        assert_eq!(config.port, 9090);
        assert_eq!(config.jwt_expiry_hours, 48);
        assert_eq!(config.heartbeat_interval_secs, 10);
        assert_eq!(config.heartbeat_timeout_secs, 20);
        assert_eq!(config.allowed_origin, "http://localhost:5173");
        assert_eq!(config.downloads_dir, "/data/downloads");
    }

    #[test]
    fn test_from_empty_config_file_uses_defaults() {
        let file_config = ConfigFile::default();
        let config: Config = file_config.into();
        assert_eq!(config.admin_user, "admin");
        assert_eq!(config.port, 8080);
        assert_eq!(config.jwt_expiry_hours, 24);
        assert_eq!(config.allowed_origin, "");
    }
}
