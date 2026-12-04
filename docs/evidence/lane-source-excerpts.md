# Decompiled source excerpts

Jadx output for `lane.apk` (SHA-256
`9A97FDE5675E999838BBB385A7196F5468A3924B86D7E9832728CB50860ADFAC`).
Comments and formatting were trimmed; identifiers are as emitted by jadx.

---

## Backend hosts

`com/skiy/lane/domain/BaseServerSetting.java`:

```java
public final class BaseServerSetting {
    public static volatile String a = "https://laneapi.com";
    public static volatile String b = "https://cdn.laneapi.com";

    public static void a(String str, String str2) {
        if (str != null && !StringsKt.t(str)) { a = str; }
        if (str2 == null || StringsKt.t(str2)) { return; }
        b = str2;
    }
}
```

`com/skiy/lane/LaneApp.java` (inside `onCreate`):

```java
String id = TimeZone.getDefault().getID();
if (ServerDiscoveryRepository.d(id)) {
    BaseServerSetting.a("https://ru.laneapi.com/", "https://ru.laneapi.com/cdn");
}
```

---

## Search / stream / download endpoints

`com/skiy/lane/data/remote/api/TracksApi.java`:

```java
@GET("/platforms/search")
Object d(@Query("q") String str,
         @Query("platform") String str2,
         @Query("ver") String str3,
         Continuation<? super LaneCombinedSearchResponse> continuation);

@GET("/track/stream")
Object i(@Query("trackId") String str,
         @Query("refId") String str2,
         @Query("streamQuality") String str3,
         Continuation<? super TrackStreamingResult> continuation);

@GET("/track/download")
Object e(@Query("trackId") String str,
         @Query("streamQuality") String str2,
         Continuation<? super TrackStreamingResult> continuation);
```

Also present in the same interface:

```java
@GET("/platforms/recommendations")
@GET("/track/stats")
@GET("/track/effect")
@GET("track/{trackId}/lyrics")
@GET("/share/create")
@POST("/track/log")
```

`com/skiy/lane/data/remote/api/PlatformsApi.java`:

```java
@GET("/platforms/artist")
@GET("/platforms/album")
@GET("/platforms/v2/hints")
@POST("/platforms/search/click")
```

`TrackRepositoryImpl.getGenericStream` calls `TracksApi.i` (the `/track/stream`
method); `downloadTrack` calls `TracksApi.e` (the `/track/download` method).

`com/skiy/lane/data/repository/TrackRepositoryImpl$search$1.java` shows the
actual arguments:

```java
Object result = tracksApi.d(query, "all", "1.0", continuation);
// GET /platforms/search?q=<query>&platform=all&ver=1.0
```

---

## Playlist import

`com/skiy/lane/data/remote/api/UserApi.java`:

```java
@GET("user/import/preview")
Object P(@Query("platform") String str,
         @Query("spotifyBearerToken") String str2,
         @Query("spotifyClientToken") String str3,
         @Query("spotifyPlaylistId") String str4,
         @Query("soundcloudPlaylistId") String str5,
         @Query("yandexPlaylistId") String str6,
         @Query("soundcloudProfileUrl") String str7,
         Continuation<? super LanePlaylistItem> continuation);
```

This is user-authorized playlist import, not playback.

---

## Client headers

`com/skiy/lane/app/network/ServiceInfoInterceptor.java`:

```java
String language = Locale.getDefault().getLanguage();
String id = TimeZone.getDefault().getID();
if (Intrinsics.c(id, "Europe/Kiev")) {
    id = "Europe/Kyiv";
}
String ldi = (String) this.a.b.getA();
String theme = (uiMode & 48) == 32 ? "dark" : "light";

Request.Builder builder = chain.request().newBuilder();
builder.header("Accept-Language", language);
builder.header("LDI", ldi);
builder.header("TZ", id);
builder.header("X-App-Version", "207");
builder.header("X-Platform", "android");
builder.header("X-Theme", theme);
builder.header("User-Agent", "LaneMusic/1.0 (Android; Mobile)");
```

`AuthInterceptor.java`:

```java
String token = tokenManager.getToken();
if (token != null) {
    builder.header("Authorization", "Bearer ".concat(token));
    builder.header("X-App-Version", ...);
}
```

`/createUserOrLogin` login is exempt; `UserApi` exposes it as
`GET /createUserOrLogin?idToken=...`.

---

## Request signing and response decryption

`com/skiy/lane/app/network/BNITInterceptor.java`, summarized:

```java
if (!request.url.host.equals(BaseServerSetting.a)) {
    return chain.proceed(request);
}

String method = request.method().toUpperCase(Locale.ROOT);
String path = request.url.encodedPath();
String query = /* canonicalized query names/values */;
byte[] body = request.body() == null ? new byte[0] : readBytes(request.body());
long timeOffset = (System.currentTimeMillis() + correction) - System.currentTimeMillis();

byte[][] parts = BNITManager.cdrl(method, path, query, body, timeOffset);
if (parts.length == 0) throw ...;

Request.Builder builder = request.newBuilder();
builder.header("X-Accept-Red", "1");
for (int i = 0; i < 3; i++) {
    String header = new String(parts[i]);
    int colon = header.indexOf(':');
    if (colon > 0) {
        builder.header(header.substring(0, colon).trim(),
                       header.substring(colon + 1).trim());
    }
}
if (parts.length > 3 && parts[3].length != 0) {
    builder.method(method, RequestBody.create(parts[3], JSON));
}

Response response = chain.proceed(builder.build());

if (response.header("X-Core-Red").equals("1")
        && response.header("X-Resp-Nonce") != null) {
    byte[] plain = BNITManager.verifyMagic(responseBodyBytes,
                                           response.header("X-Resp-Nonce"));
    if (response.header("X-Core-Compressed").equals("1")) {
        plain = gunzip(plain);
    }
    // replace response body with plain JSON
}
```

`com/skiy/lane/app/BNITManager.java` loads `libbnit.so`; the native library
exports `verifyLicense`, `verifyMagic`, and `X-Core-H` symbols. The signature
value is produced inside that library and is not a static API key.

---

## Stream response and playback

`com/skiy/lane/domain/model/TrackStreamingResult.java`:

```kotlin
data class TrackStreamingResult(
    val url: String,
    val trackId: String,
    val playbackToken: String = "",
    val ttl: Long
) {
    companion object {
        val EMPTY = TrackStreamingResult("", "", "", 90000)
    }
}
```

`com/skiy/lane/app/playback/ResolvingMediaSource.java`:

```java
Log.d("ResolvingMediaSource",
      "[" + mediaItem.mediaId + "] prepareSourceInternal called. Starting to resolve URL.");
```

The source starts a coroutine on prepare, resolves the platform-specific stream
through `TrackRepository`, and then hands the resolved URL to Media3/ExoPlayer.
`TrackStreamCacheManager` caches resolved entries.

---

## Metadata

`com/skiy/lane/domain/model/TrackData.java` fields:

```kotlin
songId: String
platform: String
title: String
artistsDisplayedName: String
coverUrl: String
duration: String
genre: String
spData: SpotifyAdditionalData?
scData: SoundCloudAdditionalData?
dzData: DeezerAdditionalData?
tgData: TelegramAdditionalData?
artistAvatars: List<String>
```

`SoundCloudAdditionalData` and `DeezerAdditionalData` both expose a
`streamUrl` field, but playback still goes through the signed Lane endpoints
rather than calling those platforms directly.
