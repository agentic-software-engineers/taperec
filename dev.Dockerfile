# Cargo, clippy and rustfmt for ./test.sh, matching rust-toolchain.toml, and ffmpeg for the golden renders.
ARG RUST_IMAGE=rust:1.100.0-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94
FROM ${RUST_IMAGE}
RUN rustup component add clippy rustfmt
# Debian stable's ffmpeg, which changes only by security fixes, so golden frames match wherever the tests run.
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg && rm -rf /var/lib/apt/lists/*
# A toolchain mismatch fails fast.
ENV RUSTUP_AUTO_INSTALL=0
