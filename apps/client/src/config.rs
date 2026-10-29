use serde::{Deserialize, Serialize};
use std::env;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use tracing::warn;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Config {
    pub server_url: String,
    pub client_token: String,
    pub device_name: String,
    pub client_version: String,
    pub max_retry_delay_secs: u64,
    pub device_id: String,
}

#[derive(Debug, Default, Deserialize, Serialize, Clone)]
struct ConfigFile {
    server_url: Option<String>,
    client_token: Option<String>,
    device_name: Option<String>,
    client_version: Option<String>,
    max_retry_delay_secs: Option<u64>,
    device_id: Option<String>,
}

impl Config {
    /// Load config with priority: config file > env var > hardcoded default.
    /// Missing fields are populated from env vars (or defaults) and saved to the config file.
    pub fn load() -> Self {
        Self::migrate_old_config();
        let path = Self::config_path();
        Self::load_from(
            &path,
            |name| env::var(name).ok(),
            &mut io::stdin().lock(),
            &mut io::stderr().lock(),
        )
        .unwrap_or_else(|error| {
            eprintln!("Client setup failed: {error}");
            std::process::exit(1);
        })
    }

    fn load_from(
        path: &PathBuf,
        get_env: impl Fn(&str) -> Option<String>,
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> io::Result<Self> {
        let mut file_config = Self::load_file(path);
        let mut modified = false;

        macro_rules! field_str {
            ($field:ident, $env:literal, $default:expr) => {{
                let val = file_config
                    .$field
                    .clone()
                    .or_else(|| get_env($env))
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
                    .or_else(|| get_env($env).and_then(|v| v.parse().ok()))
                    .unwrap_or($default);
                if file_config.$field.is_none() {
                    modified = true;
                    file_config.$field = Some(val);
                }
                val
            }};
        }

        // DEVICE_NAME: prompt user on first launch if not set via config or env
        let device_name = Self::required_value(
            non_empty(file_config.device_name.clone())
                .or_else(|| non_empty(get_env("DEVICE_NAME"))),
            input,
            output,
            "Please enter a name for this device: ",
            "Device name",
        )?;
        if file_config.device_name.as_ref() != Some(&device_name) {
            modified = true;
            file_config.device_name = Some(device_name.clone());
        }

        // CLIENT_TOKEN is required — prompt user if missing from both file and env
        let client_token = Self::required_value(
            non_empty(file_config.client_token.clone())
                .or_else(|| non_empty(get_env("CLIENT_TOKEN"))),
            input,
            output,
            "Please enter your client token: ",
            "Client token",
        )?;
        if file_config.client_token.as_ref() != Some(&client_token) {
            modified = true;
            file_config.client_token = Some(client_token.clone());
        }

        // DEVICE_ID: generate once on first launch, persist in config file
        let device_id = file_config
            .device_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        if file_config.device_id.is_none() {
            modified = true;
            file_config.device_id = Some(device_id.clone());
        }

        let config = Config {
            server_url: field_str!(
                server_url,
                "SERVER_URL",
                "wss://www.yanceymc.cn/remote_claude/ws/client"
            ),
            client_token,
            device_name,
            client_version: env!("CARGO_PKG_VERSION").to_string(),
            max_retry_delay_secs: field_num!(max_retry_delay_secs, "MAX_RETRY_DELAY_SECS", 60, u64),
            device_id,
        };

        if modified {
            Self::save_file(path, &file_config);
        }

        Ok(config)
    }

    fn required_value(
        configured: Option<String>,
        input: &mut impl BufRead,
        output: &mut impl Write,
        prompt: &str,
        label: &str,
    ) -> io::Result<String> {
        if let Some(value) = configured {
            return Ok(value);
        }
        loop {
            write!(output, "{prompt}")?;
            output.flush()?;
            let mut value = String::new();
            if input.read_line(&mut value)? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("{label} is required"),
                ));
            }
            if !value.trim().is_empty() {
                return Ok(value.trim().to_string());
            }
            writeln!(output, "{label} cannot be empty.")?;
        }
    }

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
        exe_dir.join("config").join("remote-claude-client.toml")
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
        let old_path = new_path.with_file_name("desktop-client.toml");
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
        if path.exists() {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|content| toml::from_str(&content).ok())
                .unwrap_or_default()
        } else {
            ConfigFile::default()
        }
    }

    fn save_file(path: &PathBuf, config: &ConfigFile) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let content = toml::to_string_pretty(config).expect("failed to serialize config");
        let _ = std::fs::write(path, content);
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct TestConfig(PathBuf);

    impl TestConfig {
        fn new() -> Self {
            Self(env::temp_dir().join(format!("client-setup-{}.toml", Uuid::new_v4())))
        }
    }

    impl Drop for TestConfig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn test_first_run_prompts_name_before_token_and_persists_setup() {
        let file = TestConfig::new();
        let mut output = Vec::new();
        let config = Config::load_from(
            &file.0,
            |_| None,
            &mut Cursor::new(b"  Work PC  \n  test-client-token  \n"),
            &mut output,
        )
        .unwrap();
        let prompts = String::from_utf8(output).unwrap();
        assert!(
            prompts.find("name for this device").unwrap() < prompts.find("client token").unwrap()
        );
        assert_eq!(config.device_name, "Work PC");
        assert_eq!(config.client_token, "test-client-token");
        assert!(Uuid::parse_str(&config.device_id).is_ok());

        let saved = Config::load_file(&file.0);
        assert_eq!(saved.device_name.as_deref(), Some("Work PC"));
        assert_eq!(saved.client_token.as_deref(), Some("test-client-token"));
        assert_eq!(saved.device_id.as_deref(), Some(config.device_id.as_str()));

        let mut output = Vec::new();
        let again = Config::load_from(
            &file.0,
            |_| Some("different-env-value".into()),
            &mut Cursor::new(b""),
            &mut output,
        )
        .unwrap();
        assert!(output.is_empty(), "saved setup must not prompt again");
        assert_eq!(again.device_name, config.device_name);
        assert_eq!(again.client_token, config.client_token);
        assert_eq!(again.device_id, config.device_id);
    }

    #[test]
    fn test_existing_token_still_prompts_for_missing_device_name() {
        let file = TestConfig::new();
        std::fs::write(&file.0, "client_token = 'saved-token'\n").unwrap();
        let mut output = Vec::new();
        let config = Config::load_from(
            &file.0,
            |_| None,
            &mut Cursor::new(b"Office PC\n"),
            &mut output,
        )
        .unwrap();
        assert_eq!(config.device_name, "Office PC");
        assert_eq!(config.client_token, "saved-token");
        assert!(!String::from_utf8(output).unwrap().contains("client token"));
    }

    #[test]
    fn test_existing_device_name_only_prompts_for_token() {
        let file = TestConfig::new();
        std::fs::write(&file.0, "device_name = 'Office PC'\n").unwrap();
        let mut output = Vec::new();
        let config = Config::load_from(
            &file.0,
            |_| None,
            &mut Cursor::new(b"new-test-token\n"),
            &mut output,
        )
        .unwrap();
        assert_eq!(config.device_name, "Office PC");
        assert_eq!(config.client_token, "new-test-token");
        assert!(!String::from_utf8(output)
            .unwrap()
            .contains("name for this device"));
    }

    #[test]
    fn test_blank_credentials_are_reprompted_in_order() {
        let file = TestConfig::new();
        std::fs::write(&file.0, "device_name = '  '\nclient_token = ''\n").unwrap();
        let mut output = Vec::new();
        let config = Config::load_from(
            &file.0,
            |_| Some("   ".into()),
            &mut Cursor::new(b" \nDesk\n\nnew-test-token\n"),
            &mut output,
        )
        .unwrap();
        assert_eq!(config.device_name, "Desk");
        assert_eq!(config.client_token, "new-test-token");
        let prompts = String::from_utf8(output).unwrap();
        assert!(prompts.contains("Device name cannot be empty"));
        assert!(prompts.contains("Client token cannot be empty"));
        assert!(
            prompts.rfind("name for this device").unwrap() < prompts.find("client token").unwrap()
        );
        let saved = Config::load_file(&file.0);
        assert_eq!(saved.device_name.as_deref(), Some("Desk"));
        assert_eq!(saved.client_token.as_deref(), Some("new-test-token"));
    }

    #[test]
    fn test_environment_credentials_skip_prompts_and_are_saved() {
        let file = TestConfig::new();
        let mut output = Vec::new();
        let config = Config::load_from(
            &file.0,
            |name| match name {
                "DEVICE_NAME" => Some("Env PC".into()),
                "CLIENT_TOKEN" => Some("env-test-token".into()),
                _ => None,
            },
            &mut Cursor::new(b""),
            &mut output,
        )
        .unwrap();
        assert!(output.is_empty());
        assert_eq!(config.device_name, "Env PC");
        assert_eq!(config.client_token, "env-test-token");
        let saved = Config::load_file(&file.0);
        assert_eq!(saved.device_name.as_deref(), Some("Env PC"));
        assert_eq!(saved.client_token.as_deref(), Some("env-test-token"));
    }

    #[test]
    fn test_missing_input_does_not_save_incomplete_setup() {
        let file = TestConfig::new();
        let error = Config::load_from(
            &file.0,
            |_| None,
            &mut Cursor::new(b"Desk\n"),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        assert!(!file.0.exists());
    }

    #[test]
    fn test_config_direct() {
        let config = Config {
            server_url: "ws://test:8080/ws/client".into(),
            client_token: "test-token".into(),
            device_name: "test-pc".into(),
            client_version: "1.0.0".into(),
            max_retry_delay_secs: 30,
            device_id: "dev-123".into(),
        };
        assert_eq!(config.server_url, "ws://test:8080/ws/client");
        assert_eq!(config.client_token, "test-token");
        assert_eq!(config.device_name, "test-pc");
        assert_eq!(config.client_version, "1.0.0");
        assert_eq!(config.max_retry_delay_secs, 30);
        assert_eq!(config.device_id, "dev-123");
    }

    #[test]
    fn test_config_default_version() {
        let config = Config {
            server_url: "ws://test:8080/ws/client".into(),
            client_token: "test-token".into(),
            device_name: "test-pc".into(),
            client_version: "0.1.0".into(),
            max_retry_delay_secs: 60,
            device_id: "dev-456".into(),
        };
        assert_eq!(config.client_version, "0.1.0");
        assert_eq!(config.max_retry_delay_secs, 60);
        assert_eq!(config.device_id, "dev-456");
    }

    #[test]
    fn test_config_path_default() {
        let path = Config::config_path_with_override(None);
        assert_eq!(path.file_name().unwrap(), "remote-claude-client.toml");
    }

    #[test]
    fn test_config_path_override() {
        let path = Config::config_path_with_override(Some("/tmp/test-client.toml".into()));
        assert_eq!(path, PathBuf::from("/tmp/test-client.toml"));
    }
}
