use reqwest::{Client, Response};
use serde::Deserialize;

use crate::error::AppError;
use crate::model::{Provider, StreamInfo, StreamKind, Track};

const SEARCH_URL: &str = "https://itunes.apple.com/search";

/// Apple iTunes Search API client.
///
/// The basic Search API is public/read-only and does not require an API key.
/// It returns metadata and short previews; it is not a full-track streaming
/// API and remains subject to Apple's terms.
pub struct AppleClient {
    http: Client,
    country: String,
}

impl AppleClient {
    pub fn new(http: Client) -> Self {
        Self {
            http,
            country: std::env::var("APPLE_COUNTRY").unwrap_or_else(|_| "US".to_string()),
        }
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Track>, AppError> {
        let limit = limit.clamp(1, 200).to_string();
        let response = self
            .http
            .get(SEARCH_URL)
            .query(&[
                ("term", query),
                ("media", "music"),
                ("entity", "song"),
                ("limit", limit.as_str()),
                ("country", self.country.as_str()),
                ("explicit", "Yes"),
            ])
            .send()
            .await?;

        let response = ensure_success(response).await?;
        let body: ItunesSearchResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Apple search returned invalid JSON: {error}"))
        })?;

        Ok(body.results.into_iter().filter_map(map_track).collect())
    }

    pub async fn stream(&self, id: &str) -> Result<StreamInfo, AppError> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(AppError::Config(format!(
                "invalid Apple track id '{id}' (expected a numeric id)"
            )));
        }

        // Apple's basic search has no direct "get track by id" endpoint.
        // `lookup` is public/read-only and does not require an API key.
        let response = self
            .http
            .get("https://itunes.apple.com/lookup")
            .query(&[("id", id), ("entity", "song")])
            .send()
            .await?;

        let response = ensure_success(response).await?;
        let body: ItunesSearchResponse = response.json().await.map_err(|error| {
            AppError::InvalidResponse(format!("Apple lookup returned invalid JSON: {error}"))
        })?;

        let track = body
            .results
            .into_iter()
            .find_map(map_track)
            .ok_or_else(|| AppError::NotFound(format!("Apple track {id}")))?;

        let preview_url = track
            .preview_url
            .clone()
            .ok_or_else(|| AppError::NoPreview {
                provider: "Apple",
                track_id: id.to_string(),
                permalink: track.permalink_url.clone(),
            })?;

        Ok(StreamInfo {
            provider: Provider::Apple,
            track_id: id.to_string(),
            url: preview_url,
            kind: StreamKind::Progressive,
            expires_in_seconds: None,
            note: Some("Apple iTunes preview. Full playback stays inside Apple Music.".to_string()),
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
        provider: "Apple",
        status: Some(status.as_u16()),
        message: if body.trim().is_empty() {
            "empty error response".to_string()
        } else {
            body.chars().take(300).collect()
        },
    })
}

fn map_track(track: ItunesTrack) -> Option<Track> {
    let id = track.track_id?;
    if id == 0 {
        return None;
    }

    if track.kind.as_deref().unwrap_or("song") != "song"
        && track.wrapper_type.as_deref().unwrap_or("track") != "track"
    {
        return None;
    }

    let preview_url = track.preview_url.filter(|url| !url.is_empty());
    let artwork_url = track
        .artwork_url100
        .filter(|url| !url.is_empty())
        .or_else(|| track.artwork_url30.filter(|url| !url.is_empty()));

    Some(Track {
        id: id.to_string(),
        provider: Provider::Apple,
        title: track.track_name.unwrap_or_else(|| "Untitled".to_string()),
        artist: track
            .artist_name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Unknown artist".to_string()),
        album: track.collection_name.filter(|name| !name.is_empty()),
        duration_ms: track.track_time_millis.unwrap_or(0),
        artwork_url,
        permalink_url: track.track_view_url.filter(|url| !url.is_empty()),
        streamable: preview_url.is_some(),
        preview_url,
        explicit: track.track_explicitness.as_deref() == Some("explicit"),
    })
}

#[derive(Debug, Deserialize)]
struct ItunesSearchResponse {
    #[serde(default)]
    results: Vec<ItunesTrack>,
}

#[derive(Debug, Deserialize)]
struct ItunesTrack {
    #[serde(default, rename = "wrapperType")]
    wrapper_type: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default, rename = "trackId")]
    track_id: Option<u64>,
    #[serde(default, rename = "trackName")]
    track_name: Option<String>,
    #[serde(default, rename = "artistName")]
    artist_name: Option<String>,
    #[serde(default, rename = "collectionName")]
    collection_name: Option<String>,
    #[serde(default, rename = "trackTimeMillis")]
    track_time_millis: Option<u64>,
    #[serde(default, rename = "previewUrl")]
    preview_url: Option<String>,
    #[serde(default, rename = "artworkUrl100")]
    artwork_url100: Option<String>,
    #[serde(default, rename = "artworkUrl30")]
    artwork_url30: Option<String>,
    #[serde(default, rename = "trackViewUrl")]
    track_view_url: Option<String>,
    #[serde(default, rename = "trackExplicitness")]
    track_explicitness: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_itunes_track() {
        let json = r#"{
            "results": [{
                "wrapperType": "track",
                "kind": "song",
                "trackId": 1559885421,
                "artistName": "Rick Astley",
                "collectionName": "Whenever You Need Somebody",
                "trackName": "Never Gonna Give You Up",
                "trackTimeMillis": 213573,
                "previewUrl": "https://audio-ssl.itunes.apple.com/preview.m4a",
                "artworkUrl100": "https://is1-ssl.mzstatic.com/image.jpg",
                "trackViewUrl": "https://music.apple.com/us/album/never-gonna-give-you-up/1559885420?i=1559885421",
                "trackExplicitness": "notExplicit"
            }]
        }"#;
        let body: ItunesSearchResponse = serde_json::from_str(json).unwrap();
        let track = map_track(body.results.into_iter().next().unwrap()).unwrap();
        assert_eq!(track.provider, Provider::Apple);
        assert_eq!(track.id, "1559885421");
        assert_eq!(track.title, "Never Gonna Give You Up");
        assert_eq!(track.artist, "Rick Astley");
        assert_eq!(track.duration_ms, 213573);
        assert!(track.streamable);
    }
}
