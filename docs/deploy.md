# Deploying

gamefetch is one binary and one library folder. It needs nothing else.

## Build

```sh
cargo build --release      # target/release/gamefetch
```

The toolchain is pinned in `rust-toolchain.toml`; `rustup` installs it on first use.

## Settings

| Flag | Env | Default | Meaning |
| --- | --- | --- | --- |
| `-L, --library` | `GAMEFETCH_LIBRARY` | (required) | the library folder, created if missing |
| `serve --listen` | `GAMEFETCH_LISTEN` | `0.0.0.0:8080` | address the server listens on |
| `serve --threads` | | `32` | threads answering requests |
| `-v, --verbose` | | off | also log every chunk request |

A flag wins over its env variable. Logs go to stderr.

## Run

```sh
export GAMEFETCH_LIBRARY=/srv/games
gamefetch serve
```

The server runs until stopped. Under systemd, a plain `ExecStart=` with the
env variables above is enough; run it as an unprivileged user that owns the
library folder.

gamefetch speaks plain HTTP. On the internet, put it behind a TLS reverse
proxy (Caddy, nginx, …) and don't expose its port directly. The proxy must
pass the `Authorization` and `Range` headers through unchanged.

## Publish, tokens, cleanup

These commands work while the server runs; it picks up changes within 2 s.

```sh
# Publish an installed game folder as the game's latest version.
# Unchanged files cost nothing: only new chunks are stored.
gamefetch publish --game repo --version 2026-12-09 /path/to/REPO
gamefetch list                                   # games and versions, * = latest

# Give a player a token. It is printed once; only its hash is stored.
gamefetch token add --name alice --games repo    # --games a,b or * (default)
gamefetch token list
gamefetch token remove --name alice              # stops working within seconds

# Keep the last 2 versions per game, delete chunks nothing uses any more.
gamefetch gc --keep 2
```

## The library folder

```
/srv/games/
├── games/<game>.json        # each game's versions
├── manifests/<id>.json      # one per version
├── chunks/<ab>/<id>.zst     # zstd chunks, stored once
└── tokens.toml              # users and token hashes (mode 0600)
```

All plain files: back it up or move it with `rsync`. Writes go through a
temporary file and a rename, so a reader never sees half a file.
