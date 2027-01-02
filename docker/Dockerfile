FROM rust:1-bookworm AS build
ARG CARGO_BUILD_JOBS=2
ARG TARGETARCH
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY scripts/desktop/ scripts/desktop/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=capsule-server-${TARGETARCH},target=/build/target \
    cargo build --locked --release --jobs "${CARGO_BUILD_JOBS}" -p capsule_server --bin capsule-server \
    && install -m 0755 target/release/capsule-server /usr/local/bin/capsule-server

FROM debian:bookworm-slim AS server
RUN groupadd --gid 10001 capsule \
    && useradd --uid 10001 --gid capsule --home-dir /data --no-create-home --shell /usr/sbin/nologin capsule \
    && install -d -m 0700 -o capsule -g capsule /data \
    && install -d -m 0755 /usr/share/doc/capsule-server
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /usr/local/bin/capsule-server /usr/local/bin/capsule-server
COPY --chmod=0644 LICENSE /usr/share/doc/capsule-server/LICENSE
COPY --chown=10001:10001 --chmod=0644 server_mods/ /data/mods/
RUN find /data/mods -type d -exec chmod 0755 {} +
ENV CAPSULE_SERVER_DATA=/data CAPSULE_SERVER_PORT=25599
WORKDIR /data
USER 10001:10001
VOLUME ["/data"]
EXPOSE 25599/udp
ENTRYPOINT ["/usr/local/bin/capsule-server"]
