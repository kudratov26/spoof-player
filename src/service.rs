use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;

use crate::config::Config;
use crate::error::AppError;
use crate::model::{
    HealthResponse, Provider, ProviderFilter, ProviderStatus, SearchResponse, StreamInfo,
    StreamKind, Track,
};
use crate::providers::apple::AppleClient;
use crate::providers::deezer::DeezerClient;
use crate::providers::local::LocalClient;
use crate::providers::soundcloud::SoundCloudClient;
use crate::providers::spotify::{self, SpotifyClient};

/// Shared facade used by the CLI and the HTTP API.
pub struct MusicService {
    pub config: Config,
    http: Client,
    spotify: Option<SpotifyClient>,
    soundcloud: Option<SoundCloudClient>,
    apple: AppleClient,
    deezer: DeezerClient,
    local: Option<LocalClient>,
}

impl MusicService {
    pub fn new(config: Config) -> Result<Arc<Self>, AppError> {
        let http = Client::builder()
            .user_agent(format!(
                "spoof-player/{} (official-API preview client)",
                env!("CARGO_PKG_VERSION")
            ))
            .timeout(Duration::from_secs(25))
            .connect_timeout(Duration::from_secs(10))
            .build()?;

        let spotify = if config.spotify_configured() {
            Some(SpotifyClient::new(
                http.clone(),
                config.spotify_client_id.clone().unwrap_or_default(),
                config.spotify_client_secret.clone().unwrap_or_default(),
            ))
        } else {
            None
        };

        let soundcloud = if config.soundcloud_configured() {
            Some(SoundCloudClient::new(
                http.clone(),
                config.soundcloud_client_id.clone().unwrap_or_default(),
            ))
        } else {
            None
        };

        let local = config.local_music_dir.clone().map(LocalClient::new);

        Ok(Arc::new(Self {
            config,
            http: http.clone(),
            spotify,
            soundcloud,
            apple: AppleClient::new(http.clone()),
            deezer: DeezerClient::new(http.clone()),
            local,
        }))
    }

    pub fn spotify_configured(&self) -> bool {
        self.spotify.is_some()
    }

    pub fn soundcloud_configured(&self) -> bool {
        self.soundcloud.is_some()
    }

    pub fn local_music_dir(&self) -> Option<&std::path::Path> {
        self.local.as_ref().map(LocalClient::root)
    }

