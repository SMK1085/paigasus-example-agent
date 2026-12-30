# A static musl binary in an empty image.
#
#   docker build --platform linux/arm64 -t paigasus-example-agent .

# The tag names the Rust version of rust-toolchain.toml. The digest fixes the content.
FROM rust:1.95-alpine@sha256:606fd313a0f49743ee2a7bd49a0914bab7deedb12791f3a846a34a4711db7ed2 AS builder

# The TLS library of the model provider compiles C and assembly code.
RUN apk add --no-cache build-base ca-certificates cmake perl

WORKDIR /build
COPY . .

# Keep the copy in this RUN: a cache mount is not a part of the image.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/build/target,sharing=locked \
    cargo build --release --locked --bin paigasus-example-agent \
    && cp target/release/paigasus-example-agent /agent

FROM scratch
LABEL org.opencontainers.image.title="paigasus-example-agent" \
      org.opencontainers.image.description="Example agent for the Paigasus Helikon SDK. Not for production use." \
      org.opencontainers.image.source="https://github.com/SMK1085/paigasus-example-agent" \
      org.opencontainers.image.licenses="Apache-2.0 OR MIT"

COPY --from=builder /agent /agent

# The model provider needs a CA bundle at the start, also for an http address.
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
ENV SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt

# A number, because the image has no /etc/passwd.
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/agent"]
