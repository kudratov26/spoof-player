# Evidence index

This directory contains the raw and derived evidence for
[`../lane-reverse-engineering.md`](../lane-reverse-engineering.md).

## Artifact

| File | Description |
| --- | --- |
| [`apk-sha256.txt`](apk-sha256.txt) | Size and SHA-256 of the analyzed APK |

The APK itself is not committed (77 MB). It is the public Android build of
`com.skiy.lane`; its hash above identifies the exact artifact.

## Live API probes (2026-12-03)

| Prefix | Request | Result |
| --- | --- | --- |
| `lane-time` | `GET https://laneapi.com/time` | `200`, server timestamp |
| `lane-reserve` | `GET https://laneapi.com/reserve`, `TZ: Europe/Moscow` | `401 MISSING_SIGNATURE_TOKEN` |
| `lane-search` | `GET https://laneapi.com/platforms/search?q=daft%20punk&platform=all&ver=1.0` | `401 MISSING_SIGNATURE_TOKEN` |
| `lane-ru-search` | same search on `https://ru.laneapi.com` | `401 MISSING_SIGNATURE_TOKEN` |
| `lane-music-time` | `GET https://music.sk-lane.com/time` | proxy `503` (host not serving) |

Each prefix has a `.headers.txt` response header capture and, where the request
completed, a `.json` / `.body.txt` response body. The `lane-music-time` capture
contains headers only because the connection was refused at the proxy.

## Decompiled source excerpts

| File | Description |
| --- | --- |
| [`lane-source-excerpts.md`](lane-source-excerpts.md) | Exact snippets for hosts, endpoints, headers, signing, import, and stream response types |

Full jadx output is not committed. The excerpts identify the original class
paths so the analysis can be reproduced from the APK hash above.

## Notes on the captures

- Requests were unauthenticated and contained no user data.
- A local HTTP proxy was active during capture; the recorded `HTTP/1.1 200
  Connection Established` line is the proxy tunnel, followed by the origin
  response.
- The `X-Request-Id` values are transient and included only to show they are
  server-generated.
- No signing keys, tokens, license data, or audio are included.
