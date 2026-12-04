use std::path::PathBuf;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use serde_json::Value;
use spoof_player::config::Config;
use spoof_player::service::MusicService;
use spoof_player::web;
use tower::ServiceExt;

fn unconfigured_service() -> std::sync::Arc<MusicService> {
    let config = Config {
        spotify_client_id: None,
        spotify_client_secret: None,
        soundcloud_client_id: None,
        local_music_dir: None,
        host: "127.0.0.1".to_string(),
        port: 0,
        auth_token: None,
        rate_limit_per_minute: 0,
        path: PathBuf::from("test-config.toml"),
    };
    MusicService::new(config).expect("service should build without credentials")
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    serde_json::from_slice(&bytes).expect("response should be JSON")
}

#[tokio::test]
async fn health_route_reports_provider_configuration() {
    let app = web::router(unconfigured_service());
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["providers"]["spotify"]["configured"], false);
    assert_eq!(body["providers"]["soundcloud"]["configured"], false);
}

#[tokio::test]
async fn search_route_reports_provider_errors() {
    let app = web::router(unconfigured_service());
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/search?q=test&provider=spotify&limit=5")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = body_json(response).await;
    assert_eq!(body["code"], "SPOTIFY_NOT_CONFIGURED");
}

#[tokio::test]
async fn stream_route_reports_missing_credentials() {
    let app = web::router(unconfigured_service());
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/stream/soundcloud/123")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = body_json(response).await;
    assert_eq!(body["code"], "SOUNDCLOUD_NOT_CONFIGURED");
}

#[tokio::test]
async fn shared_token_protects_api() {
    let app = web::router_with_options(unconfigured_service(), Some("secret".to_string()), 0);

    let no_token = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);

    let with_token = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .header("authorization", "Bearer secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(with_token.status(), StatusCode::OK);
}

#[tokio::test]
async fn rate_limit_rejects_after_limit() {
    let app = web::router_with_options(unconfigured_service(), None, 1);

    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);

    let second = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
}
