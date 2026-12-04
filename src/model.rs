use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A supported music platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Spotify,
    SoundCloud,
    Apple,
    Deezer,
    Local,
}

impl Provider {
    pub const ALL: [Provider; 5] = [
        Provider::Spotify,
        Provider::SoundCloud,
        Provider::Apple,
        Provider::Deezer,
        Provider::Local,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Provider::Spotify => "spotify",
            Provider::SoundCloud => "soundcloud",
            Provider::Apple => "apple",
            Provider::Deezer => "deezer",
            Provider::Local => "local",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Provider::Spotify => "Spotify",
            Provider::SoundCloud => "SoundCloud",
            Provider::Apple => "Apple",
            Provider::Deezer => "Deezer",
            Provider::Local => "Local",
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Provider {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "spotify" | "sp" => Ok(Provider::Spotify),
            "soundcloud" | "sound-cloud" | "sc" => Ok(Provider::SoundCloud),
            "apple" | "apple-music" | "itunes" | "apple-itunes" => Ok(Provider::Apple),
            "deezer" => Ok(Provider::Deezer),
            "local" | "file" | "files" => Ok(Provider::Local),
            other => Err(format!(
                "unknown provider '{other}' (expected spotify, soundcloud, apple, deezer or local)"
            )),
        }
    }
}

/// Search filter used by the CLI and the web API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderFilter {
    All,
    Spotify,
    SoundCloud,
    Apple,
    Deezer,
    Local,
}

impl ProviderFilter {
    pub const fn includes(self, provider: Provider) -> bool {
        match self {
            ProviderFilter::All => true,
            ProviderFilter::Spotify => matches!(provider, Provider::Spotify),
            ProviderFilter::SoundCloud => matches!(provider, Provider::SoundCloud),
            ProviderFilter::Apple => matches!(provider, Provider::Apple),
            ProviderFilter::Deezer => matches!(provider, Provider::Deezer),
            ProviderFilter::Local => matches!(provider, Provider::Local),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            ProviderFilter::All => "all",
            ProviderFilter::Spotify => "spotify",
            ProviderFilter::SoundCloud => "soundcloud",
            ProviderFilter::Apple => "apple",
            ProviderFilter::Deezer => "deezer",
            ProviderFilter::Local => "local",
        }
    }

    pub fn provider(self) -> Option<Provider> {
        match self {
            ProviderFilter::All => None,
            ProviderFilter::Spotify => Some(Provider::Spotify),
            ProviderFilter::SoundCloud => Some(Provider::SoundCloud),
            ProviderFilter::Apple => Some(Provider::Apple),
            ProviderFilter::Deezer => Some(Provider::Deezer),
            ProviderFilter::Local => Some(Provider::Local),
        }
    }
}

impl fmt::Display for ProviderFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderFilter {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "all" | "any" => Ok(ProviderFilter::All),
            "spotify" | "sp" => Ok(ProviderFilter::Spotify),
            "soundcloud" | "sound-cloud" | "sc" => Ok(ProviderFilter::SoundCloud),
            "apple" | "apple-music" | "itunes" | "apple-itunes" => Ok(ProviderFilter::Apple),
            "deezer" => Ok(ProviderFilter::Deezer),
            "local" | "file" | "files" => Ok(ProviderFilter::Local),
            other => Err(format!(
                "unknown provider '{other}' (expected all, spotify, soundcloud, apple, deezer or local)"
            )),
        }
    }
}

/// Provider-neutral track metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub provider: Provider,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artwork_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permalink_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    pub streamable: bool,
    pub explicit: bool,
}

impl Track {
    /// `m:ss`, or `h:mm:ss` for long tracks.
    pub fn duration_label(&self) -> String {
        duration_label(self.duration_ms)
    }
}

pub fn duration_label(duration_ms: u64) -> String {
    let total_seconds = duration_ms / 1000;
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Result of a combined provider search.
#[derive(Debug, Clone, Serialize)]
pub struct SearchResponse {
    pub query: String,
    pub results: Vec<Track>,
    pub warnings: Vec<String>,
    pub counts: BTreeMap<String, usize>,
}

/// How a resolved stream can be played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    /// Official 30-second Spotify preview (MP3/AAC URL).
    SpotifyPreview,
    /// Progressive audio stream (MP3/M4A/AAC/MP4/FLAC/OGG/WAV).
    Progressive,
    /// HLS stream. Browser support varies; VLC/mpv/Safari work.
    Hls,
    /// Embed player. This is not a raw audio URL.
    Embed,
}

impl StreamKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            StreamKind::SpotifyPreview => "spotify_preview",
            StreamKind::Progressive => "progressive",
            StreamKind::Hls => "hls",
            StreamKind::Embed => "embed",
        }
    }
}

/// A resolved, time-limited media URL.
#[derive(Debug, Clone, Serialize)]
pub struct StreamInfo {
    pub provider: Provider,
    pub track_id: String,
    pub url: String,
    pub kind: StreamKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_in_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Provider availability, shown in the UI and `spoof providers`.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderStatus {
    pub configured: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub providers: BTreeMap<String, ProviderStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_formatting() {
        assert_eq!(duration_label(0), "0:00");
        assert_eq!(duration_label(5_000), "0:05");
        assert_eq!(duration_label(65_000), "1:05");
        assert_eq!(duration_label(3_661_000), "1:01:01");
    }

    #[test]
    fn provider_parsing() {
        assert_eq!("SC".parse::<Provider>().unwrap(), Provider::SoundCloud);
        assert_eq!("spotify".parse::<Provider>().unwrap(), Provider::Spotify);
        assert_eq!("itunes".parse::<Provider>().unwrap(), Provider::Apple);
        assert_eq!("deezer".parse::<Provider>().unwrap(), Provider::Deezer);
        assert_eq!("local".parse::<Provider>().unwrap(), Provider::Local);
        assert_eq!(
            "all".parse::<ProviderFilter>().unwrap(),
            ProviderFilter::All
        );
    }
}
