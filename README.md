# paigasus-example-agent

A small example agent that uses the
[Paigasus Helikon](https://github.com/SMK1085/paigasus-helikon) SDK. It speaks AG-UI 1.0
over HTTP, and it uses a model through a gateway that speaks the Anthropic Messages API.

> [!WARNING]
> **This is an example. It is not for production use.**
>
> - **The agent has no authentication unless you set `AGENT_BEARER_FILE`.** Each caller who
>   can connect can then use your model and cause costs.
> - **Run it behind a network rule** that lets only the intended callers connect, for example
>   a Kubernetes NetworkPolicy or a firewall. It listens on all addresses of its host.
> - The agent has no TLS. Without TLS in front of it, the messages and the bearer value go
>   through the network as plain text.

## Endpoints

| Endpoint | Function |
|---|---|
| `POST /ag-ui` | Starts a run. The answer is an SSE stream of AG-UI events. |
| `GET /healthz` | Gives `200`. It needs no bearer value, and it does not check the gateway. |

The agent listens on `0.0.0.0:8080`.

## Settings

| Variable | Necessary | Value |
|---|---|---|
| `MODEL` | yes | The model name that the gateway knows |
| `GATEWAY_URL` | yes | The base URL of the gateway. The agent adds `/v1/messages`. |
| `GATEWAY_API_KEY_FILE` | yes | The path of a file with the API key. The agent sends the key in the header `x-api-key`. |
| `AGENT_BEARER_FILE` | no | The path of a file with the bearer value that each caller must send. If it is not set, the agent logs a warning at the start. |

The agent reads the files one time, at the start. Restart it after a change. If a setting is
wrong, or if a file is missing or empty, the agent does not start.

## Behavior

- A run has a maximum of 6 model calls. Each answer has a maximum of 1024 tokens.
- The tool `add` adds whole numbers.
- The tool `wait` waits from 1 to 900 seconds. During this time the run sends no AG-UI event,
  only an SSE comment at intervals. Use it to test the timeouts of a client or a proxy.
- If the gateway sends nothing for 120 seconds, the run ends with an error. The agent follows
  no redirect, so the key goes only to the host in `GATEWAY_URL`.
- The agent keeps no conversation. The client sends all messages with each run.
- After SIGTERM, the agent accepts no new connection. Open runs have 20 seconds to end.
- The log does not contain the key, the messages or the answers. `RUST_LOG` has no effect.
  For a failed run, the log and the client show only that it failed. Look for the cause in the
  log of the gateway.

## Try it with no key

The example `fake_model` takes the place of a gateway. It costs nothing.

```sh
cargo run --example fake_model   # listens on 127.0.0.1:9090
```

In a second terminal:

```sh
echo fake-key > /tmp/gateway-key
MODEL=some-model GATEWAY_URL=http://127.0.0.1:9090 \
  GATEWAY_API_KEY_FILE=/tmp/gateway-key cargo run
```

In a third terminal:

```sh
curl -N localhost:8080/ag-ui -H 'content-type: application/json' -d '{
  "threadId": "thread-1",
  "runId": "run-1",
  "messages": [{"id": "message-1", "role": "user", "content": "What is 2 + 3?"}]
}'
```

The last event is `RUN_FINISHED`. If you set `AGENT_BEARER_FILE`, add the header
`Authorization: Bearer <value>`.

## Container image

Each push to `main` makes the image `ghcr.io/smk1085/paigasus-example-agent:<commit SHA>`
for `linux/arm64`. There is no tag `latest`. The workflow prints the digest. Use the digest
in a deployment:

```sh
docker run --read-only --cap-drop ALL --publish 127.0.0.1:8080:8080 \
  --volume "$PWD/gateway.key:/run/gateway/key:ro" \
  --env MODEL=some-model \
  --env GATEWAY_URL=https://gateway.example \
  --env GATEWAY_API_KEY_FILE=/run/gateway/key \
  ghcr.io/smk1085/paigasus-example-agent@sha256:<digest>
```

The image contains only the program and a CA bundle. The program runs as user `65532`, and
this user must be able to read the key file. The image needs no writable file system.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
docker build --platform linux/arm64 --tag paigasus-example-agent:test .
scripts/smoke-test.sh paigasus-example-agent:test
```

The smoke test starts the image, does one run against the fake model, and removes the
container. It needs Docker, a Rust toolchain and `curl`.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT),
at your option.
