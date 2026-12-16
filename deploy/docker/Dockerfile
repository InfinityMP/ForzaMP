# The ForzaMP server, built from this checkout and published as ghcr.io/infinitymp/forzamp-server
# by .github/workflows/server-image.yml. Run by compose.yaml at the repository root; see HOSTING.md.

FROM --platform=$BUILDPLATFORM rust:1.99-bookworm AS cross

FROM cross AS cross-amd64
ARG BUILDARCH
ENV TRIPLE=x86_64-unknown-linux-gnu \
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
    CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc
RUN if [ "$BUILDARCH" != amd64 ]; then \
      apt-get update \
      && apt-get install -y --no-install-recommends gcc-x86-64-linux-gnu libc6-dev-amd64-cross \
      && rm -rf /var/lib/apt/lists/*; \
    fi

FROM cross AS cross-arm64
ARG BUILDARCH
ENV TRIPLE=aarch64-unknown-linux-gnu \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
RUN if [ "$BUILDARCH" != arm64 ]; then \
      apt-get update \
      && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
      && rm -rf /var/lib/apt/lists/*; \
    fi

FROM cross-$TARGETARCH AS build
WORKDIR /src
COPY rust-toolchain.toml ./
RUN rustup target add "$TRIPLE"
COPY . .
RUN --mount=type=cache,id=forzamp-cargo-registry,sharing=locked,target=/usr/local/cargo/registry \
    --mount=type=cache,id=forzamp-cargo-git,sharing=locked,target=/usr/local/cargo/git \
    --mount=type=cache,id=forzamp-cargo-target,sharing=locked,target=/src/target \
    cargo build --release --locked -p fi-node --target "$TRIPLE" \
 && cp "target/$TRIPLE/release/forzamp-server" /usr/local/bin/forzamp-server

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tini \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --gid 10001 forzamp \
 && useradd --uid 10001 --gid 10001 --no-create-home --home-dir /var/lib/forzamp-server --shell /usr/sbin/nologin forzamp \
 && install -d -m 700 -o forzamp -g forzamp /var/lib/forzamp-server
COPY --from=build /usr/local/bin/forzamp-server /usr/local/bin/forzamp-server
COPY --chmod=755 deploy/docker/entrypoint.sh /usr/local/bin/forzamp-entrypoint
COPY LICENSE NOTICE /usr/share/doc/forzamp-server/
# The server's default data folder is $XDG_DATA_HOME/forzamp-server: every command finds it
# without --data.
ENV XDG_DATA_HOME=/var/lib
USER forzamp
WORKDIR /var/lib/forzamp-server
VOLUME /var/lib/forzamp-server
EXPOSE 8140/tcp 8140/udp 8141/udp 8142/udp
ENTRYPOINT ["tini", "--", "forzamp-entrypoint"]
