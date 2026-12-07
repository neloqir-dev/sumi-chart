#!/bin/sh
# ブラウザ版(スマホ・タブレット含む)を web/ に作る。
# 初回だけ: rustup target add wasm32-unknown-unknown && cargo install wasm-bindgen-cli --version <Cargo.lock の wasm-bindgen と同じ版>
set -e
cd "$(dirname "$0")"
# Homebrew の rustc には WASM 用の標準ライブラリがないので、rustup のものを先に使う
export PATH="${HOME}/.cargo/bin:${PATH}"
if [ -x "${HOME}/.cargo/bin/rustc" ]; then export RUSTC="${HOME}/.cargo/bin/rustc"; fi
CARGO=cargo
"$CARGO" build -p sumi-chart --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir web/pkg target/wasm32-unknown-unknown/release/sumi-chart.wasm
ls -la web/pkg
echo "できました。web/ フォルダをそのまま静的サイトとして置けば動きます。"
