# HTTP API

gamefetch serves a read-only JSON + binary API under `/v1/`. The format of
manifests and chunks lives in the launcher's `stdg-depot` crate.

## Auth

Every request except `GET /healthz` needs a token from `gamefetch token add`:

```
Authorization: Bearer stdg_…
```

A token only sees the games it was given (`--games`, `*` for all). Token and
library changes apply within 2 s, no restart.

The admin routes under `/admin/v1/` use their own auth and are off by
default: see [Admin API](admin-api.md). Without an admin key, `/admin/`
answers an empty `404`.

## Routes

Only `GET` and `HEAD` are accepted (the [admin API](admin-api.md) has its own methods).

| Request | Returns | Type |
| --- | --- | --- |
| `GET /v1/games` | the games the token may download | `application/json` |
| `GET /v1/games/<game>` | the game's index: its versions, newest last | `application/json` |
| `GET /v1/manifests/<id>` | a version's files and chunks | `application/json` |
| `GET /v1/chunks/<id>` | a zstd chunk | `application/zstd` |
| `GET /healthz` | `ok`, without a token: a liveness probe for Docker and proxies | `text/plain` |

`<id>` is a 64-digit hex BLAKE3 hash. Manifests and chunks are named by their
content, so they are sent with `Cache-Control: private, max-age=31536000, immutable`.

`/v1/games` returns one entry per game:

```json
[{ "game": "repo", "latest": "<manifest id>", "version": "2026-12-09", "size": 123456789 }]
```

`/v1/games/<game>` returns the stored index:

```json
{
  "game": "repo",
  "latest": "<manifest id>",
  "versions": [
    { "version": "2026-12-09", "manifest": "<manifest id>", "published": 1765238400, "size": 123456789 }
  ]
}
```

## Range

Manifests and chunks accept one byte range, so interrupted downloads resume:
`bytes=a-b`, `bytes=a-` or `bytes=-n`. The answer is `206 Partial Content`
with `Content-Range: bytes a-b/len`. Responses carry `Accept-Ranges: bytes`.

## Errors

Errors have an empty body.

| Status | When |
| --- | --- |
| `401 Unauthorized` | no token, or an unknown one (`WWW-Authenticate: Bearer`) |
| `404 Not Found` | unknown route, game, manifest or chunk, **or** one the token may not see (gamefetch never says it exists) |
| `405 Method Not Allowed` | anything but `GET` / `HEAD` |
| `416 Range Not Satisfiable` | a range outside the file (`Content-Range: bytes */len`) |
| `500 Internal Server Error` | a file could not be read |
