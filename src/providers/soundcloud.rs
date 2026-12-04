use reqwest::{Client, Response, StatusCode, Url};
use serde::Deserialize;
use tracing::debug;

use crate::error::AppError;
use crate::model::{Provider, StreamInfo, StreamKind, Track};

const API_BASE: &str = "https://api-v2.soundcloud.com";

/// SoundCloud public API client.
///
/// A `client_id` from a SoundCloud developer application is required. The
/// client uses the public v2 search and track endpoints, then asks the API for
/// a progressive (or HLS) transcoding. Tracks that require SoundCloud Go+ or
/// are blocked in the listener's region will fail with a clear error instead of
/// being downloaded.
pub struct SoundCloudClient {
    http: Client,
    client_id: String,
}

impl SoundCloudClient {
    pub fn new(http: Client, client_id: String) -> Self {
        Self { http, client_id }
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Track>, AppError> {
        let limit = limit.clamp(1, 50).to_string();
        let response = self
            .http
            .get(format!("{API_BASE}/search/tracks"))
            .query(&[
                ("q", query),
                ("client_id", self.client_id.as_str()),
                ("limit", limit.as_str()),
                ("offset", "0"),
                ("linked_partitioning", "1"),
                ("app_locale", "en"),
            ])
            .send()
            .await?;

        let response = ensure_success(response).await?;
        let body: SoundCloudSearchResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("SoundCloud search returned invalid JSON: {error}"))
        })?;

        Ok(body.collection.into_iter().filter_map(map_track).collect())
    }

    pub async fn track(&self, id: &str) -> Result<SoundCloudTrack, AppError> {
        validate_soundcloud_id(id)?;
        let response = self
            .http
            .get(format!("{API_BASE}/tracks/{id}"))
            .query(&[("client_id", self.client_id.as_str())])
            .send()
            .await?;

        let response = ensure_success(response).await?;
        response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("SoundCloud track returned invalid JSON: {error}"))
        })
    }

    pub async fn stream(&self, id: &str) -> Result<StreamInfo, AppError> {
        let track = self.track(id).await?;

        if track.policy.as_deref() == Some("BLOCK") {
            return Err(AppError::NoPreview {
                provider: "SoundCloud",
                track_id: id.to_string(),
                permalink: track.permalink_url,
            });
        }

        let Some((transcoding, kind)) = pick_transcoding(&track) else {
            return Err(AppError::NoPreview {
                provider: "SoundCloud",
                track_id: id.to_string(),
                permalink: track.permalink_url,
            });
        };

        let mut url = Url::parse(&transcoding.url).map_err(|error| {
            AppError::InvalidResponse(format!("SoundCloud transcoding URL was invalid: {error}"))
        })?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("client_id", &self.client_id);
            if let Some(authorization) = track
                .track_authorization
                .as_deref()
                .filter(|value| !value.is_empty())
            {
                pairs.append_pair("track_authorization", authorization);
            }
        }

        debug!(%url, "resolving SoundCloud transcoding");
        let response = self.http.get(url).send().await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            let hint = if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                " SoundCloud rejected the stream; the track may require Go+, be region-blocked, or the client_id may be invalid."
            } else {
                ""
            };
            return Err(AppError::Upstream {
                provider: "SoundCloud",
                status: Some(status.as_u16()),
                message: format!("{}{hint}", extract_error(&body)),
            });
        }

        let resolved: TranscodingResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!(
                "SoundCloud transcoding response was invalid: {error}"
            ))
        })?;

        let note = match kind {
            StreamKind::Progressive => Some(
                "SoundCloud progressive stream. Playback depends on the track's permissions."
                    .to_string(),
            ),
            StreamKind::Hls => Some(
                "SoundCloud HLS stream. Safari, VLC and mpv can play it; most browsers cannot."
                    .to_string(),
            ),
            StreamKind::SpotifyPreview | StreamKind::Embed => None,
        };

        Ok(StreamInfo {
            provider: Provider::SoundCloud,
            track_id: id.to_string(),
            url: resolved.url,
            kind,
            expires_in_seconds: None,
            note,
        })
    }
}

async fn ensure_success(response: Response) -> Result<Response, AppError> {
    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    let hint = if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        " Check SOUNDCLOUD_CLIENT_ID and the track's availability."
    } else if status == StatusCode::NOT_FOUND {
        " The track may have been removed or is not public."
    } else {
        ""
    };

    Err(AppError::Upstream {
        provider: "SoundCloud",
        status: Some(status.as_u16()),
        message: format!("{}{hint}", extract_error(&body)),
    })
}

