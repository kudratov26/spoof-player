use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::error::AppError;
use crate::model::{HealthResponse, Provider, ProviderFilter, SearchResponse, StreamInfo};
use crate::service::MusicService;

#[derive(Clone)]
struct AppState {
    service: Arc<MusicService>,
    auth_token: Option<String>,
    rate_limit_per_minute: u64,
    rate_limiter: Arc<RateLimiter>,
}

#[derive(Default)]
struct RateLimiter {
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    fn check(&self, key: &str, limit_per_minute: u64) -> bool {
        if limit_per_minute == 0 {
            return true;
        }

        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut hits = self
            .hits
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let queue = hits.entry(key.to_string()).or_default();

        while queue
            .front()
            .map(|instant| now.duration_since(*instant) >= window)
            .unwrap_or(false)
        {
            queue.pop_front();
        }

        if queue.len() >= limit_per_minute as usize {
            return false;
        }

        queue.push_back(now);
        true
    }
}

/// Build the local UI + JSON API router with no server auth/rate limit.
pub fn router(service: Arc<MusicService>) -> Router {
    router_with_options(service, None, 0)
}

/// Build a shared-server router.
///
/// If `auth_token` is set, every `/api/*` and `/api/local-file/*` request must
/// send `Authorization: Bearer <token>` (or `X-Spoof-Token`, or `?token=`).
/// `rate_limit_per_minute == 0` disables rate limiting. The static `/` page is
/// not sensitive; API access is protected. HTTPS should be handled by a
/// reverse proxy for public deployments.
pub fn router_with_options(
    service: Arc<MusicService>,
    auth_token: Option<String>,
    rate_limit_per_minute: u64,
) -> Router {
    let state = AppState {
        service,
        auth_token: auth_token.filter(|value| !value.trim().is_empty()),
        rate_limit_per_minute,
        rate_limiter: Arc::new(RateLimiter::default()),
    };

    let app = Router::new()
        .route("/", get(index))
        .route("/api/health", get(health))
        .route("/api/search", get(search))
        .route("/api/stream/{provider}/{id}", get(stream))
        .route("/api/local-file/{*path}", get(local_file))
        .with_state(state.clone());

    app.layer(middleware::from_fn_with_state(
        state,
        require_auth_or_rate_limit,
    ))
}

/// Bind and serve until the process is stopped.
pub async fn serve(
    service: Arc<MusicService>,
    address: SocketAddr,
    auth_token: Option<String>,
    rate_limit_per_minute: u64,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(
        "spoof web UI listening on http://{address} (auth={}, rate_limit_per_minute={rate_limit_per_minute})",
        auth_token.is_some()
    );
    let app = router_with_options(service, auth_token, rate_limit_per_minute);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

async fn require_auth_or_rate_limit(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    // Protect API routes; the static page contains no secrets.
    let is_api = request.uri().path().starts_with("/api/");

    if is_api && !authorized(&state, &request) {
        return unauthorized();
    }

    if is_api {
        let key = rate_limit_key(&request);
        if !state.rate_limiter.check(&key, state.rate_limit_per_minute) {
            return rate_limited();
        }
    }

    next.run(request).await
}

fn authorized(state: &AppState, request: &Request<Body>) -> bool {
    let Some(expected) = state.auth_token.as_deref() else {
        return true;
    };

    let bearer = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();

    let header_token = request
        .headers()
        .get("x-spoof-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    let query_token = request
        .uri()
        .query()
        .and_then(|query| query.split('&').find(|pair| pair.starts_with("token=")))
        .and_then(|pair| pair.split_once('='))
        .map(|(_, value)| value)
        .unwrap_or_default();

    bearer == expected || header_token == expected || query_token == expected
}

fn rate_limit_key(request: &Request<Body>) -> String {
    if let Some(forwarded) = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return forwarded.to_string();
    }

    if let Some(ConnectInfo(addr)) = request.extensions().get::<ConnectInfo<SocketAddr>>() {
        return addr.ip().to_string();
    }

    "unknown".to_string()
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer realm=\"spoof\"")],
        Json(json!({ "error": "missing or invalid token", "code": "UNAUTHORIZED" })),
    )
        .into_response()
}

fn rate_limited() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": "rate limit exceeded", "code": "RATE_LIMITED" })),
    )
        .into_response()
}

use axum::response::IntoResponse;

async fn index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(state.service.health())
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    q: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn search(
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<SearchResponse>, AppError> {
    let filter = params
        .provider
        .as_deref()
        .unwrap_or("all")
        .parse::<ProviderFilter>()
        .map_err(AppError::Config)?;
    let limit = params.limit.unwrap_or(20).clamp(1, 100);
    Ok(Json(state.service.search(&params.q, filter, limit).await?))
}

async fn stream(
    State(state): State<AppState>,
    Path((provider, id)): Path<(String, String)>,
) -> Result<Json<StreamInfo>, AppError> {
    let provider = provider.parse::<Provider>().map_err(AppError::Config)?;
    Ok(Json(state.service.stream(provider, &id).await?))
}

async fn local_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let path = state.service.local_file(&id)?;
    let bytes = tokio::fs::read(&path).await?;
    let content_type = state.service.local_content_type(&path);
    let len = bytes.len();

    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, len)
        .body(Body::from(bytes))
        .map_err(|error| AppError::InvalidResponse(format!("cannot build response: {error}")))
}
