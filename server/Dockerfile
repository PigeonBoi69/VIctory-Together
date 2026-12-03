# The dedicated multiplayer server (victory-mp-server) as a small image.
# Build from the repository root:
#   docker build -f server/Dockerfile -t victory-mp-server .
# or just `docker compose up -d` in this folder.
#
# It is a static (musl) binary on Alpine, run as a non-root user. Only the
# multiplayer crate is compiled; nothing of the game is in the image.

FROM rust:1-alpine AS build
WORKDIR /src
# The toolchain file pins a Windows target the server does not need.
ENV RUSTUP_TOOLCHAIN=stable
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY apps apps
COPY xtask xtask
RUN cargo build --locked --release -p victory-mp --bin victory-mp-server \
 && cp target/release/victory-mp-server /victory-mp-server

FROM alpine:3
RUN adduser -D -H -u 10001 mp && mkdir /data && chown mp /data
COPY --from=build /victory-mp-server /usr/local/bin/victory-mp-server
USER mp
WORKDIR /data
VOLUME /data
ENV MP_PORT=47770 \
    MP_SERVER_NAME="VIctory server" \
    MP_MAX_PLAYERS=8 \
    MP_BANS=/data/bans.txt \
    MP_STATUS_SECS=300 \
    MP_SAVE=/data/world-save.zip
EXPOSE 47770/udp 47770/tcp
ENTRYPOINT ["victory-mp-server"]
