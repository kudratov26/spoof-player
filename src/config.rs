use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use directories::BaseDirs;
use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// On-disk representation. Every field is optional so a partial config works.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileConfig {
    #[serde(default)]
    pub spotify: SpotifyConfig,
    #[serde(default)]
    pub soundcloud: SoundCloudConfig,
    #[serde(default)]
    pub local: LocalConfig,
    #[serde(default)]
    pub server: ServerConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalConfig {
    #[serde(default)]
    pub music_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpotifyConfig {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SoundCloudConfig {
    #[serde(default)]
    pub client_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default = "default_rate_limit_per_minute")]
    pub rate_limit_per_minute: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            auth_token: None,
            rate_limit_per_minute: default_rate_limit_per_minute(),
        }
    }
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

fn default_port() -> u16 {
    8787
}

fn default_rate_limit_per_minute() -> u64 {
    120
}

/// Effective configuration after merging the file and environment variables.
#[derive(Debug, Clone)]
pub struct Config {
    pub spotify_client_id: Option<String>,
    pub spotify_client_secret: Option<String>,
    pub soundcloud_client_id: Option<String>,
    pub local_music_dir: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    pub auth_token: Option<String>,
    pub rate_limit_per_minute: u64,
    pub path: PathBuf,
}

impl Config {
    pub fn load(explicit_path: Option<&Path>) -> Result<Self, AppError> {
        let path = explicit_path
            .map(Path::to_path_buf)
            .unwrap_or_else(default_config_path);

        let file = if path.exists() {
            let text = fs::read_to_string(&path).map_err(|error| {
                AppError::Config(format!("cannot read {}: {error}", path.display()))
            })?;
            toml::from_str::<FileConfig>(&text).map_err(|error| {
                AppError::Config(format!("cannot parse {}: {error}", path.display()))
            })?
        } else {
            FileConfig::default()
        };

        let mut config = Self::from_file(file, path);
        config.apply_env();
        Ok(config)
    }

    fn from_file(file: FileConfig, path: PathBuf) -> Self {
        let host = non_empty(Some(file.server.host)).unwrap_or_else(default_host);
        let port = if file.server.port == 0 {
            default_port()
        } else {
            file.server.port
        };

        Self {
            spotify_client_id: non_empty(file.spotify.client_id),
            spotify_client_secret: non_empty(file.spotify.client_secret),
            soundcloud_client_id: non_empty(file.soundcloud.client_id),
            local_music_dir: file.local.music_dir.and_then(non_empty_path),
            host,
            port,
            auth_token: non_empty(file.server.auth_token),
            rate_limit_per_minute: file.server.rate_limit_per_minute,
            path,
        }
    }

    fn apply_env(&mut self) {
        if let Some(value) = env_non_empty("SPOTIFY_CLIENT_ID") {
            self.spotify_client_id = Some(value);
        }
        if let Some(value) = env_non_empty("SPOTIFY_CLIENT_SECRET") {
            self.spotify_client_secret = Some(value);
        }
        if let Some(value) = env_non_empty("SOUNDCLOUD_CLIENT_ID") {
            self.soundcloud_client_id = Some(value);
        }
        if let Some(value) = env_non_empty("SPOOF_HOST") {
            self.host = value;
        }
        if let Some(value) = env_non_empty("SPOOF_PORT") {
            if let Ok(port) = value.parse::<u16>() {
                if port > 0 {
                    self.port = port;
                }
            }
        }
        if let Some(value) = env_non_empty("LOCAL_MUSIC_DIR") {
            self.local_music_dir = Some(PathBuf::from(value));
        }
        if let Some(value) = env_non_empty("SPOOF_LOCAL_MUSIC_DIR") {
            self.local_music_dir = Some(PathBuf::from(value));
        }
        if let Some(value) = env_non_empty("SPOOF_AUTH_TOKEN") {
            self.auth_token = Some(value);
        }
        if let Some(value) = env_non_empty("SPOOF_RATE_LIMIT_PER_MINUTE") {
            if let Ok(rate) = value.parse::<u64>() {
                self.rate_limit_per_minute = rate;
            }
        }
    }

    pub fn spotify_configured(&self) -> bool {
        self.spotify_client_id.is_some() && self.spotify_client_secret.is_some()
    }

    pub fn soundcloud_configured(&self) -> bool {
        self.soundcloud_client_id.is_some()
    }

