# Changelog

## [Unreleased]

### Added

- `GET /healthz` answers `200 ok` without a token, for Docker health checks
  and proxies.
- Split from the STDGames launcher repository, where it was `stdgames-server`
  (`stdg-server`). The binary is now `gamefetch`.
- `GAMEFETCH_LIBRARY` and `GAMEFETCH_LISTEN` environment variables, used when
  `-L/--library` or `serve --listen` is not given.
- A `gamefetch` library target (`Library`, `Tokens`, `Server`, `commands`)
  with a typed `Error`.
- `CONTRIBUTING.md` (copied from the launcher), `docs/api.md` and
  `docs/deploy.md`.

### Changed

- `stdg-depot` is pinned to a git `rev` instead of following a branch.
- `main.rs` only parses arguments and dispatches; the README is shorter and
  points to `docs/`.
