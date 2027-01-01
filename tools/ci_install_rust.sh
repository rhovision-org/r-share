#!/usr/bin/env bash
# A nested Cargo invocation can re-read rust-toolchain.toml. Isolate the
# hosted partial toolchain rather than allowing a clippy/rustfmt collision.
set -euo pipefail
mode="${1:-}"
case "$mode" in
  parse|devnet) ;;
  *) echo "usage: ci_install_rust.sh parse|devnet" >&2; exit 2 ;;
esac
export RUSTUP_HOME="$(mktemp -d "${RUNNER_TEMP:?}/rshare-rustup.XXXXXX")"
export RUSTUP_TOOLCHAIN=1.95.0
components=(--component rustfmt --component clippy)
if [[ "$mode" == devnet ]]; then
  components+=(--target wasm32-unknown-unknown)
fi
rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --no-self-update "${components[@]}"
rustup run "$RUSTUP_TOOLCHAIN" rustc --version
cargo fmt --version
cargo clippy --version
if [[ "$mode" == devnet ]]; then
  rustup target list --installed | grep -Fx wasm32-unknown-unknown
fi
printf 'RUSTUP_HOME=%s\nRUSTUP_TOOLCHAIN=%s\n' "$RUSTUP_HOME" "$RUSTUP_TOOLCHAIN" >> "${GITHUB_ENV:?}"
