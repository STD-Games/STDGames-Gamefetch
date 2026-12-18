# gamefetch

The server the [STDGames launcher](https://github.com/Equoo/STDGames)
downloads its games from. Publish a game folder once, allow your players'
IP addresses, and their launchers fetch it.

- **Small updates:** files are cut into ~1 MiB chunks, so an update only
  sends what changed, and identical chunks are stored once.
- **Plain files:** a library is a folder you can back up or rsync.
- **No accounts:** who may download is a list of IPs and networks; players have
  no token or password to enter.
- **Live changes:** a published game is served at once, no restart.

## Quick start

```sh
cargo build --release
export GAMEFETCH_LIBRARY=/srv/games          # or -L /srv/games on each command

gamefetch publish --game repo --version 2026-12-09 /path/to/REPO
gamefetch serve --listen 0.0.0.0:8080 --allowed-ip "192.168.1.0/24 203.0.113.7"
gamefetch gc --keep 2                           # drop old versions
```

| Env | Flag | Default |
| --- | --- | --- |
| `GAMEFETCH_LIBRARY` | `-L, --library` | (required) |
| `GAMEFETCH_LISTEN` | `serve --listen` | `0.0.0.0:8080` |
| `GAMEFETCH_ALLOWED_IP` | `serve --allowed-ip` | (required) IPs and CIDRs, `*` for everyone |
| `GAMEFETCH_ADMIN_KEY` | `serve --admin-key` | off ([admin API](docs/admin-api.md)) |
| `GAMEFETCH_IMPORT` | `serve --import` | none |
| `GAMEFETCH_ADMIN_ORIGIN` | `serve --admin-origin` | none |

gamefetch speaks plain HTTP. On the internet, put it behind a TLS reverse proxy.

## Docker

```sh
docker build -t gamefetch .
docker run -d --name gamefetch -p 127.0.0.1:8080:8080 \
  -e GAMEFETCH_ALLOWED_IP="192.168.1.0/24" -v games:/data/library gamefetch
docker exec gamefetch gamefetch list   # any subcommand works
docker run --rm -v games:/data/library -v /path/to/REPO:/in:ro gamefetch \
  publish --game repo --version 2026-12-09 /in
```

The image runs `gamefetch serve` as user `stdg` (uid 10001), with
`GAMEFETCH_LIBRARY=/data/library` (a volume), `GAMEFETCH_IMPORT=/data/import`
and `GAMEFETCH_LISTEN=0.0.0.0:8080`.
Arguments after the image name replace `serve`. The health check calls
`GET /healthz` with busybox `wget`. For HTTPS, use the workspace's `deploy/`
bundle (Caddy in front, gamefetch under `/fetch/`).

CI publishes the image to `ghcr.io/std-games/gamefetch`: `latest` and
`sha-<commit>` on every push to `main`, `vX.Y.Z` on a `v*` tag.

## Documentation

- [HTTP API](docs/api.md): routes, allowed IPs, errors, `Range`
- [Admin API](docs/admin-api.md): remote publish and uploads for the admin panel
- [Deploying](docs/deploy.md): build, run, allowed IPs, publish, cleanup

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

GPL-3.0-only. See [LICENSE](LICENSE).
