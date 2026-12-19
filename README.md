<img src="docs/aigw.png" width="128" alt="A gold route forks through three purple rings for local models and one teal ring for remote providers">

# aigw

Share local and hosted AI models across your LAN through one OpenAI-compatible
API. When two apps need different models on the same GPU, switching models
can interrupt a reply. Using a hosted model often means copying a provider
key to every machine.

Point your apps at `aigw` and keep provider keys on the gateway. Ask for
`default` to reuse a chat model that's already loaded. If two models
can't fit on the GPU together, mark one as exclusive. When you start the
other model, `aigw` waits for active sessions to finish before switching.

![Runtime dashboard showing GPU usage, a running model and its live logs](docs/screenshot.png)

## Quick Start

Check the [build requirements](AGENTS.md#build-requirements), then create
`~/.config/aigw/config.yaml` with the path to your GGUF chat model.

```yaml
listen: 127.0.0.1:1234
default_model: local:chat
local:
  chat:
    llm: true
    model: /path/to/model.gguf
    args: [[--port, 1241]]
```

Start the gateway from the repository root.

```sh
cargo run --release -- run
```

In another terminal, start the `chat` preset and send a message.

```sh
curl -X POST 'http://127.0.0.1:1234/admin/presets/chat/start?block_secs=600'
curl http://127.0.0.1:1234/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"default","messages":[{"role":"user","content":"Say hello."}]}'
```

Open the [runtime dashboard](http://127.0.0.1:3019/runtime) to check GPU
usage or stop the model. This example accepts local connections only. See
[configuration](AGENTS.md#configuration) to connect other machines or add
a hosted model.

## References

- [chat](https://github.com/mikesmullin/chat) and [factory](https://github.com/mikesmullin/factory) send model requests through `aigw`.
- [inference](https://github.com/mikesmullin/inference) and [agl](https://github.com/mikesmullin/agl) provide configurations you can import with `aigw seed`.
- [angela](https://github.com/mikesmullin/angela) handles conversations.
- [sandbox](https://github.com/mikesmullin/sandbox) runs tasks in isolation.
