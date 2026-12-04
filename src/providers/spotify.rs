use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::{Client, Response, StatusCode};
use serde::Deserialize;
use tracing::debug;

use crate::error::AppError;
use crate::model::{Provider, StreamInfo, StreamKind, Track};

const API_BASE: &str = "https://api.spotify.com/v1";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";

/// Spotify Web API client using the client-credentials flow.
///
/// This grants metadata access and, for tracks where Spotify still publishes
/// one, the official 30-second `preview_url`. Full-track playback requires a
/// user-authorized Spotify player and is intentionally out of scope.
pub struct SpotifyClient {
    http: Client,
    client_id: String,
    client_secret: String,
    token: Mutex<Option<CachedToken>>,
}

struct CachedToken {
    access_token: String,
    expires_at: Instant,
}

impl SpotifyClient {
    pub fn new(http: Client, client_id: String, client_secret: String) -> Self {
        Self {
            http,
            client_id,
            client_secret,
            token: Mutex::new(None),
        }
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Track>, AppError> {
        let limit = limit.clamp(1, 50).to_string();
        let response = self
            .get_authorized(
                &format!("{API_BASE}/search"),
                &[("q", query), ("type", "track"), ("limit", limit.as_str())],
            )
            .await?;

        let response = ensure_success(response, "Spotify").await?;
        let body: SpotifySearchResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Spotify search returned invalid JSON: {error}"))
        })?;

        Ok(body
            .tracks
            .items
            .into_iter()
            .filter_map(map_track)
            .collect())
    }

    pub async fn track(&self, id: &str) -> Result<SpotifyTrack, AppError> {
        validate_spotify_id(id)?;
        let response = self
            .get_authorized(&format!("{API_BASE}/tracks/{id}"), &[])
            .await?;
        let response = ensure_success(response, "Spotify").await?;
        response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Spotify track returned invalid JSON: {error}"))
        })
    }

    pub async fn stream(&self, id: &str) -> Result<StreamInfo, AppError> {
        let track = self.track(id).await?;
        let Some(preview_url) = track.preview_url.filter(|url| !url.is_empty()) else {
            return Err(AppError::NoPreview {
                provider: "Spotify",
                track_id: id.to_string(),
                permalink: track.external_urls.spotify,
            });
        };

        Ok(StreamInfo {
            provider: Provider::Spotify,
            track_id: id.to_string(),
            url: preview_url,
            kind: StreamKind::SpotifyPreview,
            expires_in_seconds: Some(3600),
            note: Some(
                "Official 30-second Spotify preview. Full playback stays inside Spotify."
                    .to_string(),
            ),
        })
    }

    async fn get_authorized(
        &self,
        url: &str,
        query: &[(&str, &str)],
    ) -> Result<Response, AppError> {
        let token = self.access_token().await?;
        let response = self
            .http
            .get(url)
            .bearer_auth(&token)
            .query(query)
            .send()
            .await?;

        if response.status() == StatusCode::UNAUTHORIZED {
            debug!("Spotify token rejected; refreshing once");
            self.invalidate_token();
            let token = self.access_token().await?;
            return Ok(self
                .http
                .get(url)
                .bearer_auth(token)
                .query(query)
                .send()
                .await?);
        }

        Ok(response)
    }

    async fn access_token(&self) -> Result<String, AppError> {
        if let Some(token) = self.cached_token() {
            return Ok(token);
        }

        let response = self
            .http
            .post(TOKEN_URL)
            .basic_auth(&self.client_id, Some(&self.client_secret))
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Upstream {
                provider: "Spotify",
                status: Some(status.as_u16()),
                message: format!(
                    "client-credentials token request failed: {}",
                    extract_error(&body)
                ),
            });
        }

        let body: TokenResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Spotify token response was invalid: {error}"))
        })?;

        let ttl = body.expires_in.unwrap_or(3600).saturating_sub(60).max(30);
        let cached = CachedToken {
            access_token: body.access_token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        };
        *self
            .token
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(cached);

        Ok(body.access_token)
    }

    fn cached_token(&self) -> Option<String> {
        let guard = self
            .token
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .filter(|token| token.expires_at > Instant::now())
            .map(|token| token.access_token.clone())
    }

    fn invalidate_token(&self) {
        *self
            .token
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

async fn ensure_success(response: Response, provider: &'static str) -> Result<Response, AppError> {
    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = response.text().await.unwrap_or_default();
    let mut message = extract_error(&body);
    if let Some(retry_after) = retry_after {
        message.push_str(&format!(" (retry after {retry_after}s)"));
    }

    Err(AppError::Upstream {
        provider,
        status: Some(status.as_u16()),
        message,
    })
}

fn extract_error(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(message) = value
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(serde_json::Value::as_str)
        {
            return message.to_string();
        }
        if let Some(message) = value.get("error_description").and_then(|v| v.as_str()) {
            return message.to_string();
        }
        if let Some(message) = value.get("error").and_then(|v| v.as_str()) {
            return message.to_string();
        }
    }

    let trimmed = body.trim();
    if trimmed.is_empty() {
        "empty error response".to_string()
    } else {
        trimmed.chars().take(300).collect()
    }
}

