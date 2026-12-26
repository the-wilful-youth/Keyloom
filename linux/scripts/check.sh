#!/bin/sh
# The full check: format, lints, build and tests of every crate. On Linux (or in scripts/docker.sh) everything is
# built; on macOS only the toolkit- and kernel-independent crates are (see docs/development.md).
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
if [ "$(uname)" = Linux ]; then
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
else
  P="-p keyloom-core -p keyloom-templates -p keyloom-storage -p keyloom-sync -p keyloom-cloud -p keyloom-migration -p keyloom-update -p keyloom-ipc -p keyloom-appmodel -p keyloom-cli"
  # shellcheck disable=SC2086 # $P is a list of options
  cargo clippy $P --all-targets -- -D warnings
  # shellcheck disable=SC2086
  cargo test $P
fi
# The CLI end to end against a throwaway database (its v1 read-only section needs the sqlite3 shell).
scripts/test-cli.sh
# Packaging lints (tools that aren't installed are skipped) and the release-tool self-test (needs python3, openssl).
scripts/check-packages.sh --lint
if command -v python3 >/dev/null && command -v openssl >/dev/null; then scripts/test-release-tools.sh; fi
