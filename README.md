# LLM Upgrade Gate

Answers one question for teams hosting their own LLMs: **after I change my serving setup, will my own requests still get equally good responses?**

**Status:** `gate record` works. `gate compare`, which gives the verdict, is next. See [PROJECT.md](PROJECT.md).

> **Recordings contain your real prompts and responses. Do not commit or share them.** This repository ignores `*.jsonl` for that reason.

## Record

```bash
cargo build --release
./target/release/gate record --url http://localhost:8000 --requests traffic.jsonl --out old-1.jsonl
```

`--concurrency` (default 8), `--timeout` (seconds, default 120) and `--label` are optional. If the server needs an API key, set `GATE_API_KEY`.

The request file has one JSON object per line:

```json
{"id": "q1", "body": {"model": "my-model", "messages": [{"role": "user", "content": "What is 6 x 7? Reply with the number only."}]}, "expect": "42", "at_ms": 0}
```

- `id` is unique and `body` is an OpenAI chat-completions request, sent exactly as written.
- `expect` (optional) is the exact correct answer.
- `at_ms` (optional) is when to send, in milliseconds. It is used only if every request has it.

## Good to know

- Failed requests are saved as results and never retried, so the exit code is 0 even if some failed. Usage and file errors exit with 3.
- An interrupted recording keeps what had arrived. Delete it before recording to the same path again.
- Data goes only to `--url`. Redirects and proxy settings are ignored.

## Develop

`cargo test` needs no GPU or model. It uses a fake server in `tests/common/mod.rs`.

## License

[Apache-2.0](LICENSE)
