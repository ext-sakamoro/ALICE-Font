#!/usr/bin/env bash
# builds the wasm and its bindings into web/pkg (wasm-bindgen CLI 0.2.129, the version Cargo.toml pins)
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/pkg "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/real_font_join.wasm"
# the same crate with simd128 (web/pkg-simd), for web/tier.html's with / without comparison
RUSTFLAGS="-C target-feature=+simd128" cargo build --release --target wasm32-unknown-unknown --target-dir "${CARGO_TARGET_DIR:-target}/simd128"
wasm-bindgen --target web --out-dir web/pkg-simd "${CARGO_TARGET_DIR:-target}/simd128/wasm32-unknown-unknown/release/real_font_join.wasm"
