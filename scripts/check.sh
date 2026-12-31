#!/usr/bin/env bash
# One-command local/CI check for NoteE.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
export PATH="$PWD/target/debug:$HOME/.cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "check: cargo not found (install Rust or add ~/.cargo/bin to PATH)" >&2
  exit 1
fi
if ! command -v python3 >/dev/null 2>&1; then
  echo "check: python3 not found (needed by execution tests)" >&2
  exit 1
fi

echo "==> cargo fmt --all -- --check"
cargo fmt --all -- --check

echo "==> cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> cargo test --workspace"
cargo test --workspace

# Build the debug binary used by the nvim CLI integrations.
cargo build --workspace

if ! command -v nvim >/dev/null 2>&1; then
  echo "check: nvim not found; skipping headless plugin tests" >&2
else
  for lang in en zh-CN; do
    for test in headless run_headless preview_headless depends_headless; do
      echo "==> nvim/tests/$test.lua ($lang)"
      NOTEE_TEST_LANG="$lang" nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l "nvim/tests/$test.lua"
    done
  done
  for test in complete_headless lsp_headless syntax_headless; do
    echo "==> nvim/tests/$test.lua"
    nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l "nvim/tests/$test.lua"
  done
fi

echo "==> scripts/test-install.sh"
./scripts/test-install.sh "${CARGO_TARGET_DIR:-target}/debug/notee"

echo "check: all passed"
