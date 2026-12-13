# aigw — OpenAI-compatible LAN inference gateway

`aigw` is a small Rust service that sits between your apps and your models.
Point any OpenAI-compatible client at it, and it routes each request to the
right backend: a locally served model preset on your own GPU, or an upstream
provider account — with queueing, concurrency limits, and safe eviction of
GPU-resident models when something else needs the VRAM.

You run one gateway on your LAN; laptops, containers, and teammates all talk
to the same `/v1` API without each holding provider keys.

![aigw runtime dashboard](docs/screenshot.png)

## What it does

- **One OpenAI-compatible API** (`/v1/chat/completions`, `/v1/embeddings`,
  `/v1/models`, `/v1/prices`) backed by many models.
- **Local preset runtime**: spawns and supervises model servers (llama-server
  style binaries, custom serve scripts, anything with a health endpoint),
  with crash restart, log tailing, and lock-file adoption across restarts.
- **Smart `default` routing**: a request for `model: "default"` goes to the
  model that's already running; only when nothing suitable is up does it
  fall back to the configured default.
- **VRAM-aware scheduling**: presets sharing a port (or marked `exclusive`)
  are mutually exclusive. A conflicting request waits behind a retention
  gate — in-flight work and active sessions finish first — then the swap
  happens automatically.
- **Remote providers** with per-model concurrency limits and server-side key
  injection, so clients never see API keys.
- **LAN security**: shared Bearer key, per-client CIDR allowlist, and
  no-key loopback/LAN peers.
- **Runtime dashboard** at `/runtime`: presets, models, queue, pending
  swaps, sessions, per-preset start/stop, and live log tails.

## Quickstart

Prerequisites: a Rust toolchain (stable).

```sh
cargo build --release
```

Create a config (mode 600 — it holds secrets):

```yaml
# ~/.config/aigw/config.yaml
listen: 0.0.0.0:1234
default_model: local:qwen
auth:
  lan_key_env: AIGW_LAN_KEY   # Bearer key, read from the environment
  allowed_cidrs: [127.0.0.1, 10.1.10.0/24]
  no_key_peers: [127.0.0.1]
local:
  qwen:
    llm: true
    server_bin: /path/to/llama-server
    server_process: llama-server
    model: /models/qwen.gguf
    args:
      - [--host, 127.0.0.1]
      - [--port, 1241]
      - [-c, 32768]
    concurrency: 1
remote:
  openrouter:
    api: openai-completions
    baseUrl: https://openrouter.ai/api/v1
    apiKey: sk-or-v1-...
    concurrency: 4
    models:
      deepseek:
        id: deepseek/deepseek-chat
        contextWindow: 131072
```

Then run it:

```sh
AIGW_LAN_KEY=secret ./target/release/aigw run
```

Talk to it like any OpenAI endpoint:

```sh
curl https://127.0.0.1:1234/v1/chat/completions \
  -H "Authorization: Bearer secret" \
  -H "Content-Type: application/json" \
  -d '{"model": "default", "messages": [{"role": "user", "content": "hi"}]}'
```

`model` accepts `default`, `local:<preset>`, or `<provider>:<alias>`.

