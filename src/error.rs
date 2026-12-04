use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// Errors shared by the CLI, providers and HTTP API.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error(
        "Spotify is not configured. Set SPOTIFY_CLIENT_ID and SPOTIFY_CLIENT_SECRET, \
         or run `spoof config init` and edit the file."
    )]
    SpotifyNotConfigured,

    #[error(
        "SoundCloud is not configured. Set SOUNDCLOUD_CLIENT_ID, \
         or run `spoof config init` and edit the file."
    )]
    SoundCloudNotConfigured,

    #[error("not found: {0}")]
    NotFound(String),

    #[error(
        "{provider} did not expose a playable stream for track {track_id}. \
         Open it on the platform instead."
    )]
    NoPreview {
        provider: &'static str,
        track_id: String,
        /// Kept for callers that want to show a platform link.
        permalink: Option<String>,
    },

    #[error("upstream {provider} error: {message}")]
    Upstream {
        provider: &'static str,
        status: Option<u16>,
        message: String,
    },

    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("invalid upstream response: {0}")]
    InvalidResponse(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl AppError {
    pub fn status_code(&self) -> StatusCode {
        match self {
            AppError::Config(_) => StatusCode::BAD_REQUEST,
            AppError::SpotifyNotConfigured | AppError::SoundCloudNotConfigured => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::NoPreview { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::Upstream { .. } | AppError::Network(_) | AppError::InvalidResponse(_) => {
                StatusCode::BAD_GATEWAY
            }
            AppError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            AppError::Config(_) => "CONFIG",
            AppError::SpotifyNotConfigured => "SPOTIFY_NOT_CONFIGURED",
            AppError::SoundCloudNotConfigured => "SOUNDCLOUD_NOT_CONFIGURED",
            AppError::NotFound(_) => "NOT_FOUND",
            AppError::NoPreview { .. } => "NO_PREVIEW",
            AppError::Upstream { .. } => "UPSTREAM",
            AppError::Network(_) => "NETWORK",
            AppError::InvalidResponse(_) => "INVALID_RESPONSE",
            AppError::Io(_) => "IO",
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let body = Json(json!({
            "error": self.to_string(),
            "code": self.code(),
        }));
        (status, body).into_response()
    }
}
