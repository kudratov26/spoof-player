# How the Lane app finds and plays music

An evidence-based analysis of the Android client for [sk-lane.com](https://sk-lane.com)
(`com.skiy.lane`), followed by a description of how this repository's Rust
rebuild differs.

- **Analysis date:** 2026-12-03
- **Artifact:** `lane.apk`, 77,297,228 bytes, SHA-256
  `9A97FDE5675E999838BBB385A7196F5468A3924B86D7E9832728CB50860ADFAC`
  ([evidence](evidence/apk-sha256.txt))
- **Methods:** static decompilation of the shipped APK with jadx, inspection of
  the native library symbols, and unauthenticated live probes of the API hosts.
- **Scope:** interoperability research only. No request-signing keys were
  extracted, no protected audio was downloaded, and no DRM was bypassed.

Short version: the app is not a Spotify/SoundCloud client. It is a client for
Lane's own signed aggregation backend. Search, metadata, recommendations,
lyrics, streaming URLs, and downloads all come from `laneapi.com` (or
`ru.laneapi.com`). The app only talks to Spotify/SoundCloud directly when a user
imports an existing playlist.

---

## 1. What is in the APK

| Property | Value |
| --- | --- |
| Package | `com.skiy.lane` |
| App label | Lane |
| UI | Kotlin + Jetpack Compose |
| Networking | Retrofit + OkHttp + Cronet |
| Playback | AndroidX Media3 / ExoPlayer |
| Native code | `libbnit.so` via `BNITManager` |
| Backend | `https://laneapi.com`, CDN `https://cdn.laneapi.com` |

The decompiled sources referenced below were produced with jadx into
`C:\Temp\lane\jadx-out`. Class names are obfuscated in places but the Retrofit
interfaces and network interceptors are readable.

---

## 2. Backend topology

The default hosts are hard-coded in
`com.skiy.lane.domain.BaseServerSetting`:

```java
public static volatile String a = "https://laneapi.com";
public static volatile String b = "https://cdn.laneapi.com";
```

`LaneApp.onCreate` replaces both when the device time zone is in a configured
Russian list:

```java
if (ServerDiscoveryRepository.d(id)) {
    BaseServerSetting.a("https://ru.laneapi.com/", "https://ru.laneapi.com/cdn");
}
```

`HostSelectionInterceptor` then rewrites requests aimed at the API host,
except for media buckets (`laneaudiobucket`) and `sndcdn.com`:

```java
if (httpUrl == null || request.url.host == httpUrl.host
        || host.contains("laneaudiobucket") || host.contains("sndcdn.com")) {
    return chain.proceed(request);
}
// otherwise replace scheme/host/port with BaseServerSetting.a
```

Consequences:

- API traffic is centralized on Lane's domain, not on `api.spotify.com` or
  `api-v2.soundcloud.com`.
- `cdn.laneapi.com` (or `ru.laneapi.com/cdn`) serves images/assets.
- Responses may be encrypted/compressed by Lane's own layer (section 4).

`music.sk-lane.com` appears in the APK as a share/web hostname, not as the API
base. A probe of its `/time` path returned a proxy `503`
([capture](evidence/lane-music-time.headers.txt)), while `laneapi.com/time`
returned a live timestamp.

---

## 3. HTTP surface

### 3.1 Track and search endpoints

From `data/remote/api/TracksApi.java`:

| Method | Path | Parameters | Response |
| --- | --- | --- | --- |
| `GET` | `/platforms/search` | `q`, `platform`, `ver` | `LaneCombinedSearchResponse` |
| `GET` | `/platforms/recommendations` | `trackId`, `platform` | `LanePlaylistItem` |
| `GET` | `/track/stream` | `trackId`, `refId`, `streamQuality` | `TrackStreamingResult` |
| `GET` | `/track/download` | `trackId`, `streamQuality` | `TrackStreamingResult` |
| `GET` | `/track/stats` | `trackId` | `TrackStats` |
| `GET` | `/track/effect` | `effect`, `trackId` | `TrackStreamingResult` |
| `GET` | `track/{trackId}/lyrics` | path `trackId` | `TrackLyrics` |
| `GET` | `/share/create` | `shareElementId`, `shareType` | `LaneShareItem` |
| `POST` | `/track/log` | `token` | empty |

The search call is exactly:

```java
@GET("/platforms/search")
Object d(@Query("q") String query,
         @Query("platform") String platform,
         @Query("ver") String version,
         Continuation<? super LaneCombinedSearchResponse> continuation);
```

The app calls it with `platform=all` and `ver=1.0`; the backend fans out to the
configured music platforms and returns a combined list.

### 3.2 Platform endpoints

From `data/remote/api/PlatformsApi.java`:

| Method | Path | Parameters |
| --- | --- | --- |
| `GET` | `/platforms/artist` | `artistId` |
| `GET` | `/platforms/album` | `albumId` |
| `GET` | `/platforms/v2/hints` | `q` |
| `POST` | `/platforms/search/click` | JSON body |
| `GET` | `/platforms/artist/rip/candles-count` | `artistId` |

### 3.3 Playlist import

`UserApi.java` exposes:

```java
@GET("user/import/preview")
Object P(@Query("platform") String platform,
         @Query("spotifyBearerToken") String spotifyBearerToken,
         @Query("spotifyClientToken") String spotifyClientToken,
         @Query("spotifyPlaylistId") String spotifyPlaylistId,
         @Query("soundcloudPlaylistId") String soundcloudPlaylistId,
         @Query("yandexPlaylistId") String yandexPlaylistId,
         @Query("soundcloudProfileUrl") String soundcloudProfileUrl,
         Continuation<? super LanePlaylistItem> continuation);
```

This confirms that Spotify OAuth is used for **importing user playlists**, not
for streaming. The same request shape supports SoundCloud, Yandex Music, and a
SoundCloud profile URL.

---

## 4. Request pipeline

The OkHttp chain is the most important part of the client. Requests to the Lane
host are decorated, signed, and parsed by custom interceptors.

### 4.1 `ServiceInfoInterceptor` — client identity

```java
builder.header("Accept-Language", Locale.getDefault().getLanguage());
builder.header("LDI", ldiProvider.value);
builder.header("TZ", timeZoneId);           // Europe/Kiev becomes Europe/Kyiv
builder.header("X-App-Version", "207");
builder.header("X-Platform", "android");
builder.header("X-Theme", isDark ? "dark" : "light");
builder.header("User-Agent", "LaneMusic/1.0 (Android; Mobile)");
```

### 4.2 `AuthInterceptor` — user token

For the Lane host, it reads the stored token and adds:

```java
builder.header("Authorization", "Bearer " + token);
builder.header("X-App-Version", ...);
```

`/createUserOrLogin` login is exempt; `UserApi` exposes it as `GET /createUserOrLogin?idToken=...`. Anonymous endpoints such as `/time` still work without a token, but search and streaming do not.

### 4.3 `BNITInterceptor` — native request signing

`BNITInterceptor` applies only when the request host equals the selected Lane
backend. It passes method, path, query, body, and a server-time correction into
the native library:

```java
byte[][] parts = BNITManager.cdrl(
    method.toUpperCase(Locale.ROOT),
    encodedPath,
    canonicalQuery,
    bodyBytes,                  // empty for GET/multipart
    timeCorrectionMs
);
```

The returned byte arrays are:

1. up to three `Name: value` signature headers,
2. the request body after transformation.

The interceptor also adds `X-Accept-Red: 1`. `BNITManager` loads the native
`libbnit.so`, whose symbol table includes `verifyLicense`, `verifyMagic`,
`X-Core-H`, and related routines. In other words, the signature is generated
inside a stripped native library and tied to a server-issued nonce, time, and
license state. It is not a public API key and should not be reimplemented by a
third-party client.

### 4.4 Encrypted responses

After the network call, the interceptor checks:

```java
if (response.header("X-Core-Red").equals("1")
        && response.header("X-Resp-Nonce") != null) {
    byte[] plain = BNITManager.verifyMagic(bodyBytes, nonce);
    if (response.header("X-Core-Compressed").equals("1")) {
        plain = gunzip(plain);
    }
    // replace body with plain JSON
}
```

So even a successful response may be unreadable without the native verifier.

### 4.5 Resilience interceptors

`DPI_RetryInterceptor` and `RetryInterceptor` retry failed calls, and
`HostSelectionInterceptor` keeps the request pointed at the currently selected
backend. This is why changing DNS alone does not reveal the API.

---

## 5. Track lifecycle

### 5.1 Search

`GET /platforms/search?q=...&platform=all&ver=1.0` returns
`LaneCombinedSearchResponse`:

```kotlin
data class LaneCombinedSearchResponse(
    val results: List<LaneSearchResultItem>,
    val searchToken: String
)
```

Each `LaneSearchResultItem` has a `type` (`track`, `artist`, `album`, `playlist`)
and platform-specific payloads. A `TrackData` contains:

```kotlin
data class TrackData(
    val songId: String,
    val platform: String,
    val title: String,
    val artistsDisplayedName: String,
    val coverUrl: String,
    val duration: String,
    val genre: String,
    val spData: SpotifyAdditionalData?,
    val scData: SoundCloudAdditionalData?,
    val dzData: DeezerAdditionalData?,
    val tgData: TelegramAdditionalData?,
    val artistAvatars: List<String>
)
```

The platform identifier selects the correct stream resolver later. The
additional-data objects carry platform-specific fields such as SoundCloud's
`streamUrl` and Deezer's `streamUrl`.

### 5.2 Playback resolution

`ResolvingMediaSource` extends Media3's `BaseMediaSource`. On
`prepareSourceInternal` it starts a coroutine that resolves the track before
handing the real URL to ExoPlayer:

```java
// ResolvingMediaSource
"[" + mediaItem.mediaId + "] prepareSourceInternal called. Starting to resolve URL."
```

The repository call is `TrackRepositoryImpl.getGenericStream(trackId, refId,
quality)`, which invokes:

```java
TracksApi.i(trackId, refId, streamQuality)
// -> GET /track/stream?trackId=...&refId=...&streamQuality=...
```

The response type is:

```kotlin
data class TrackStreamingResult(
    val url: String,
    val trackId: String,
    val playbackToken: String = "",
    val ttl: Long
)
```

`ttl` is in milliseconds; the class default is `90000`. The `playbackToken`
field is part of the result (and `/track/log` exists for reporting), but the
media element itself only needs `url`.

### 5.3 Offline download

`TrackRepositoryImpl.downloadTrack(trackId)` calls:

```java
TracksApi.e(trackId, null)
// -> GET /track/download?trackId=...&streamQuality=...
```

`DownloadWorker` then fetches the returned URL and supports both plain files and
HLS. The same signed backend that issues stream URLs also issues download URLs,
so there is no separate public download API. This project does not implement
that path.

---

## 6. Live probes (2026-12-03)

Unauthenticated probes to the production API are saved under
[`docs/evidence/`](evidence/).

| Request | Result |
| --- | --- |
| `GET https://laneapi.com/time` | `200` `{"timestamp":1796307233673}` |
| `GET https://laneapi.com/reserve` (`TZ: Europe/Moscow`) | `401` `MISSING_SIGNATURE_TOKEN` |
| `GET https://laneapi.com/platforms/search?q=daft%20punk&platform=all&ver=1.0` | `401` `MISSING_SIGNATURE_TOKEN` |
| `GET https://ru.laneapi.com/platforms/search?q=daft%20punk&platform=all&ver=1.0` | `401` `MISSING_SIGNATURE_TOKEN` |

Representative response:

```http
HTTP/1.1 401 Unauthorized
Content-Type: application/json
X-Error-Code: MISSING_SIGNATURE_TOKEN
X-Request-Id: edce31c9-ff51-4943-af86-5abdad3ce6d7
Server: cloudflare
```

```json
{
  "code": "MISSING_SIGNATURE_TOKEN",
  "message": "Missing tokens",
  "requestId": "edce31c9-ff51-4943-af86-5abdad3ce6d7"
}
```

Interpretation:

- `/time` is intentionally available without a user token and returns server
  time in milliseconds; the app uses it for clock correction before signing.
- Business endpoints are rejected **before** authentication/authorization with a
  signature-specific error. Supplying a normal `Authorization: Bearer` header
  is not enough.
- The same behavior on the Russian host confirms that the RU deployment runs the
  same gateway and signing layer.

These probes are consistent with the decompiled `BNITInterceptor`: the missing
piece is the native signature, not an undocumented REST parameter.

---

## 7. How this repository's rebuild differs

The Rust app in this repository is a new client for the **official platform
APIs**, not a Lane client.

| Concern | Lane APK | This rebuild |
| --- | --- | --- |
| Search | `GET laneapi.com/platforms/search` | Spotify `/v1/search`, SoundCloud `/search/tracks` |
| Metadata | Lane aggregate model | provider-neutral `Track` |
| Playback | signed `/track/stream` URL | Spotify `preview_url`; SoundCloud transcoding |
| Offline download | signed `/track/download` | not implemented |
| Request signing | native `BNITManager.cdrl` | none |
| Response encryption | `verifyMagic` / `X-Resp-Nonce` | none |
| Spotify OAuth | playlist import | client-credentials metadata + no-auth oEmbed/embed fallback; no full raw playback |
| Credentials | app-embedded/licensed | user-supplied server-side developer credentials; no-auth providers need none |
| Platforms | Spotify, SoundCloud, Deezer, Telegram | Spotify, SoundCloud + no-auth Apple/Deezer + local |

### Why not reproduce the signing?

1. The signing code lives in a stripped native library and is bound to license
   and server state. Reimplementing it would be an authentication bypass, not an
   interoperability feature.
2. The Lane terms describe the product as using platform APIs for metadata and
   do not grant third parties the right to use Lane's private gateway.
3. The official APIs expose the same metadata and a legal playback surface
   (previews and public SoundCloud streams). That is sufficient for a PC search
   and preview client.

### What this means for the user

- Official Spotify/SoundCloud searching works with just developer credentials; Apple/Deezer no-auth providers need none; local audio needs no provider account.
- Spotify playback is limited to the official 30-second preview (and only when
  Spotify returns one). Full tracks must still be played in Spotify.
- SoundCloud playback depends on the track's public permissions and region.
- No Lane account, token, or signed endpoint is required.

---

## 8. Reproducing the analysis

The APK was downloaded from the public distribution channel for `com.skiy.lane`
and verified:

```powershell
Get-FileHash .\lane.apk -Algorithm SHA256
# 9A97FDE5675E999838BBB385A7196F5468A3924B86D7E9832728CB50860ADFAC
```

Decompilation:

```powershell
java -jar jadx.jar -d jadx-out lane.apk
```

Key source files:

| File | Why it matters |
| --- | --- |
| `data/remote/api/TracksApi.java` | search/stream/download endpoints |
| `data/remote/api/PlatformsApi.java` | artist/album/hints endpoints |
| `data/remote/api/UserApi.java` | playlist import parameters |
| `app/network/BNITInterceptor.java` | request signing and response decryption |
| `app/network/ServiceInfoInterceptor.java` | client headers |
| `app/network/AuthInterceptor.java` | bearer token |
| `app/network/HostSelectionInterceptor.java` | API host rewriting |
| `domain/BaseServerSetting.java` | default hosts |
| `LaneApp.java` | RU host switch |
| `data/repository/TrackRepositoryImpl.java` | endpoint selection |
| `app/playback/ResolvingMediaSource.java` | playback URL resolution |
| `domain/model/TrackStreamingResult.java` | stream response shape |
| `domain/model/TrackData.java` | metadata model |

Live probes (PowerShell/curl):

```powershell
curl.exe -D headers.txt https://laneapi.com/time
curl.exe -D headers.txt "https://laneapi.com/platforms/search?q=daft%20punk&platform=all&ver=1.0"
```

Raw captures are in [`docs/evidence/`](evidence/). They contain no credentials.

---

## 9. Legal and ethical notes

- This analysis was performed on a publicly distributed APK for documentation
  and interoperability research.
- No native signing keys, license tokens, or protected audio were extracted.
- The rebuild does not use Lane's private endpoints, does not impersonate the
  Lane client, and does not bypass Spotify/SoundCloud access controls.
- Do not use the findings to build a service that redistributes copyrighted
  audio or violates platform terms.
- Lane, Spotify, SoundCloud, and their logos are trademarks of their respective
  owners. This project is not affiliated with any of them.