Have existing [inference](https://github.com/mikesmullin/inference)
(`~/.config/inference/config.yaml`) and
[agl](https://github.com/mikesmullin/agl)
(`~/.config/agl/config.yaml`) configs? `aigw seed` merges them into an
aigw config (dry-run first — it prints a review header):

```sh
./target/release/aigw seed --dry-run
./target/release/aigw seed --out ~/.config/aigw/config.yaml
```

## API surface

| Method & path                        | What it does                                              |
|--------------------------------------|-----------------------------------------------------------|
| `POST /v1/chat/completions`          | Chat (streaming SSE or JSON), routed + scheduled           |
| `POST /v1/embeddings`                | Embeddings, same routing                                   |
| `POST /v1/systemone`                 | Single-shot typed answers for agentic deciders             |
| `GET  /v1/models`                    | Catalog: refs, kinds, phases, default marker               |
| `GET  /v1/prices`                    | USD-per-million-tokens price table                         |
| `POST /admin/presets/{name}/start`   | Start a preset (loopback only; waits / swaps as needed)    |
| `POST /admin/presets/{name}/stop`    | Stop a preset (loopback only)                              |
| `POST /admin/turns`, `/admin/abort`  | Turn registry + in-flight abort for agent frameworks       |
| `GET  /state`, `/metrics`, `/logs/*` | Machine-readable state, Prometheus gauges, log tails      |
| `GET  /runtime`                      | Human dashboard (loopback only)                            |

## How `default` resolves

Per request, in this order:

1. A running, enabled local preset flagged `llm: true` (first by name).
2. Otherwise the configured `default_model`.

So interactive traffic sticks to whatever is warm, and cold starts happen
only when nothing suitable is up. Other clients can simultaneously pin
explicit refs (`local:…`, `<provider>:…`) without disturbing the default.

## Config essentials

- `default_model` — fallback ref (e.g. `local:qwen`).
- `local.<alias>` — one preset: `server_bin`, `server_process`, `model` /
  `artifact`, `args` (bare flags or `[flag, value]` pairs), `port`
  (parsed from `--port`/`--host` args), `concurrency`, `context_window`,
  `health_timeout_secs` / `health_path`.
  - `llm: true` — eligible to serve `default`.
  - `jev: true` / `vlm: true` — embedding / vision-language roles
    (surfaced as badges in the dashboard).
  - `exclusive: true` — evicts (and is evicted by) everything else;
    presets sharing a port are mutually exclusive by OS anyway.
- `remote.<provider>` — `baseUrl`, `apiKey`, per-model `concurrency`,
  `contextWindow`, optional routing `compat`.
- `queue` — `max_wait_secs` (waiter expiry), `gate_timeout_secs`
  (swap wait cap), `quiet_timeout_secs` (session idleness).
- `auth` — `lan_key_env` (+ `LLM_PROXY_API_KEY` fallback), verbatim
  `lan_key`, `allowed_cidrs`, `no_key_peers`.
- Env: `AIGW_CONFIG_PATH` (default `~/.config/aigw/config.yaml`),
  `AIGW_CACHE_DIR` (logs, locks, state; default `~/.cache/aigw`).

## Install as a user systemd service

```sh
ROOT=/path/to/aigw                  # the checkout
UNIT_DIR=~/.config/systemd/user
mkdir -p "$UNIT_DIR"
sed "s|@REPO@|$ROOT|g" "$ROOT/systemd/aigw.service" > "$UNIT_DIR/aigw.service"
systemctl --user daemon-reload
systemctl --user enable --now aigw.service
journalctl --user -u aigw -f
```

Presets survive gateway restarts (child processes are left running and
re-adopted via lock files).

## Layout

- `src/` — tokio/axum service: `config.rs` (file schema + validation),
  `seed.rs` (one-shot config merge), `server.rs` (routes + auth),
  `hub.rs` (queue, grants, retention gate, pending swaps), `runtime.rs`
  (spawn / health-wait / stop, crash restart, adoption), `upstream.rs`
  (wire mapping + forwarding), `ui_metrics.rs` (host/GPU scrape).
- `ui/` + `ui-components/` — dashboard frontend (Rust → wasm).
- `web/` — static page shell + styles; `web/pkg/` is the built bundle.
- `systemd/` — unit template. `./dev.sh` runs the debug build with the
  page dev-server (hot reload; needs the `wasm32-unknown-unknown`
  target + `wasm-bindgen` 0.2.129).

## License

MIT — see [LICENSE](LICENSE).

## References

- [chat / harness](https://github.com/mikesmullin/chat) — the conversation app; routes its model calls through aigw.
- [factory](https://github.com/mikesmullin/factory) — the factory app; its runs' model calls go through aigw.
- [sandbox](https://github.com/mikesmullin/sandbox) — the isolated execution backend.
- [angela](https://github.com/mikesmullin/angela) — the conversation engine.
- [agl](https://github.com/mikesmullin/agl) — the agent/model config layer.
