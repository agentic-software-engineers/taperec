# Cargo, clippy and rustfmt for ./test.sh, matching rust-toolchain.toml, and ffmpeg for the golden renders.
ARG RUST_IMAGE=rust:1.100.1-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86
FROM ${RUST_IMAGE}
RUN rustup component add clippy rustfmt
# Debian stable's ffmpeg, which changes only by security fixes, so golden frames match wherever the tests run.
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg && rm -rf /var/lib/apt/lists/*
# A toolchain mismatch fails fast.
ENV RUSTUP_AUTO_INSTALL=0
