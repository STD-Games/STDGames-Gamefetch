# Builder: the exact toolchain of rust-toolchain.toml, on the same Debian as the
# runtime image so the binary links against the same glibc.
FROM rust:1.100.0-slim-trixie AS builder
WORKDIR /src

# Dependencies first: this layer is rebuilt only when Cargo.toml/Cargo.lock change.
# rust-toolchain.toml is left out on purpose: the image already has 1.100.0,
# and the file would make rustup download rustfmt and clippy for nothing.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
    && echo 'fn main() {}' > src/main.rs \
    && touch src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY src ./src
# Make cargo see the real sources as newer than the placeholder build.
RUN touch src/main.rs src/lib.rs \
    && cargo build --release --locked

FROM debian:trixie-slim

# ca-certificates: same base as the stdgames-server image, for any outbound TLS.
# busybox: its `wget` runs the HEALTHCHECK (~1 MB, no extra libraries;
# curl would pull in a dozen shared libraries).
# Versions are not pinned: Debian replaces them on every point release, so a
# pin would break the build without making it more reproducible.
# hadolint ignore=DL3008
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates busybox \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --user-group --no-create-home --home-dir /data stdg \
    && mkdir -p /data/library /data/import \
    && chown -R stdg:stdg /data

COPY --from=builder /src/target/release/gamefetch /usr/local/bin/gamefetch

ENV GAMEFETCH_LIBRARY=/data/library \
    GAMEFETCH_IMPORT=/data/import \
    GAMEFETCH_LISTEN=0.0.0.0:8080

USER 10001:10001
WORKDIR /data
VOLUME ["/data/library"]
EXPOSE 8080

# The port is taken from GAMEFETCH_LISTEN, so overriding it keeps the check right.
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/bin/sh", "-c", "busybox wget -q -O /dev/null http://127.0.0.1:${GAMEFETCH_LISTEN##*:}/healthz || exit 1"]

# `serve` is the default command; `docker run IMAGE token list` or
# `docker compose exec gamefetch gamefetch publish ...` run the other ones.
ENTRYPOINT ["gamefetch"]
CMD ["serve"]
