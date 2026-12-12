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

gamefetch speaks plain HTTP. On the internet, put it behind a TLS reverse proxy.

## Documentation

- [HTTP API](docs/api.md): routes, auth, errors, `Range`
- [Deploying](docs/deploy.md): build, run, publish, tokens, cleanup

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).
