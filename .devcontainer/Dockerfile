# Builds and tests the Linux version. The app itself needs a desktop and a sound device, so run it outside.
FROM rust:1-bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends libfontconfig-dev libxkbcommon-dev \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy rustfmt \
    && cargo install cargo-packager --version 0.11.8 --locked

# Keeps Linux builds apart from the host's target folder.
ENV CARGO_TARGET_DIR=/target