fn validate_spotify_id(id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || !id
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    {
        return Err(AppError::Config(format!("invalid Spotify track id '{id}'")));
    }
    Ok(())
}

fn map_track(track: SpotifyTrack) -> Option<Track> {
    let id = track.id?;
    let artist = if track.artists.is_empty() {
        "Unknown artist".to_string()
    } else {
        track
            .artists
            .iter()
            .map(|artist| artist.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let album = track.album.as_ref().map(|album| album.name.clone());
    let artwork_url = track
        .album
        .as_ref()
        .and_then(|album| pick_image(&album.images));
    let preview_url = track.preview_url.filter(|url| !url.is_empty());

    Some(Track {
        id,
        provider: Provider::Spotify,
        title: track.name,
        artist,
        album,
        duration_ms: track.duration_ms,
        artwork_url,
        permalink_url: track.external_urls.spotify,
        streamable: preview_url.is_some(),
        preview_url,
        explicit: track.explicit,
    })
}

fn pick_image(images: &[SpotifyImage]) -> Option<String> {
    images
        .iter()
        .max_by_key(|image| image.width.unwrap_or(0))
        .or_else(|| images.first())
        .map(|image| image.url.clone())
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct SpotifySearchResponse {
    tracks: SpotifyPaged,
}

#[derive(Debug, Deserialize)]
struct SpotifyPaged {
    #[serde(default)]
    items: Vec<SpotifyTrack>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyTrack {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub artists: Vec<SpotifyArtist>,
    #[serde(default)]
    pub album: Option<SpotifyAlbum>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub external_urls: SpotifyExternalUrls,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub is_playable: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyArtist {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyAlbum {
    pub name: String,
    #[serde(default)]
    pub images: Vec<SpotifyImage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyImage {
    pub url: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SpotifyExternalUrls {
    #[serde(default)]
    pub spotify: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH_FIXTURE: &str = include_str!("../../tests/fixtures/spotify_search.json");

    #[test]
    fn maps_search_results() {
        let body: SpotifySearchResponse = serde_json::from_str(SEARCH_FIXTURE).unwrap();
        let tracks: Vec<Track> = body
            .tracks
            .items
            .into_iter()
            .filter_map(map_track)
            .collect();

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(tracks[0].title, "Never Gonna Give You Up");
        assert_eq!(tracks[0].artist, "Rick Astley");
        assert_eq!(
            tracks[0].album.as_deref(),
            Some("Whenever You Need Somebody")
        );
        assert_eq!(tracks[0].duration_ms, 213_573);
        assert!(tracks[0].preview_url.is_some());
        assert!(tracks[0].streamable);
        assert_eq!(
            tracks[0].artwork_url.as_deref(),
            Some("https://i.scdn.co/image/large")
        );
    }

    #[test]
    fn extracts_spotify_error_message() {
        let body = r#"{"error":{"status":401,"message":"The access token expired"}}"#;
        assert_eq!(extract_error(body), "The access token expired");
    }

    #[test]
    fn rejects_bad_ids() {
        assert!(validate_spotify_id("abc123").is_ok());
        assert!(validate_spotify_id("../etc/passwd").is_err());
        assert!(validate_spotify_id("").is_err());
    }
}

/// Spotify `open.spotify.com/oembed` response. Public/no-auth but limited:
/// it is not a full Spotify search/metadata API and not a raw audio stream.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct SpotifyOEmbed {
    #[serde(default)]
    pub html: String,
    #[serde(default)]
    pub iframe_url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub provider_name: Option<String>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

impl SpotifyOEmbed {
    pub fn embed_url(&self, id: &str) -> String {
        self.iframe_url
            .clone()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| spotify_embed_url(id))
    }
}

pub fn spotify_embed_url(id: &str) -> String {
    format!("https://open.spotify.com/embed/track/{id}")
}

/// Fetch Spotify oEmbed without a Spotify API token. This does not authorize
/// raw audio extraction and only works for public track IDs.
pub async fn oembed(http: &Client, id: &str) -> Result<SpotifyOEmbed, AppError> {
    validate_spotify_id(id)?;
    let response = http
        .get("https://open.spotify.com/oembed")
        .query(&[("url", format!("spotify:track:{id}"))])
        .send()
        .await?;

    let response = ensure_success(response, "Spotify").await?;
    response.json().await.map_err(|error| {
        AppError::InvalidResponse(format!("Spotify oEmbed returned invalid JSON: {error}"))
    })
}
