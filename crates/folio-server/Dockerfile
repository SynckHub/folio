# docker build -f crates/folio-server/Dockerfile -t folio-server .
FROM ubuntu:26.04 AS tools
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo
RUN apt-get update && apt-get install -y --no-install-recommends \
    rustup gcc g++ libc6-dev pkg-config libfontconfig-dev ca-certificates git \
  && rm -rf /var/lib/apt/lists/*
WORKDIR /folio
COPY rust-toolchain.toml ./
# This installs what the file asks for.
RUN cargo --version

FROM tools AS build
COPY . .
RUN --mount=type=cache,id=folio-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=folio-cargo-git,target=/usr/local/cargo/git \
    --mount=type=cache,sharing=locked,id=folio-server-target,target=/folio/target \
    cargo build --release --locked -p folio-server \
  && cp target/release/folio-server /usr/local/bin/folio-server

FROM ubuntu:26.04
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl libfontconfig1 \
  && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 folio
COPY --from=build /usr/local/bin/folio-server /usr/local/bin/folio-server
USER folio
# What a large folio took goes back to the system at once. By itself glibc keeps it, and a folio of
# 20 MB takes more than twice that for as long as it is open.
ENV MALLOC_MMAP_THRESHOLD_=131072 MALLOC_ARENA_MAX=16
EXPOSE 4873
# SIGTERM saves all rooms. Give it a minute before it is killed.
HEALTHCHECK --interval=10s --timeout=3s CMD curl -fsS http://127.0.0.1:4873/health || exit 1
ENTRYPOINT ["folio-server"]
