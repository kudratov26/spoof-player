# Hosted/shared-server deployment

You can run one `spoof-player` instance for a small group. Friends open the web UI; they do **not** need their own Spotify/SoundCloud app keys. The operator keeps provider keys server-side.

Important reality check:

- **Spotify metadata still needs official Spotify app credentials.** There is no official no-auth full Spotify search. `SPOTIFY_CLIENT_ID` + `SPOTIFY_CLIENT_SECRET` are app-level credentials you register once. Keep the secret server-side; do not embed it in a distributed desktop app or commit it.
- **Spotify full-track playback is not implemented.** Spotify official previews only when present. A public Spotify embed fallback is available when no API key is configured or no preview exists, but it is not raw full-track audio. Full Spotify playback requires Spotify's own player/user auth/Premium rules.
- **SoundCloud metadata still needs a `SOUNDCLOUD_CLIENT_ID`.** Public SoundCloud tracks still require platform permissions/region checks.
- **No-auth providers are already included:** Apple iTunes Search API and Deezer public read-only API. They return metadata + short previews, not full songs.
- **Local audio provider:** set `LOCAL_MUSIC_DIR` to a folder of audio you have the right to use. Only that folder can be searched/served.
- **Not a piracy tool.** No DRM bypass, no scraping, no full-track downloads.

## Architecture for a small group

```text
friends -> HTTPS -> spoof serve
                     |
                     +-- Spotify official API (app key server-side)
                     +-- SoundCloud public API (client_id server-side)
                     +-- Apple iTunes Search API (no key)
                     +-- Deezer public API (no key)
                     +-- local lawful audio folder
```

## Security for public hosting

Default bind is `127.0.0.1`. For shared hosting, bind `0.0.0.0`, but put it behind HTTPS. The app includes optional shared-token protection and a simple in-memory rate limiter, but it is not a full multi-tenant auth system.

Recommended reverse proxy in front:

```nginx
server {
    listen 443 ssl;
    server_name music.example.com;

    ssl_certificate     /etc/letsencrypt/live/music.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/music.example.com/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8787;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
```

Set a strong token:

```bash
export SPOOF_AUTH_TOKEN="a-long-random-secret"
export SPOOF_RATE_LIMIT_PER_MINUTE="120"
spoof serve --host 0.0.0.0 --port 8787
```

Friends either enter the token in the web UI field, or send:

```http
Authorization: Bearer <SPOOF_AUTH_TOKEN>
```

The UI token is stored in browser `localStorage`. Use HTTPS. If you don't want friends to have a shared token, add real login in front. The current token is one shared key, not per-user accounts.

Rate limiting is per `X-Forwarded-For` / source IP in memory. With a reverse proxy, forward `X-Forwarded-For`. `0` disables it. Rate limiting is not a complete DDoS defense.

## Run without Docker

```bash
cargo build --release
# set provider env vars and SPOOF_AUTH_TOKEN
SPOOF_HOST=0.0.0.0 SPOOF_PORT=8787 spoof serve --host 0.0.0.0 --port 8787
```

Or use `spoof --config config.toml serve ...`. See `config.example.toml`.

## Docker

```bash
docker compose up -d --build
```

Environment variables come from your shell/`.env`. `SPOOF_AUTH_TOKEN`, `SPOTIFY_CLIENT_ID`, `SPOTIFY_CLIENT_SECRET`, `SOUNDCLOUD_CLIENT_ID`, `SPOOF_RATE_LIMIT_PER_MINUTE`, and `LOCAL_MUSIC_DIR` are supported. No secrets should be baked into the image. The compose file mounts `./music` read-only at `/music`; set `LOCAL_MUSIC_DIR=/music` if you use it.

## API

Same as local:

```http
GET /api/health
GET /api/search?q=...&provider=all&limit=20
GET /api/stream/{provider}/{id}
GET /api/local-file/{path}
```

Providers: `spotify`, `soundcloud`, `apple`, `deezer`, `local`. `provider=all` searches configured providers + no-auth providers.

If `SPOOF_AUTH_TOKEN` is set, `/api/*` requires `Authorization: Bearer <token>`, `X-Spoof-Token: <token>`, or `?token=...`.

## Not implemented

- Native Tauri/egui GUI packaging. The shareable UI is local web, not a packaged native app.
- Per-user accounts.
- Full Spotify raw streaming.
- Persistent distributed rate limiting.
- CORS for cross-origin browser apps; serve the UI from the same origin.
