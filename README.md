# spoof-player

A small PC music search and preview client built with Rust. It searches official APIs when configured, adds no-auth preview providers, and can serve one shared local web UI for a small group.

It also contains an evidence-based analysis of how the Lane Android app (`com.skiy.lane`, sk-lane.com) retrieves metadata and playback URLs. See `docs/lane-reverse-engineering.md`.

## What it does

- Searches **Spotify** and **SoundCloud** when credentials are configured.
- Searches **Apple iTunes** and **Deezer** public APIs with no API key.
- Searches **local audio** in `LOCAL_MUSIC_DIR` and serves it safely from that folder.
- Searches providers concurrently and interleaves results.
- Local browser UI: `spoof serve --open`.
- Shared-server mode for friends: optional `SPOOF_AUTH_TOKEN`, simple rate limit, Dockerfile/Compose.
- JSON API.
- Official Spotify previews, SoundCloud public streams, Apple/Deezer 30s previews.
- Spotify `oEmbed` / embed fallback when no raw preview is available.
- CLI output + `--json`.

## What it does not do

- No scraping of Spotify/SoundCloud/Lane web players.
- No reverse engineering or replay of Lane's native request signature.
- No DRM circumvention.
- No full-track Spotify raw downloads/ripping.
- No redistribution of audio. Stream URLs are temporary and belong to the platform that issued them. Local files require your own usage rights.
- **Not no-auth Spotify.** Official Spotify metadata requires OAuth. The only no-auth Spotify pieces are limited `oEmbed`/embed. Spotify full playback stays inside Spotify.
- **Not no-key SoundCloud.** Public v2 needs a `client_id`.
- **Native GUI packaging is not included.** The shareable UI is local web. See `docs/hosted-deployment.md`.

## Quick start

### 1. Build

Install stable Rust 1.80+.

```bash
cargo build --release
```

Windows without MSVC can use GNU + MinGW-w64:

```powershell
rustup default stable-x86_64-pc-windows-gnu
cargo build --release
```

Binary: `target/release/spoof` or `spoof.exe`.

### 2. Configure

```bash
spoof config init
spoof config path
spoof providers
```

Template `config.example.toml`. Environment variables win:

| Variable | Purpose |
|---|---|
| `SPOTIFY_CLIENT_ID` | Spotify app client id |
| `SPOTIFY_CLIENT_SECRET` | Spotify app secret; keep server-side |
| `SOUNDCLOUD_CLIENT_ID` | SoundCloud app client id |
| `LOCAL_MUSIC_DIR` / `SPOOF_LOCAL_MUSIC_DIR` | folder of lawful audio |
| `SPOOF_HOST` | listen host |
| `SPOOF_PORT` | listen port |
| `SPOOF_CONFIG` | config file path |
| `SPOOF_AUTH_TOKEN` | shared-server API token |
| `SPOOF_RATE_LIMIT_PER_MINUTE` | per-key rate limit; `0` disables |
| `APPLE_COUNTRY` | Apple storefront, default `US` |

**Spotify:** create app at `https://developer.spotify.com/dashboard`. Client-credentials flow needs no redirect URI for metadata; still needs app `client_id` + secret. Official preview may be null.

**SoundCloud:** public v2 needs app `client_id`. Registration availability varies. No SoundCloud user OAuth is implemented.

**Apple:** `https://itunes.apple.com/search`, no key, short preview. Terms apply.

**Deezer:** `https://api.deezer.com`, no key for read-only search, `preview` 30s. Terms apply.

**Local:** `LOCAL_MUSIC_DIR=/path/to/music`. Supported `mp3 wav flac ogg opus m4a aac mp4 webm`. Only that directory can be searched/served. No `..` escape.

### 3. Search / stream

```bash
spoof search "daft punk veridis quo"
spoof search massive attack --provider soundcloud --limit 10
spoof search "never gonna" --provider apple
spoof search "never gonna" --provider deezer
spoof search foo --provider local
spoof stream spotify 4uLU6hMCjMI75M1A2tKUQC
spoof stream soundcloud 123456789
spoof stream apple 1559885421
spoof stream deezer 44997281
spoof stream local "Artist/Track.mp3"
spoof search --json "boards of canada"
```

### 4. Local UI

```bash
spoof serve --open
```

Visit `http://127.0.0.1:8787`. Default local-only. UI provider names include Spotify/SoundCloud/Apple/Deezer/Local. `kind=embed` renders Spotify embed instead of raw `<audio>`.

## Shared hosted mode

```bash
SPOOF_AUTH_TOKEN="strong-random-token"
SPOOF_RATE_LIMIT_PER_MINUTE="120"
spoof serve --host 0.0.0.0 --port 8787 --auth-token "$SPOOF_AUTH_TOKEN" --rate-limit-per-minute 120
```

Put HTTPS in front. API requests need `Authorization: Bearer <token>`, `X-Spoof-Token`, or `?token=`. Static `/` is not protected. Friends don't need provider keys if operator keeps provider keys server-side. Full docs: `docs/hosted-deployment.md`.

Docker:

```bash
docker compose up -d --build
```

Set `SPOOF_AUTH_TOKEN`, provider keys, etc. No secrets in image. See `docker-compose.yml`, `Dockerfile`.

## HTTP API

| Method | Path | Description |
|---|---|---|
| `GET` | `/api/health` | provider status |
| `GET` | `/api/search?q=...&provider=all&limit=20` | combined search |
| `GET` | `/api/stream/{provider}/{id}` | preview/stream/embed |
| `GET` | `/api/local-file/{path}` | local audio bytes from `LOCAL_MUSIC_DIR` |

Providers: `all`, `spotify`, `soundcloud`, `apple`, `deezer`, `local`. `provider=all` uses configured providers + no-auth providers. Errors JSON `{error,code}`.

## Architecture

```
src/
  config.rs
  error.rs
  model.rs
  service.rs
  web.rs
  main.rs
  providers/spotify.rs
  providers/soundcloud.rs
  providers/apple.rs
  providers/deezer.rs
  providers/local.rs
static/index.html
tests/fixtures/
docs/
```

Search pipeline: trim; check provider config; run providers concurrently; `provider=all` converts provider failures to warnings; interleave round-robin; truncate. Stream policy:

| Provider | Source | Limit |
|---|---|---|
| Spotify | `preview_url`; fallback `open.spotify.com/oembed` embed | 30s if present; embed not raw |
| SoundCloud | `media.transcodings` progressive then HLS | permissions/region |
| Apple | `previewUrl` | short preview |
| Deezer | `preview` | 30s |
| Local | safe file under root | your license |

## Tests

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

23 tests; fixtures offline. New server tests cover shared token + rate limit.

## Lane evidence

`docs/lane-reverse-engineering.md`: Lane uses own `laneapi.com` backend, `platform=all`, `/track/stream`, `/track/download`, `TrackStreamingResult`, `BNITManager.cdrl`, `verifyMagic`, `laneaudiobucket`, `sndcdn.com`, etc. Google/Telegram login is Lane account identity, not Spotify/SoundCloud auth. Rebuild does not use Lane private gateway.

## Legal

Use own credentials; comply with Spotify/SoundCloud/Apple/Deezer terms; no DRM bypass; no redistribution; local files only if you have rights. Preview/stream URLs aren't a license. Lane analysis is interoperability research; Lane names/assets belong to owners.

## License

MIT. See `LICENSE`.
