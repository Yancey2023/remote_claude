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
    pub fn load_at(
        path: Option<PathBuf>,
        server: Option<String>,
        name: Option<String>,
    ) -> io::Result<Self> {
        let path = path.unwrap_or_else(Self::config_path);
        if !path.exists() && env::var("CONFIG_PATH").is_err() && path == Self::config_path() {
            Self::migrate_to(&path)?;
        }
        if server.is_some() || name.is_some() {
            let mut file = Self::load_file(&path)?;
            if let Some(server) = server {
                file.server_url = Some(server);
            }
            if let Some(name) = name {
                file.device_name = Some(name);
            }
            Self::save_file(&path, &file)?;
        }
        Self::load_from(
            &path,
            |name| env::var(name).ok(),
            &mut io::stdin().lock(),
            &mut io::stderr().lock(),
        )
    }

    pub fn reset_credentials(path: Option<PathBuf>) -> io::Result<()> {
        let path = path.unwrap_or_else(Self::config_path);
        if !path.exists() && env::var("CONFIG_PATH").is_err() && path == Self::config_path() {
            Self::migrate_to(&path)?;
        }
        let mut file = Self::load_file(&path)?;
        file.device_name = None;
        file.client_token = None;
        Self::save_file(&path, &file)
    }

    pub fn describe(path: Option<PathBuf>) -> io::Result<String> {
        let path = path.unwrap_or_else(Self::config_path);
        let file = Self::load_file(&path)?;
        Ok(format!(
            "Config: {}\nServer: {}\nDevice name: {}\nDevice ID: {}\nToken: {}",
            path.display(),
            file.server_url.as_deref().unwrap_or("(unset)"),
            file.device_name.as_deref().unwrap_or("(unset)"),
            file.device_id.as_deref().unwrap_or("(unset)"),
            if file.client_token.is_some() {
                "(configured)"
            } else {
                "(unset)"
            }
        ))
    }

    fn load_from(
        path: &PathBuf,
        get_env: impl Fn(&str) -> Option<String>,
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> io::Result<Self> {
        let mut file_config = Self::load_file(path)?;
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
            Self::save_file(path, &file_config)?;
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
        directories::ProjectDirs::from("cn", "remote-claude", "remote-claude")
            .map(|dirs| dirs.config_dir().join("remote-claude-client.toml"))
            .unwrap_or_else(|| PathBuf::from("config/remote-claude-client.toml"))
    }

    fn migrate_to(new_path: &PathBuf) -> io::Result<()> {
        let exe_dir = env::current_exe()?
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        for old_path in [
            exe_dir.join("config/remote-claude-client.toml"),
            exe_dir.join("config/desktop-client.toml"),
        ] {
            if old_path.is_file() && old_path != *new_path {
                let config = Self::load_file(&old_path)?;
                Self::save_file(new_path, &config)?;
                warn!(from=%old_path.display(), to=%new_path.display(), "copied legacy config; original retained");
                break;
            }
        }
        Ok(())
    }

    fn load_file(path: &PathBuf) -> io::Result<ConfigFile> {
        match std::fs::read_to_string(path) {
            Ok(content) => toml::from_str(&content)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ConfigFile::default()),
            Err(error) => Err(error),
        }
    }

    fn save_file(path: &PathBuf, config: &ConfigFile) -> io::Result<()> {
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
        let content = toml::to_string_pretty(config).map_err(io::Error::other)?;
        file.write_all(content.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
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

        let saved = Config::load_file(&file.0).unwrap();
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
        let saved = Config::load_file(&file.0).unwrap();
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
        let saved = Config::load_file(&file.0).unwrap();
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

#[cfg(test)]
mod atomic_tests {
    use super::*;
    #[test]
    fn resetting_credentials_preserves_device_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        Config::save_file(
            &path,
            &ConfigFile {
                device_id: Some("stable-id".into()),
                device_name: Some("old-name".into()),
                client_token: Some("old-token".into()),
                ..Default::default()
            },
        )
        .unwrap();
        Config::reset_credentials(Some(path.clone())).unwrap();
        let config = Config::load_from(
            &path,
            |_| None,
            &mut std::io::Cursor::new(b"new-name\nnew-token\n"),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(config.device_id, "stable-id");
        assert_eq!(config.device_name, "new-name");
        assert_eq!(config.client_token, "new-token");
    }
    #[test]
    fn corrupted_config_is_reported_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "invalid = [").unwrap();
        assert!(Config::load_from(
            &path,
            |_| None,
            &mut std::io::Cursor::new(b"name\ntoken\n"),
            &mut Vec::new()
        )
        .is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "invalid = [");
    }
    #[test]
    fn atomic_save_replaces_without_exposing_token_in_description() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let file = ConfigFile {
            device_name: Some("Desk".into()),
            client_token: Some("do-not-print-this-secret".into()),
            device_id: Some("stable-device".into()),
            ..Default::default()
        };
        Config::save_file(&path, &file).unwrap();
        Config::save_file(&path, &file).unwrap();
        assert_eq!(
            Config::load_file(&path).unwrap().device_id.as_deref(),
            Some("stable-device")
        );
        let description = Config::describe(Some(path)).unwrap();
        assert!(description.contains("Desk"));
        assert!(!description.contains("do-not-print-this-secret"));
    }
}
