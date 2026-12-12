# Admin API

A small remote API under `/admin/v1/` to publish games, upload builds from a
browser and manage tokens. The STDGames server's admin panel drives it. It is
**off** unless `GAMEFETCH_ADMIN_KEY` is set: then every `/admin/` request gets
an empty `404`.

The shared spec with the server is `ADMIN-CONTRACT.md` in the workspace.

## Settings

| Env | Flag (`serve`) | Meaning |
| --- | --- | --- |
| `GAMEFETCH_ADMIN_KEY` | `--admin-key` | turns the API on; at least 32 characters. `gamefetch admin-key` prints a fresh one (64 hex chars). An empty value means off |
| `GAMEFETCH_IMPORT` | `--import` | the import dir: folders to publish, and browser uploads staged in `.uploads/`. Created if missing. `/data/import` in the Docker image |
| `GAMEFETCH_ADMIN_ORIGIN` | `--admin-origin` | the origin browsers upload from, e.g. `https://admin.example.org` (the server's public origin) |

Set the key through the environment: a flag shows in `ps`. gamefetch never
logs it, and `--help` hides its value. A key shorter than 32 characters stops
`serve` at startup.

## Auth

JSON routes take the admin key:

```
Authorization: Bearer <admin key>
```

The key is compared in constant time. A missing or wrong key gets `401`.
After 10 failures from one IP within 60 s, that IP gets `429` for 60 s, even
with the right key. The IP is the socket peer; when the peer is loopback or a
private address (a reverse proxy on the same host or Docker network), it is
the last `X-Forwarded-For` entry, the one the proxy added.

Upload routes take a ticket instead (see [Uploads](#uploads)).

## JSON routes

Errors are JSON `{"error": "<message>"}`. Bodies are capped at 64 KiB (a
bigger one gets `400`). Responses carry `Cache-Control: no-store`.

| Request | Body | Answer |
| --- | --- | --- |
| `GET /admin/v1/games` | | `200 [{"game","latest","versions":[{"version","manifest","published","size"}]}]` |
| `GET /admin/v1/imports` | | `200 [{"name","size","files"}]` |
| `DELETE /admin/v1/imports/{name}` | | `204`; `404` if missing |
| `POST /admin/v1/publish` | `{"game","version","import","delete_import":false}` | `202 {"job":"<id>"}` |
| `GET /admin/v1/jobs/{id}` | | `200 {"id","game","version","state","message"}` |
| `POST /admin/v1/gc` | `{"keep":2}` | `200 {"versions","manifests","chunks","bytes"}` |
| `GET /admin/v1/tokens` | | `200 [{"name","games":[…]}]` |
| `POST /admin/v1/tokens` | `{"name","games":[…]}` | `201 {"token":"stdg_…"}`; `409` if the name exists |
| `DELETE /admin/v1/tokens/{name}` | | `204`; `404` if unknown |

- **Imports** are the folders directly in the import dir, sorted, with their
  total size and file count (symlinks are not followed). Names starting with
  `.`, like `.uploads`, are hidden. A name in a URL is percent-decoded; it may
  not be empty, start with `.`, or contain `/`, `\` or `..` (`400`).
- **Publish** checks the game id (`[a-z0-9._-]`), the version (1–64 of
  `[A-Za-z0-9._-]`) and the import name (`400`), and that the import exists
  (`404`). Jobs run one at a time on one worker thread, in order. `state` is
  `queued`, `running`, `done` or `failed`; `message` is the publish summary
  line (as `gamefetch publish` prints it) or the error. With
  `delete_import: true` the folder is deleted after a successful publish. The
  last 100 jobs are kept in memory; a restart forgets them.
- **gc** runs at once; `keep` defaults to 2.
- **Tokens:** the new token is shown once. `name` is 1–64 printable
  characters; `games` is a non-empty list of game ids, or `"*"`.
- Without `GAMEFETCH_IMPORT`, imports, publish and uploads answer `404`.

The download API picks up new games and token changes within 2 s.

## Uploads

A browser sends a build straight to gamefetch, in resumable chunks. Files are
staged in `<import>/.uploads/<upload>/<path>`, then `finish` moves them to
`<import>/<game>-<version>`, ready to publish.

### Tickets

The server issues a ticket to a logged-in admin; the browser never sees the
key.

```
ticket = "v1:" upload ":" game ":" hex(version utf-8) ":" expiry ":" hex(mac)
mac    = HMAC-SHA256(key = admin key as UTF-8 bytes,
                     msg = upload "|" game "|" version "|" expiry)
```

- `upload`: 32 lowercase hex chars; it must equal the `{upload}` in the URL.
- `game`: a valid game id. `version`: 1–64 of `[A-Za-z0-9._-]`.
- `expiry`: Unix seconds in decimal; the ticket fails once it has passed.

```
Authorization: Ticket <ticket>
```

A missing, malformed, tampered, expired or other-upload ticket gets `401`.
`gamefetch::admin::Ticket::sign` builds one (tests and docs use it).

### Routes

| Request | Answer |
| --- | --- |
| `PUT /admin/v1/uploads/{upload}/files/{*path}` | `204` with `Upload-Offset: <new size>` |
| `HEAD /admin/v1/uploads/{upload}/files/{*path}` | `200` with `Upload-Offset: <current size>` (0 if absent) |
| `POST /admin/v1/uploads/{upload}/finish` | `200 {"import":"<game>-<version>"}` |

- **`{*path}`:** each segment is percent-encoded. Decoded, the path must be
  relative, with no empty, `.` or `..` segment, and no `/`, `\` or NUL inside
  a segment (`400`). No component may be a symlink (`400`).
- **`PUT`** sends `Content-Range: bytes a-b/total` with a body of `b-a+1`
  bytes, at most 16 MiB (`413` above, refused before the body is read). An
  empty file is `Content-Range: bytes */0` with an empty body. `a` must be the
  staged file's current size (0 if absent); otherwise `409` with
  `Upload-Offset: <current>`, so the client resumes from there. A body shorter
  or longer than the range gets `400` and is dropped. Two writes to one file
  at once: the second gets `409`.
- **`finish`** takes `{"files":[{"path","size"}]}` (paths like `data/a.pak`,
  not percent-encoded). Every file must be staged with exactly that size, and
  `<game>-<version>` must not exist in the import dir; otherwise `409`.

### CORS

Only the upload routes answer CORS, and only when `Origin` equals
`GAMEFETCH_ADMIN_ORIGIN` exactly (a trailing `/` in the setting is ignored).

- `OPTIONS` preflight: `204` with `Access-Control-Allow-Origin: <origin>`,
  `Access-Control-Allow-Methods: PUT, HEAD, POST`,
  `Access-Control-Allow-Headers: Authorization, Content-Range, Content-Type`
  and `Access-Control-Max-Age: 600`. Another origin gets a bare `204`.
- Every other answer, errors included: `Access-Control-Allow-Origin: <origin>`,
  `Access-Control-Expose-Headers: Upload-Offset` and `Vary: Origin`.

The JSON routes never send CORS headers: they are for the server only.

## Proxy

Behind a reverse proxy, pass `Authorization`, `Content-Range`, `Origin` and
`X-Forwarded-For` through, and allow request bodies of at least 16 MiB on
`/admin/v1/uploads/`. The JSON routes can be limited to the server's IP;
uploads come from admins' browsers.