fn extract_error(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(message) = value.get("error").and_then(|v| v.as_str()) {
            return message.to_string();
        }
        if let Some(message) = value.get("message").and_then(|v| v.as_str()) {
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

fn validate_soundcloud_id(id: &str) -> Result<(), AppError> {
    if id.is_empty() || !id.chars().all(|character| character.is_ascii_digit()) {
        return Err(AppError::Config(format!(
            "invalid SoundCloud track id '{id}' (expected a numeric id)"
        )));
    }
    Ok(())
}

fn map_track(track: SoundCloudTrack) -> Option<Track> {
    if track.id == 0 {
        return None;
    }

    let artist = track
        .user
        .as_ref()
        .and_then(|user| user.username.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unknown artist".to_string());
    let artwork_url = track
        .artwork_url
        .clone()
        .filter(|url| !url.is_empty())
        .or_else(|| {
            track
                .user
                .as_ref()
                .and_then(|user| user.avatar_url.clone())
                .filter(|url| !url.is_empty())
        });
    let blocked =
        track.policy.as_deref() == Some("BLOCK") || track.access.as_deref() == Some("blocked");
    let streamable = track.streamable.unwrap_or(false) && !blocked;

    Some(Track {
        id: track.id.to_string(),
        provider: Provider::SoundCloud,
        title: if track.title.is_empty() {
            "Untitled".to_string()
        } else {
            track.title
        },
        artist,
        album: None,
        duration_ms: track.duration.unwrap_or(0),
        artwork_url,
        permalink_url: track.permalink_url,
        preview_url: None,
        streamable,
        explicit: false,
    })
}

fn pick_transcoding(track: &SoundCloudTrack) -> Option<(&SoundCloudTranscoding, StreamKind)> {
    let transcodings = track.media.as_ref()?.transcodings.as_slice();
    if transcodings.is_empty() {
        return None;
    }

    let mut progressive: Option<(&SoundCloudTranscoding, u8)> = None;
    let mut hls: Option<(&SoundCloudTranscoding, u8)> = None;

    for transcoding in transcodings {
        let protocol = transcoding
            .format
            .as_ref()
            .and_then(|format| format.protocol.as_deref())
            .unwrap_or_default();
        let score = transcoding_score(transcoding);
        match protocol {
            "progressive" if progressive.map(|(_, best)| score > best).unwrap_or(true) => {
                progressive = Some((transcoding, score));
            }
            "hls" if hls.map(|(_, best)| score > best).unwrap_or(true) => {
                hls = Some((transcoding, score));
            }
            _ => {}
        }
    }

    progressive
        .map(|(transcoding, _)| (transcoding, StreamKind::Progressive))
        .or_else(|| hls.map(|(transcoding, _)| (transcoding, StreamKind::Hls)))
}

fn transcoding_score(transcoding: &SoundCloudTranscoding) -> u8 {
    let preset = transcoding
        .preset
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = transcoding
        .format
        .as_ref()
        .and_then(|format| format.mime_type.as_deref())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if preset.contains("mp3") || mime.contains("mpeg") {
        3
    } else if preset.contains("aac") || mime.contains("mp4") || mime.contains("aac") {
        2
    } else {
        1
    }
}

#[derive(Debug, Deserialize)]
struct SoundCloudSearchResponse {
    #[serde(default)]
    collection: Vec<SoundCloudTrack>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudTrack {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub user: Option<SoundCloudUser>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub duration: Option<u64>,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub streamable: Option<bool>,
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub track_authorization: Option<String>,
    #[serde(default)]
    pub media: Option<SoundCloudMedia>,
    #[serde(default)]
    pub access: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudUser {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudMedia {
    #[serde(default)]
    pub transcodings: Vec<SoundCloudTranscoding>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudTranscoding {
    pub url: String,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub format: Option<SoundCloudFormat>,
    #[serde(default)]
    pub quality: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudFormat {
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TranscodingResponse {
    url: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH_FIXTURE: &str = include_str!("../../tests/fixtures/soundcloud_search.json");

    #[test]
    fn maps_search_results() {
        let body: SoundCloudSearchResponse = serde_json::from_str(SEARCH_FIXTURE).unwrap();
        let tracks: Vec<Track> = body.collection.into_iter().filter_map(map_track).collect();

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "123456789");
        assert_eq!(tracks[0].title, "Test Track");
        assert_eq!(tracks[0].artist, "Test Artist");
        assert_eq!(tracks[0].duration_ms, 180_000);
        assert!(tracks[0].streamable);
        assert_eq!(
            tracks[0].permalink_url.as_deref(),
            Some("https://soundcloud.com/test/test-track")
        );
    }

    #[test]
    fn prefers_progressive_mp3() {
        let body: SoundCloudSearchResponse = serde_json::from_str(SEARCH_FIXTURE).unwrap();
        let track = &body.collection[0];
        let (transcoding, kind) = pick_transcoding(track).unwrap();
        assert_eq!(kind, StreamKind::Progressive);
        assert_eq!(
            transcoding.url,
            "https://api-v2.soundcloud.com/media/test/progressive"
        );
    }

    #[test]
    fn falls_back_to_hls() {
        let track: SoundCloudTrack = serde_json::from_str(
            r#"{
                "id": 1,
                "title": "HLS only",
                "media": {
                    "transcodings": [
                        {
                            "url": "https://api-v2.soundcloud.com/media/test/hls",
                            "preset": "mp3_0_1",
                            "format": { "protocol": "hls", "mime_type": "audio/mpeg" }
                        }
                    ]
                }
            }"#,
        )
        .unwrap();
        let (_, kind) = pick_transcoding(&track).unwrap();
        assert_eq!(kind, StreamKind::Hls);
    }

    #[test]
    fn rejects_non_numeric_ids() {
        assert!(validate_soundcloud_id("123").is_ok());
        assert!(validate_soundcloud_id("../../tracks/1").is_err());
    }

    #[test]
    fn extracts_error_message() {
        assert_eq!(
            extract_error(r#"{"error":"invalid_client"}"#),
            "invalid_client"
        );
    }
}
