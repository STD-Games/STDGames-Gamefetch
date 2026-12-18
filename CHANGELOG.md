# Changelog

## [Unreleased]

### Removed

- **Breaking:** download tokens: `gamefetch token`, `/admin/v1/tokens`,
  `tokens.toml` and the `Tokens` type. Old launchers' tokens are ignored.

### Changed

- **Breaking:** `serve` needs `--allowed-ip` (`GAMEFETCH_ALLOWED_IP`): the IPs
  and CIDRs that may download, or `*` for everyone. Others get `403` with the
  address gamefetch saw. Every allowed address sees every game.
- Published games are served at once, not within 2 s.

### Fixed

- Each answer no longer waits up to 40 ms for the client's delayed ACK
  (`TCP_NODELAY`): downloads of many small files are several times faster.
- Finishing a browser upload of many files (about 900) no longer fails with
  `body over 64 KiB`: its file list may take 16 MiB.

### Added

- Remote admin API under `/admin/v1/`, off unless `GAMEFETCH_ADMIN_KEY` is set
  (then `/admin/` is an empty 404): games, imports, queued publish jobs on one
  worker thread and gc with `Authorization: Bearer <key>` (constant-time
  check, 429 after 10 failures per IP in 60 s); resumable browser uploads with
  HMAC-signed tickets, staged in `<import>/.uploads/`, with CORS for
  `GAMEFETCH_ADMIN_ORIGIN` only. See `docs/admin-api.md`.
- `serve` settings `GAMEFETCH_ADMIN_KEY`, `GAMEFETCH_IMPORT` and
  `GAMEFETCH_ADMIN_ORIGIN`; a key under 32 characters stops startup. The
  Docker image sets `GAMEFETCH_IMPORT=/data/import`.
- `gamefetch admin-key` prints a fresh key (64 hex chars); it needs no library.

- `LICENSE`: the project is free software under the GNU GPL v3 (`GPL-3.0-only`).
- Docker image: multi-stage `Dockerfile` (Rust 1.100.0 builder, Debian
  trixie-slim runtime, non-root uid 10001, volume `/data/library`, health
  check on `/healthz`, `ENTRYPOINT gamefetch` + `CMD serve` so other
  subcommands run in the container) and `.dockerignore`. CI builds it on every
  push and PR, and publishes it to `ghcr.io/std-games/gamefetch`: `latest` and
  `sha-<commit>` on every push to `main`, `vX.Y.Z` on a `v*` tag.
- `GET /healthz` answers `200 ok` to any address, for Docker health checks
  and proxies.
- Split from the STDGames launcher repository, where it was `stdgames-server`
  (`stdg-server`). The binary is now `gamefetch`.
- `GAMEFETCH_LIBRARY` and `GAMEFETCH_LISTEN` environment variables, used when
  `-L/--library` or `serve --listen` is not given.
- A `gamefetch` library target (`Library`, `Server`, `commands`)
  with a typed `Error`.
- `CONTRIBUTING.md` (copied from the launcher), `docs/api.md` and
  `docs/deploy.md`.

### Changed

- `stdg-depot` is pinned to a git `rev` instead of following a branch.
- `main.rs` only parses arguments and dispatches; the README is shorter and
  points to `docs/`.
