# AGENTS.md

- please do not commit code comments or unit tests in this repo (ie. we treat these as temporary and seek to avoid maintaining them)

## Build requirements

Use stable Rust and Cargo. The workspace manifests and `rustex1.json` expect a
checkout of [rustex1](https://github.com/mikesmullin/rustex1) at
`/workspace/rustex1`. Cargo needs its `devserver` and `kit` crates even when
building only the gateway.

The [Quick Start](README.md#quick-start) uses `llama-server` on `PATH` and a
GGUF chat model. Set `server_bin` to use a specific executable. A remote-only
configuration needs neither the local server nor a model file.

The dashboard builds with the `wasm32-unknown-unknown` target and
`wasm-bindgen-cli` 0.2.129. For development, `./dev.sh` sets up missing
tools and runs the debug build with hot reload. To prepare a release build
with the dashboard, run the following from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked
cargo build --release
```

## Configuration

The gateway reads `~/.config/aigw/config.yaml` unless `AIGW_CONFIG_PATH` is
set. Keep the file at mode `600` because it can contain credentials.
`AIGW_CACHE_DIR` defaults to `~/.cache/aigw` and holds logs, locks and state.

For LAN access, adapt the listen address and subnet to your network. This
example adds a remote provider alongside a local preset. Set `AIGW_LAN_KEY`
and `OPENROUTER_API_KEY` in the gateway's environment and replace the model
paths and provider model ID with your own.

```yaml
listen: 0.0.0.0:1234
default_model: local:qwen
auth:
  lan_key_env: AIGW_LAN_KEY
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
    apiKey: $OPENROUTER_API_KEY
    concurrency: 4
    models:
      deepseek:
        id: deepseek/deepseek-chat
        contextWindow: 131072
```

- LAN clients send `Authorization: Bearer <LAN key>`. The gateway checks
  `auth.lan_key_env`, then `LLM_PROXY_API_KEY`, then `auth.lan_key`.
  `allowed_cidrs` restricts non-loopback peers. Only IP addresses in
  `no_key_peers` skip the key check.
- The listener uses HTTP by default. To serve HTTPS, set `tls.cert` and
  `tls.key` to the certificate and private key paths. Relative paths resolve
  from the configuration file's directory. With TLS configured, plain-HTTP
  requests to either port get a 301 redirect to the same `https://` URL.
- The control panel is served separately on `ui_listen` (default
  `0.0.0.0:3019`, same TLS setting as `listen`) at `/runtime`, with its
  `/runtime/api/*` endpoints. Both assets and API are available to peers
  allowed by `allowed_cidrs` without a key; empty `allowed_cidrs` leaves
  the panel open to any peer that can reach the port. Set
  `ui_listen: ""` to disable it. The API listener does not serve the panel.
- Local presets use `model` for a GGUF file or `server_bin` and `artifact`
  for a custom backend. `args` accepts flags and pairs. Set `--port` to a
  different port from the gateway. Adjust `context_window`, `health_path`
  and `health_timeout_secs` for the server. The dashboard labels embedding
  and vision models with `jev` and `vlm`. Set `image: false` on a preset
  that explicitly lacks image support: image content parts in chat requests
  routed to it are dropped before forwarding instead of erroring upstream.
- Remote models inherit the provider's `concurrency` limit and `compat`
  settings unless overridden per model. The gateway sends the provider's
  model `id` and injects the provider key when forwarding the request.

### Import existing configurations

`aigw seed` imports presets from `~/.config/inference/config.yaml` and
providers from `~/.config/agl/config.yaml`. Review the proposed aliases,
default model and port conflicts before writing the file.

```sh
./target/release/aigw seed --dry-run
./target/release/aigw seed --out ~/.config/aigw/config.yaml
```

## Routing and scheduling

For `model: "default"`, the gateway picks the first running, enabled local
preset with `llm: true` in alphabetical order. If none qualifies, it uses
`default_model`. Use `local:<preset>` or `<provider>:<alias>` to select a
specific model for one request.

Presets that share a port cannot run together. A preset with `exclusive: true`
conflicts with every other local preset. Before a swap, the scheduler waits
for in-flight requests and active sessions to finish. Under `queue`,
`max_wait_secs` limits queue time, `gate_timeout_secs` limits the wait for a
swap and `quiet_timeout_secs` controls when an idle session expires.

The runtime supervises model servers, restarts them after crashes and uses
lock files to adopt surviving processes when the gateway restarts.

## API reference

| Method and path | Purpose |
| --- | --- |
| `POST /v1/chat/completions` | Chat with streaming SSE or a JSON response |
| `POST /v1/embeddings` | Generate embeddings |
| `POST /v1/systemone` | Request a single typed answer |
| `GET /v1/models` | List model references, kinds and configured defaults |
| `GET /v1/prices` | Read prices in USD per million tokens |
| `POST /admin/presets/{name}/start`, `POST /admin/presets/{name}/stop` | Control a local preset from loopback |
| `POST /admin/turns`, `POST /admin/abort` | Register turns or abort in-flight work |
| `GET /state`, `GET /metrics`, `GET /logs/{alias}` | Inspect state, Prometheus metrics and log tails |
| `GET /runtime` (on `ui_listen`, default `0.0.0.0:3019`) | View the dashboard and control presets |

## User systemd service

After building the release binary, run these commands from the checkout.
The unit starts the gateway with the default configuration path.

```sh
UNIT_DIR="$HOME/.config/systemd/user"
mkdir -p "$UNIT_DIR"
sed "s|@REPO@|$PWD|g" systemd/aigw.service > "$UNIT_DIR/aigw.service"
systemctl --user daemon-reload
systemctl --user enable --now aigw.service
journalctl --user -u aigw -f
```
