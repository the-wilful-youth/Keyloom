#!/bin/sh
# Runs a command in the Linux build container (linux/Dockerfile.build), from macOS or any Docker host.
#   scripts/docker.sh cargo test --workspace
#   scripts/docker.sh scripts/check.sh
# The repository is mounted at /src (macos/ read-only, for reference). Build output and the cargo registry live in
# Docker volumes, so they never mix with a native build in linux/target.
set -eu
cd "$(dirname "$0")/.."
docker image inspect keyloom-linux-build >/dev/null 2>&1 || docker build -f Dockerfile.build -t keyloom-linux-build .
TTY=""; [ -t 0 ] && [ -t 1 ] && TTY="-it"
# One container at a time: the Docker VM is small, and parallel builds crashed it. Waits for the lock (perl: macOS has no flock).
LOCK="${TMPDIR:-/tmp}/keyloom-docker.lock"
exec perl -MFcntl=:flock -e 'open(my $f, ">>", shift) or die "lock: $!"; flock($f, LOCK_EX) or die "lock: $!"; exec @ARGV or die "exec: $!"' "$LOCK" \
  docker run --rm $TTY \
  -v "$PWD:/src/linux" -v "$PWD/../docs:/src/docs:ro" -v "$PWD/../macos:/src/macos:ro" \
  -v "$PWD/../LICENSE:/src/LICENSE:ro" -v "$PWD/../NOTICE:/src/NOTICE:ro" \
  -v keyloom-linux-target:/target -v keyloom-linux-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target -e CARGO_TERM_COLOR=never \
  -w /src/linux keyloom-linux-build "$@"
