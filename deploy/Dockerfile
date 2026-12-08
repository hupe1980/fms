# fmsd for linux/amd64 and linux/arm64: `docker buildx build --platform linux/amd64,linux/arm64 -f deploy/Dockerfile .`
# The release workflow attaches an SBOM and SLSA provenance to the published image.
FROM rust:1.96-bookworm@sha256:a339861ae23e9abb272cea45dfafde21760d2ce6577a70f8a926153677902663 AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY services services
COPY tools tools
# The desk is embedded at compile time from its committed build.
COPY web/desk/dist web/desk/dist
ARG TARGETARCH
RUN --mount=type=cache,id=fms-registry-${TARGETARCH},target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=fms-target-${TARGETARCH},target=/src/target,sharing=locked \
    cargo build --locked --release -p fmsd --bin fmsd && \
    mkdir -p /out/work && cp target/release/fmsd /out/

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
LABEL org.opencontainers.image.title="fmsd" \
      org.opencontainers.image.description="FMS edge service: § 14a review desk, REST, MCP, signed webhooks and offline commands" \
      org.opencontainers.image.source="https://github.com/hupe1980/fms" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"
COPY LICENSE-MIT LICENSE-APACHE /usr/share/doc/fms/
COPY services/fmsd/openapi.json /usr/share/doc/fms/openapi.json
COPY --from=build /out/fmsd /usr/local/bin/fmsd
COPY --from=build --chown=65532:65532 /out/work /work
WORKDIR /work
# The desk serves on loopback only: run a TLS-terminating reverse proxy in the same network
# namespace (a pod sidecar) and pass --public-origin. --ops-listen 0.0.0.0:9464 serves the
# probes and metrics. Offline commands need no network.
ENTRYPOINT ["/usr/local/bin/fmsd"]
CMD ["--help"]
