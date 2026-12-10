#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

if ! rustup target list --installed | rg -q '^wasm32-unknown-unknown$'; then
  rustup target add wasm32-unknown-unknown
fi

if ! command -v wasm-bindgen >/dev/null 2>&1 && ! compgen -G 'tools/*/wasm-bindgen' >/dev/null && ! compgen -G '/workspace/rustex1/tools/*/wasm-bindgen' >/dev/null; then
  case "$(uname -s)" in
    Darwin) arch="$(uname -m)-apple-darwin" ;;
    *) arch="$(uname -m)-unknown-linux-musl" ;;
  esac
  mkdir -p tools
  curl -fsSL "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.129/wasm-bindgen-0.2.129-${arch}.tar.gz" | tar xz -C tools/
fi

cargo build -p aigw
exec ./target/debug/aigw run
