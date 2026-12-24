#!/usr/bin/env bash
# Runs the checks of .github/workflows/ci.yml in a Debian 12 container on
# this machine: format, clippy and tests with the packages from
# ci/debian12-packages.txt and the toolchain from rust-toolchain.toml.
#
# The container builds as the calling user into target/ci-container/, so the
# checkout gets no files owned by root and the normal target directory stays
# untouched. One build at a time: do not run this next to another cargo.
#
# Usage: ci/run-in-container.sh [cpus, default 3]
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CPUS="${1:-3}"
IMAGE=mimir-ci:debian12
WORK="$REPO/target/ci-container"

# The image holds only the system packages; `docker build` reuses it as long
# as the package list is unchanged.
docker build -t "$IMAGE" -f - "$REPO/ci" <<'DOCKERFILE'
FROM debian:12
COPY debian12-packages.txt /tmp/packages.txt
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive xargs -a /tmp/packages.txt apt-get install -y --no-install-recommends \
 && rm -rf /var/lib/apt/lists/*
DOCKERFILE

mkdir -p "$WORK/home" "$WORK/target"
docker run --rm --cpus "$CPUS" --user "$(id -u):$(id -g)" \
  -v "$REPO":/work:ro -v "$WORK/home":/home/ci -v "$WORK/target":/target \
  -e HOME=/home/ci -e CARGO_TARGET_DIR=/target -e CARGO_INCREMENTAL=0 \
  -e CARGO_BUILD_JOBS="$CPUS" -w /work "$IMAGE" bash -euo pipefail -c '
    if [ ! -x "$HOME/.cargo/bin/rustup" ]; then
      curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain none
    fi
    export PATH="$HOME/.cargo/bin:$PATH"
    rustup toolchain install
    rustc --version
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked --features mimir-ui/test-mode -- -D warnings
    cargo clippy --workspace --lib --bins --locked -- -D warnings
    cargo test -p mimir-ui --locked --test without_test_mode --test start_checks \
      --test started_with --test startup --test fonts --test locales
    cargo test -p mimir-core --locked --test access -- \
      --exact a_program_without_test_mode_admits_no_client_as_a_test \
      | tee /target/released-core.log
    # A filter that matches no test passes with "0 tests".
    grep -q "^test result: ok. 1 passed" /target/released-core.log
    cargo test --workspace --locked --features mimir-ui/test-mode
  '