    pub async fn search(
        &self,
        query: &str,
        filter: ProviderFilter,
        limit: usize,
    ) -> Result<SearchResponse, AppError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(AppError::Config("search query is empty".to_string()));
        }

        let limit = limit.clamp(1, 100);
        let mut warnings = Vec::new();

        let providers = match filter.provider() {
            Some(provider) => vec![provider],
            None => self.active_providers(filter),
        };

        let futures = providers
            .iter()
            .map(|&provider| async move { self.search_provider(provider, query, limit).await });
        let results_per_provider = futures::future::join_all(futures).await;

        let mut lists: Vec<Vec<Track>> = Vec::new();
        for result in results_per_provider {
            match result {
                Ok(tracks) => lists.push(tracks),
                Err(error) => {
                    if filter.provider().is_some() {
                        return Err(error);
                    }
                    warnings.push(error.to_string());
                }
            }
        }

        let results = interleave_many(lists, limit);
        let counts = count_by_provider(&results);

        Ok(SearchResponse {
            query: query.to_string(),
            results,
            warnings,
            counts,
        })
    }

    pub async fn stream(&self, provider: Provider, id: &str) -> Result<StreamInfo, AppError> {
        match provider {
            Provider::Spotify => {
                if let Some(client) = self.spotify.as_ref() {
                    match client.stream(id).await {
                        Ok(stream) => Ok(stream),
                        Err(AppError::NoPreview { .. }) => self.spotify_embed(id).await,
                        Err(error) => Err(error),
                    }
                } else {
                    self.spotify_embed(id).await
                }
            }
            Provider::SoundCloud => {
                let client = self
                    .soundcloud
                    .as_ref()
                    .ok_or(AppError::SoundCloudNotConfigured)?;
                client.stream(id).await
            }
            Provider::Apple => self.apple.stream(id).await,
            Provider::Deezer => self.deezer.stream(id).await,
            Provider::Local => {
                let client = self.local.as_ref().ok_or(AppError::NotFound(
                    "local provider is not configured; set LOCAL_MUSIC_DIR".to_string(),
                ))?;
                client.stream(id).await
            }
        }
    }

    async fn spotify_embed(&self, id: &str) -> Result<StreamInfo, AppError> {
        let embed = spotify::oembed(&self.http, id).await?;
        Ok(StreamInfo {
            provider: Provider::Spotify,
            track_id: id.to_string(),
            url: embed.embed_url(id),
            kind: StreamKind::Embed,
            expires_in_seconds: None,
            note: Some(
                "Spotify embed fallback. No API key, but not raw full-track audio; playback stays inside Spotify."
                    .to_string(),
            ),
        })
    }

    pub fn health(&self) -> HealthResponse {
        let mut providers = BTreeMap::new();
        providers.insert(
            "spotify".to_string(),
            ProviderStatus {
                configured: self.spotify.is_some(),
                detail: if self.spotify.is_some() {
                    "client credentials configured; metadata, official previews, embed fallback".to_string()
                } else {
                    "no SPOTIFY_CLIENT_ID/SECRET; official search unavailable, public oEmbed embed fallback".to_string()
                },
            },
        );
        providers.insert(
            "soundcloud".to_string(),
            ProviderStatus {
                configured: self.soundcloud.is_some(),
                detail: if self.soundcloud.is_some() {
                    "client_id configured; public metadata and streams".to_string()
                } else {
                    "set SOUNDCLOUD_CLIENT_ID".to_string()
                },
            },
        );
        providers.insert(
            "apple".to_string(),
            ProviderStatus {
                configured: true,
                detail: "Apple iTunes Search API; no API key; metadata + short previews"
                    .to_string(),
            },
        );
        providers.insert(
            "deezer".to_string(),
            ProviderStatus {
                configured: true,
                detail: "Deezer public read-only API; no API key; metadata + 30s previews"
                    .to_string(),
            },
        );
        providers.insert(
            "local".to_string(),
            ProviderStatus {
                configured: self.local.is_some(),
                detail: if let Some(local) = &self.local {
                    format!("serving local audio from {}", local.root().display())
                } else {
                    "set LOCAL_MUSIC_DIR to a folder of lawful audio".to_string()
                },
            },
        );

        HealthResponse {
            status: "ok",
            providers,
        }
    }

    pub fn local_file(&self, id: &str) -> Result<std::path::PathBuf, AppError> {
        let client = self.local.as_ref().ok_or(AppError::NotFound(
            "local provider is not configured; set LOCAL_MUSIC_DIR".to_string(),
        ))?;
        client.file_path(id)
    }

    pub fn local_content_type(&self, path: &std::path::Path) -> &'static str {
        self.local
            .as_ref()
            .map(|c| c.content_type(path))
            .unwrap_or("application/octet-stream")
    }

    fn active_providers(&self, filter: ProviderFilter) -> Vec<Provider> {
        let mut providers = Vec::new();
        if filter.includes(Provider::Spotify) && self.spotify.is_some() {
            providers.push(Provider::Spotify);
        }
        if filter.includes(Provider::SoundCloud) && self.soundcloud.is_some() {
            providers.push(Provider::SoundCloud);
        }
        if filter.includes(Provider::Apple) {
            providers.push(Provider::Apple);
        }
        if filter.includes(Provider::Deezer) {
            providers.push(Provider::Deezer);
        }
        if filter.includes(Provider::Local) && self.local.is_some() {
            providers.push(Provider::Local);
        }
        providers
    }

    async fn search_provider(
        &self,
        provider: Provider,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Track>, AppError> {
        match provider {
            Provider::Spotify => {
                let client = self
                    .spotify
                    .as_ref()
                    .ok_or(AppError::SpotifyNotConfigured)?;
                client.search(query, limit).await
            }
            Provider::SoundCloud => {
                let client = self
                    .soundcloud
                    .as_ref()
                    .ok_or(AppError::SoundCloudNotConfigured)?;
                client.search(query, limit).await
            }
            Provider::Apple => self.apple.search(query, limit).await,
            Provider::Deezer => self.deezer.search(query, limit).await,
            Provider::Local => {
                let client = self.local.as_ref().ok_or(AppError::NotFound(
                    "local provider is not configured; set LOCAL_MUSIC_DIR".to_string(),
                ))?;
                client.search(query, limit).await
            }
        }
    }
}

fn interleave_many(lists: Vec<Vec<Track>>, limit: usize) -> Vec<Track> {
    let mut output = Vec::with_capacity(limit);
    let mut iters: Vec<std::vec::IntoIter<Track>> =
        lists.into_iter().map(|list| list.into_iter()).collect();

    loop {
        let before = output.len();
        for iter in &mut iters {
            if output.len() >= limit {
                break;
            }
            if let Some(track) = iter.next() {
                output.push(track);
            }
        }
        if output.len() >= limit || output.len() == before {
            break;
        }
    }

    output
}

fn count_by_provider(tracks: &[Track]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for track in tracks {
        *counts
            .entry(track.provider.as_str().to_string())
            .or_insert(0) += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(provider: Provider, id: &str) -> Track {
        Track {
            id: id.to_string(),
            provider,
            title: format!("{provider} {id}"),
            artist: "artist".to_string(),
            album: None,
            duration_ms: 1_000,
            artwork_url: None,
            permalink_url: None,
            preview_url: None,
            streamable: true,
            explicit: false,
        }
    }

    #[test]
    fn interleaves_many_and_truncates() {
        let spotify = vec![
            track(Provider::Spotify, "s1"),
            track(Provider::Spotify, "s2"),
        ];
        let soundcloud = vec![
            track(Provider::SoundCloud, "c1"),
            track(Provider::SoundCloud, "c2"),
        ];
        let apple = vec![track(Provider::Apple, "a1")];

        let result = interleave_many(vec![spotify, soundcloud, apple], 4);
        assert_eq!(result.len(), 4);
        assert_eq!(result[0].provider, Provider::Spotify);
        assert_eq!(result[1].provider, Provider::SoundCloud);
        assert_eq!(result[2].provider, Provider::Apple);
        assert_eq!(result[3].provider, Provider::Spotify);
    }

    #[test]
    fn counts_results_by_provider() {
        let tracks = vec![
            track(Provider::Spotify, "s1"),
            track(Provider::SoundCloud, "c1"),
            track(Provider::Apple, "a1"),
        ];
        let counts = count_by_provider(&tracks);
        assert_eq!(counts.get("spotify"), Some(&1));
        assert_eq!(counts.get("soundcloud"), Some(&1));
        assert_eq!(counts.get("apple"), Some(&1));
    }
}
