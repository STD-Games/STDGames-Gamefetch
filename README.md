# gamefetch

The server the [STDGames launcher](https://github.com/Equoo/STDGames)
downloads its games from. Publish a game folder once, give players a token,
and their launchers fetch it.

- **Small updates:** files are cut into ~1 MiB chunks, so an update only
  sends what changed, and identical chunks are stored once.
- **Plain files:** a library is a folder you can back up or rsync.
- **Live changes:** publishing and tokens apply within 2 s, no restart.

## Quick start

```sh
cargo build --release
export GAMEFETCH_LIBRARY=/srv/games          # or -L /srv/games on each command

gamefetch publish --game repo --version 2026-12-09 /path/to/REPO
gamefetch token add --name alice --games repo   # prints the token once
gamefetch serve --listen 0.0.0.0:8080
gamefetch gc --keep 2                           # drop old versions
```

| Env | Flag | Default |
| --- | --- | --- |
| `GAMEFETCH_LIBRARY` | `-L, --library` | (required) |
| `GAMEFETCH_LISTEN` | `serve --listen` | `0.0.0.0:8080` |
| `GAMEFETCH_ADMIN_KEY` | `serve --admin-key` | off ([admin API](docs/admin-api.md)) |
| `GAMEFETCH_IMPORT` | `serve --import` | none |
| `GAMEFETCH_ADMIN_ORIGIN` | `serve --admin-origin` | none |

gamefetch speaks plain HTTP. On the internet, put it behind a TLS reverse proxy.

## Docker

```sh
docker build -t gamefetch .
docker run -d --name gamefetch -p 127.0.0.1:8080:8080 -v games:/data/library gamefetch
docker exec gamefetch gamefetch token add --name alice   # any subcommand works
docker run --rm -v games:/data/library -v /path/to/REPO:/in:ro gamefetch \
  publish --game repo --version 2026-12-09 /in
```

The image runs `gamefetch serve` as user `stdg` (uid 10001), with
`GAMEFETCH_LIBRARY=/data/library` (a volume), `GAMEFETCH_IMPORT=/data/import`
and `GAMEFETCH_LISTEN=0.0.0.0:8080`.
Arguments after the image name replace `serve`. The health check calls
`GET /healthz` with busybox `wget`. Tagged releases are also on
`ghcr.io/std-games/gamefetch` (`vX.Y.Z` and `latest`). For HTTPS, use the
workspace's `deploy/` bundle (Caddy in front, gamefetch under `/fetch/`).

## Documentation

- [HTTP API](docs/api.md): routes, auth, errors, `Range`
- [Admin API](docs/admin-api.md): remote publish, uploads and tokens for the admin panel
- [Deploying](docs/deploy.md): build, run, publish, tokens, cleanup

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

GPL-3.0-only. See [LICENSE](LICENSE).