    /// A TOML view that never prints full credentials.
    pub fn redacted_toml(&self) -> Result<String, AppError> {
        let file = FileConfig {
            spotify: SpotifyConfig {
                client_id: redact(self.spotify_client_id.as_deref()),
                client_secret: redact(self.spotify_client_secret.as_deref()),
            },
            soundcloud: SoundCloudConfig {
                client_id: redact(self.soundcloud_client_id.as_deref()),
            },
            local: LocalConfig {
                music_dir: self.local_music_dir.clone(),
            },
            server: ServerConfig {
                host: self.host.clone(),
                port: self.port,
                auth_token: redact(self.auth_token.as_deref()),
                rate_limit_per_minute: self.rate_limit_per_minute,
            },
        };
        toml::to_string_pretty(&file)
            .map_err(|error| AppError::Config(format!("cannot serialize config: {error}")))
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim().to_string();
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    })
}

fn non_empty_path(path: PathBuf) -> Option<PathBuf> {
    let path = path.to_string_lossy().trim().to_string();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

fn env_non_empty(name: &str) -> Option<String> {
    env::var(name).ok().and_then(|value| {
        let value = value.trim().to_string();
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    })
}

fn redact(value: Option<&str>) -> Option<String> {
    value.map(|value| {
        let chars: Vec<char> = value.chars().collect();
        if chars.len() <= 8 {
            "***".to_string()
        } else {
            let head: String = chars.iter().take(4).collect();
            let tail: String = chars
                .iter()
                .rev()
                .take(2)
                .copied()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            format!("{head}…{tail}")
        }
    })
}

pub fn default_config_path() -> PathBuf {
    if let Some(base) = BaseDirs::new() {
        base.config_dir().join("spoof-player").join("config.toml")
    } else {
        PathBuf::from("config.toml")
    }
}

pub const CONFIG_TEMPLATE: &str = r#"# spoof-player configuration
#
# Credentials are read from this file or from environment variables.
# Environment variables win over values in this file.
#
# Spotify (metadata + official 30-second previews):
#   1. Open https://developer.spotify.com/dashboard
#   2. Create an app (any redirect URI works for client-credentials use)
#   3. Copy the Client ID and Client Secret below.
#
# SoundCloud (metadata + public/progressive streams):
#   SoundCloud's public API requires an application client_id.
#   Register an app at https://developers.soundcloud.com/ if registration
#   is available in your region, then paste the client_id below.
#   Never commit real credentials.

[spotify]
client_id = ""
client_secret = ""

[soundcloud]
client_id = ""

# Local audio (no provider auth; only serve files you have rights to use)
[local]
music_dir = ""

[server]
host = "127.0.0.1"
port = 8787
# For hosted/shared mode, set a strong token. Friends must send Bearer <token>.
auth_token = ""
# Per-key requests/minute; 0 disables rate limiting.
rate_limit_per_minute = 120
"#;

/// Writes the commented template. Returns the path written.
pub fn write_template(path: &Path, force: bool) -> Result<PathBuf, AppError> {
    if path.exists() && !force {
        return Err(AppError::Config(format!(
            "{} already exists (use --force to overwrite)",
            path.display()
        )));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| {
                AppError::Config(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
    }
    fs::write(path, CONFIG_TEMPLATE)
        .map_err(|error| AppError::Config(format!("cannot write {}: {error}", path.display())))?;
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_uses_defaults() {
        let file: FileConfig = toml::from_str(
            r#"
            [spotify]
            client_id = "abc"
            "#,
        )
        .unwrap();
        let config = Config::from_file(file, PathBuf::from("test.toml"));
        assert_eq!(config.spotify_client_id.as_deref(), Some("abc"));
        assert_eq!(config.spotify_client_secret, None);
        assert!(!config.spotify_configured());
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.port, 8787);
    }

    #[test]
    fn empty_values_are_ignored() {
        let file: FileConfig = toml::from_str(
            r#"
            [spotify]
            client_id = "  "
            client_secret = ""
            "#,
        )
        .unwrap();
        let config = Config::from_file(file, PathBuf::from("test.toml"));
        assert_eq!(config.spotify_client_id, None);
        assert!(!config.spotify_configured());
    }

    #[test]
    fn redaction_hides_secrets() {
        assert_eq!(redact(Some("short")), Some("***".to_string()));
        assert_eq!(redact(Some("abcdefghijkl")), Some("abcd…kl".to_string()));
        assert_eq!(redact(None), None);
    }

    #[test]
    fn template_round_trips() {
        let file: FileConfig = toml::from_str(CONFIG_TEMPLATE).unwrap();
        assert_eq!(file.server.port, 8787);
        let config = Config::from_file(file, PathBuf::from("test.toml"));
        assert!(!config.spotify_configured());
        assert!(!config.soundcloud_configured());
    }
}
