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

gamefetch -L /srv/games publish --game repo --version 2026-12-09 /path/to/REPO
gamefetch -L /srv/games token add --name alice --games repo   # prints the token once
gamefetch -L /srv/games serve --listen 0.0.0.0:8080
gamefetch -L /srv/games gc --keep 2                           # drop old versions
```

gamefetch speaks plain HTTP. On the internet, put it behind a TLS reverse proxy
such as Caddy.

## API

Every request needs `Authorization: Bearer <token>`, and only sees the
token's games.

| Request | Returns |
| --- | --- |
| `GET /v1/games` | the games the token may download |
| `GET /v1/games/<game>` | the game's versions |
| `GET /v1/manifests/<id>` | a version's files and chunks |
| `GET /v1/chunks/<id>` | a zstd chunk (`Range` supported) |

The format lives in the launcher's `stdg-depot` crate.
