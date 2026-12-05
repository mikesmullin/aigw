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

## Run

```sh
cargo build --release
# manual:
./target/release/aigw run
# under systemd (as the service user):
bash scripts/install-systemd.sh
journalctl --user -u aigw -f
```

Env: `AIGW_CONFIG_PATH` (default `~/.config/aigw/config.yaml`),
`AIGW_CACHE_DIR`, `AIGW_ENV_FILE`/CWD `.env` (LAN key fallback
`LLM_PROXY_API_KEY`). Loopback + own-LAN peers skip the Bearer key
(`no_key_peers`); everyone else needs it + a listed CIDR.
