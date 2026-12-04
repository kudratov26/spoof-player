use reqwest::{Client, Response};
use serde::Deserialize;

use crate::error::AppError;
use crate::model::{Provider, StreamInfo, StreamKind, Track};

const API_BASE: &str = "https://api.deezer.com";

/// Deezer public read-only API client.
///
/// Deezer's basic search endpoints do not require an API key for read-only
/// metadata. `preview` is a 30-second MP3. Full playback requires Deezer's own
/// player/licensing rules; this client does not extract full songs.
pub struct DeezerClient {
    http: Client,
}

impl DeezerClient {
    pub fn new(http: Client) -> Self {
        Self { http }
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Track>, AppError> {
        let limit = limit.clamp(1, 100).to_string();
        let response = self
            .http
            .get(format!("{API_BASE}/search"))
            .query(&[("q", query), ("limit", limit.as_str())])
            .send()
            .await?;

        let response = ensure_success(response).await?;
        let body: DeezerSearchResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Deezer search returned invalid JSON: {error}"))
        })?;

        Ok(body.data.into_iter().filter_map(map_track).collect())
    }

    pub async fn stream(&self, id: &str) -> Result<StreamInfo, AppError> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(AppError::Config(format!(
                "invalid Deezer track id '{id}' (expected a numeric id)"
            )));
        }

        let response = self
            .http
            .get(format!("{API_BASE}/track/{id}"))
            .send()
            .await?;
        let response = ensure_success(response).await?;
        let track: DeezerTrack = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Deezer track returned invalid JSON: {error}"))
        })?;

        let preview_url = track
            .preview
            .clone()
            .filter(|url| !url.is_empty())
            .ok_or_else(|| AppError::NoPreview {
                provider: "Deezer",
                track_id: id.to_string(),
                permalink: track.link.clone(),
            })?;

        Ok(StreamInfo {
            provider: Provider::Deezer,
            track_id: id.to_string(),
            url: preview_url,
            kind: StreamKind::Progressive,
            expires_in_seconds: None,
            note: Some("Deezer 30-second preview. Full playback stays inside Deezer.".to_string()),
        })
    }
}

async fn ensure_success(response: Response) -> Result<Response, AppError> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    Err(AppError::Upstream {
        provider: "Deezer",
        status: Some(status.as_u16()),
        message: extract_error(&body),
    })
}

fn extract_error(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(message) = value
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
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

fn map_track(track: DeezerTrack) -> Option<Track> {
    if track.id == 0 {
        return None;
    }

    let preview_url = track.preview.filter(|url| !url.is_empty());
    let artwork_url = track
        .album
        .as_ref()
        .and_then(|album| album.cover_medium.clone().or_else(|| album.cover.clone()))
        .filter(|url| !url.is_empty())
        .or_else(|| artwork_from_md5(track.md5_image.as_deref()));
    let album_name = track.album.as_ref().and_then(|album| album.title.clone());

    Some(Track {
        id: track.id.to_string(),
        provider: Provider::Deezer,
        title: if track.title.is_empty() {
            "Untitled".to_string()
        } else {
            track.title
        },
        artist: track
            .artist
            .and_then(|artist| artist.name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Unknown artist".to_string()),
        album: album_name.filter(|name| !name.is_empty()),
        duration_ms: track.duration.unwrap_or(0) * 1000,
        artwork_url,
        permalink_url: track.link.filter(|url| !url.is_empty()),
        streamable: track.readable.unwrap_or(false) && preview_url.is_some(),
        preview_url,
        explicit: track.explicit_lyrics.unwrap_or(false),
    })
}

fn artwork_from_md5(md5: Option<&str>) -> Option<String> {
    md5.filter(|value| !value.is_empty()).map(|value| {
        format!("https://cdn-images.dzcdn.net/images/cover/{value}/250x250-000000-80-0-0.jpg")
    })
}

#[derive(Debug, Deserialize)]
struct DeezerSearchResponse {
    #[serde(default)]
    data: Vec<DeezerTrack>,
}

#[derive(Debug, Clone, Deserialize)]
struct DeezerTrack {
    id: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    duration: Option<u64>,
    #[serde(default)]
    readable: Option<bool>,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    md5_image: Option<String>,
    #[serde(default)]
    explicit_lyrics: Option<bool>,
    #[serde(default)]
    artist: Option<DeezerArtist>,
    #[serde(default)]
    album: Option<DeezerAlbum>,
}

#[derive(Debug, Clone, Deserialize)]
struct DeezerArtist {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct DeezerAlbum {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    cover_medium: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_deezer_track() {
        let json = r#"{
            "data": [{
                "id": 44997281,
                "title": "Never Gonna Give You Up",
                "link": "https://www.deezer.com/track/44997281",
                "duration": 288,
                "readable": true,
                "preview": "https://cdnt-preview.dzcdn.net/preview.mp3",
                "md5_image": "abc",
                "artist": { "name": "Rick Astley" },
                "album": { "title": "Whenever You Need Somebody", "cover": "https://cdn-images.dzcdn.net/cover.jpg" }
            }]
        }"#;
        let body: DeezerSearchResponse = serde_json::from_str(json).unwrap();
        let track = map_track(body.data.into_iter().next().unwrap()).unwrap();
        assert_eq!(track.provider, Provider::Deezer);
        assert_eq!(track.id, "44997281");
        assert_eq!(track.duration_ms, 288_000);
        assert!(track.streamable);
    }
}
