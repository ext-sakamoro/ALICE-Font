#!/usr/bin/env bash
# builds the wasm and its bindings into web/pkg (wasm-bindgen CLI 0.2.129, the version Cargo.toml pins)
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/pkg "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/real_font_join.wasm"
