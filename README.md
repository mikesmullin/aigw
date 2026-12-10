# aigw — OpenAI-compatible LAN inference gateway (Rust)

Centrally owns provider keys, routing (local presets + upstream), and all request
scheduling (queueing, concurrency, fallback, batching, priority, retention). Chat
drives preset lifecycle and dispatch order; aigw executes and schedules.

Contract + verification history: `/workspace/psicom/chat/tmp/RUNTIME_PLAN.md`
(v8 + handoffs). Bun/CoffeeScript sources live on the `bun-legacy` branch.

## Layout

- `src/` — tokio/axum service: `config.rs` (remote:/local: schema), `seed.rs`
  (one-shot seed from inference + agl configs), `server.rs` (routes + auth),
  `hub.rs` (scheduling: affinity, batching, Q4 priority, retention gate,
  exclusive presets, gate-timed swaps), `runtime.rs` (spawn/health/stop,
  crash-restart, adoption), `upstream.rs` (remote routing + key injection).
- `tests/smoke/` — 24-check shell suite on isolated test ports (never touches
  `:1234`). Copy to `/tmp` and run `smoke.sh` there (~90 s).
- `mac-aigw/` — macOS TCP splice daemon (Mac localhost:1234 → gateway).
- `systemd/aigw.service` — install template (`@REPO@` substituted by
  `scripts/install-systemd.sh`).

## Config

Authoritative: `~/.config/aigw/config.yaml` (mode 600; keys live here).
Seed once: `cargo run -- seed` (review the REVIEW header: port collisions,
derived aliases). Local preset ports come from their own args; presets sharing
a port are mutually exclusive by OS; `exclusive: true` marks a preset mutually
exclusive with *all* others (VRAM-hungry LLMs).

Remote models have independent concurrency limits and do not wait for local
activity. Local requests use their preset's concurrency limit; a request for a
conflicting preset waits for the active local work to finish before the gated
swap. Existing `queue.untagged_priority` settings are ignored: session tags
do not restrict dispatch across or within these resources. Idle presets remain
running until explicitly stopped or replaced by a conflicting request. The legacy
`queue.keep_warm_secs` setting is retained for compatibility but does not stop them.

## Runtime UI

The gateway serves the runtime dashboard at `https://127.0.0.1:1234/runtime`
when TLS is configured, or `http://127.0.0.1:1234/runtime` without TLS. The
existing state and preset controls remain available only from loopback.
The gateway's certificate must be trusted by the browser. Its host name must
match the certificate; the default certificate includes `127.0.0.1`.

The dashboard uses `/workspace/rustex1` for its Rust m-js kit and development
server. Install the `wasm32-unknown-unknown` Rust target and wasm-bindgen CLI
version 0.2.129, then run `./dev.sh` for client and server hot reload. The
internal development server listens on a loopback port chosen automatically;
set `AIGW_UI_DEV_PORT` to choose a fixed port. A release build serves the built UI
and does not automatically restart the gateway when backend source changes.

## Run

```sh
cargo build --release
# manual:
./target/release/aigw run
```

## Install as a user systemd service

```sh
ROOT=/workspace/aigw                      # the checkout
UNIT_DIR=~/.config/systemd/user
mkdir -p "$UNIT_DIR"
sed "s|@REPO@|$ROOT|g" "$ROOT/systemd/aigw.service" > "$UNIT_DIR/aigw.service"
systemctl --user daemon-reload
systemctl --user enable --now aigw.service
journalctl --user -u aigw -f
```

Env: `AIGW_CONFIG_PATH` (default `~/.config/aigw/config.yaml`),
`AIGW_CACHE_DIR`. No `.env` file: all secrets live in the mode-600 config
(`remote:…apiKey`, `auth.lan_key`; `auth.lan_key_env`/`LLM_PROXY_API_KEY` remain
as env overrides). Loopback + own-LAN peers skip the Bearer key
(`no_key_peers`); everyone else needs it + a listed CIDR.
