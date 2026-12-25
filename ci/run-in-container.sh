#!/usr/bin/env bash
# Runs the check of the project (ci/check.sh, as .github/workflows/ci.yml
# does) in a Debian 12 container on this machine, with the packages from
# ci/debian12-packages.txt and the toolchain from rust-toolchain.toml.
# MIMIR_REQUIRE_ALL=1 is set: the image holds every program the tests need
# (ci/test-programs.txt), so a test that skips anything fails the run.
#
# The container runs as the calling user (never as root: the tests start a
# private sshd, which needs a user it can look up, and they expect files of
# others to be closed to them). The checkout is mounted read-only; the
# build goes to target/ci-container/target, which the container sees as its
# target/, so the normal target directory stays untouched. One build at a
# time: do not run this next to another cargo.
#
# The first run fetches the crates of Cargo.lock (the check itself is
# --locked --offline); that is the only step that asks the network, beside
# the image and rustup.
#
# TODO(owner): `debian:12` is a tag and rustup comes from `curl | sh`; pin
# the image by digest and the installer by checksum (finding S3/S9; no
# network was at hand to look the values up).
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
# The calling user by name inside the container: sshd and `id -un` look the
# user up, and a number without a line in passwd is nobody.
printf 'root:x:0:0:root:/root:/bin/bash\nci:x:%s:%s:ci:/home/ci:/bin/bash\n' \
  "$(id -u)" "$(id -g)" >"$WORK/passwd"
printf 'root:x:0:\nci:x:%s:\n' "$(id -g)" >"$WORK/group"

docker run --rm --cpus "$CPUS" --user "$(id -u):$(id -g)" \
  -v "$REPO":/work:ro -v "$WORK/target":/work/target \
  -v "$WORK/home":/home/ci \
  -v "$WORK/passwd":/etc/passwd:ro -v "$WORK/group":/etc/group:ro \
  -e HOME=/home/ci -e MIMIR_REQUIRE_ALL=1 -e JOBS="$CPUS" \
  -w /work "$IMAGE" bash -euo pipefail -c '
    if [ ! -x "$HOME/.cargo/bin/rustup" ]; then
      curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain none
    fi
    export PATH="$HOME/.cargo/bin:$PATH"
    rustup toolchain install
    rustc --version
    cargo fetch --locked
    ci/check.sh
  '
