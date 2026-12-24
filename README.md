# LLM Upgrade Gate

[![CI](https://github.com/NeuralSynth/llm-upgrade-gate/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NeuralSynth/llm-upgrade-gate/actions/workflows/ci.yml) [![Latest release](https://img.shields.io/github/v/release/NeuralSynth/llm-upgrade-gate)](https://github.com/NeuralSynth/llm-upgrade-gate/releases/latest) [![crates.io](https://img.shields.io/crates/v/llm-upgrade-gate)](https://crates.io/crates/llm-upgrade-gate) [![License](https://img.shields.io/github/license/NeuralSynth/llm-upgrade-gate)](LICENSE)

Answers one question for teams hosting their own LLMs: **after I change my serving setup, will my own requests still get equally good responses?**

It replays your requests against the old and new setups and compares the responses. Here, a vLLM server was given the wrong tool parser. Every request still returned HTTP 200:

```
FAIL  (650 requests, up to 2 points more failures allowed)

failure rate          old     new   increase (90% interval) requests  verdict
completed            0.0%   15.4%   +15.4 (+13.2 to +17.9)       650  FAIL
not_truncated        0.0%    0.0%   +0.0 (-0.5 to +0.5)          550  PASS
valid_json           0.0%   50.0%   +50.0 (+44.2 to +55.8)       200  FAIL
same_tool_choice*    0.0%   80.0%   +80.0 (+75.0 to +84.2)       200  FAIL
expected_answer      0.0%    0.0%   +0.0 (-1.3 to +1.3)          200  PASS
```

**Status:** version 0.3.0. It has been tried on one real vLLM server and one real llama.cpp server so far.

> **Recordings contain your real prompts and responses. Do not commit or share them.** This repository ignores `*.jsonl` for that reason.

## Does it work?

A [demo on vLLM](demo/README.md) with a small model gave PASS when nothing changed and FAIL with the wrong tool parser. That parser raised no errors, yet lost every tool call and half the JSON answers. The recordings are included, so you can check the verdicts without a GPU. A [second demo on llama.cpp](demo/llama-cpp/README.md) caught a wrong chat template the same way.

## Install

Download the program for Linux or Windows (64-bit Intel or AMD) or macOS (Apple silicon) from the [latest release](https://github.com/NeuralSynth/llm-upgrade-gate/releases/latest) and unpack it. Linux needs Ubuntu 22.04, Debian 12 or newer. If macOS refuses to open it, run `xattr -d com.apple.quarantine llm-upgrade-gate` in the unpacked folder.

From version 0.2.1, you can check that a download was built from this repository with the [GitHub CLI](https://cli.github.com): `gh attestation verify <file> --repo NeuralSynth/llm-upgrade-gate`.

With [Rust](https://rustup.rs) and a C compiler, you can also install it from [crates.io](https://crates.io/crates/llm-upgrade-gate), including on other systems:

```bash
cargo install --locked llm-upgrade-gate
```

The commands below assume you are in the unpacked folder. After `cargo install`, leave out the `./`.

## Record

```bash
./llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out old-1.jsonl
```

`--concurrency` (default 8), `--timeout` (seconds, default 120) and `--label` are optional. If the server needs an API key, set `GATE_API_KEY`. Use one with 12 or more characters: a shorter key is saved if a reply repeats it.

The request file has one JSON object per line:

```json
{"id": "q1", "body": {"model": "my-model", "messages": [{"role": "user", "content": "What is 6 x 7? Reply with the number only."}]}, "expect": "42", "at_ms": 0}
```

- `id` is unique and `body` is an OpenAI chat-completions request, sent exactly as written.
- `expect` (optional) is the exact correct answer.
- `expect_tools` (optional) lists the tool calls that must be made, in any order: `[{"name": "pay", "arguments": {"to": "Asha"}}]`. Only the arguments you list are compared, and `[]` means no tool should be called.
- `group` (optional) is a name shared by variations of the same prompt, such as `"refund"`. Each group counts as one piece of evidence, so 10 near-identical requests are not mistaken for 10 separate findings.
- `at_ms` (optional) is when to send, in milliseconds. It is used only if every request has it.

## Compare

Record the old setup twice, so normal variation can be measured. Then switch to the new setup and record once.

```bash
./llm-upgrade-gate compare --old old-1.jsonl --control old-2.jsonl --new new.jsonl
```

| Verdict | Exit code | Meaning |
|---|---|---|
| PASS | 0 | Any increase in failures is within `--margin` (default 2 percentage points) |
| FAIL | 1 | At least one check got worse by more than the margin |
| INCONCLUSIVE | 2 | Too few requests, or the old setup is too unstable or too broken to judge |

It checks that responses complete, are not cut off, contain valid JSON and tool calls, pick the same tools as before, and match `expect` and `expect_tools`. Tool calls are never executed. `--json` prints the full report, **including your responses**.

**If you get INCONCLUSIVE too often,** the usual cause is an old setup that fails at random. In order of effect:

1. **Make the old setup steadier.** Fix or remove requests that fail only sometimes, and use temperature 0 where your application does too.
2. **Add more different prompts.** More copies of the same prompt help little.
3. **Choose a wider `--margin` before you record,** if you can accept that many more failures. Do not widen it afterwards to get a PASS.

**In CI,** run both commands as steps: the job fails on FAIL and INCONCLUSIVE, because their exit codes are not 0. Keep the job logs private, since `compare` prints some of your responses.

What it cannot see:

- **Fluent nonsense in plain chat.** Without an expected answer, a JSON format or tools, only completion and length are checked. The report counts these requests.
- **Valid but wrong tool arguments,** unless you list the right ones in `expect_tools`.
- **Linked failures you have not marked.** Requests without a `group` count as separate evidence. If many failures come from one short outage, record again before trusting the verdict.
- **Small regressions.** With no failures at all, a PASS needs 133 separate requests per check. If many responses already fail, it needs far more to be sure.

## Good to know

- Failed requests are saved as results and never retried, so the exit code is 0 even if some failed. Usage and file errors exit with 3.
- An interrupted recording keeps what had arrived. Delete it before recording to the same path again.
- Data goes only to `--url`. Redirects and proxy settings are ignored.

## Learn more

- [ARCHITECTURE.md](ARCHITECTURE.md): how it works and why
- [REPORT.md](REPORT.md): technical report with method, results and limits
- [BENCHMARKS.md](BENCHMARKS.md): verdict accuracy, speed and memory
- [PROJECT.md](PROJECT.md): requirements, scope and roadmap

## Get help and contribute

Ask questions in [Discussions](https://github.com/NeuralSynth/llm-upgrade-gate/discussions). **Stories about upgrades that broke your responses are especially useful,** even if this tool would have missed the problem.

`cargo test` needs no GPU or model. It uses a fake server in `tests/common/mod.rs`. See [CONTRIBUTING.md](CONTRIBUTING.md) to report a problem or send a change, and [SECURITY.md](SECURITY.md) for security problems. Everyone taking part is expected to follow the [code of conduct](CODE_OF_CONDUCT.md).

## License

[Apache-2.0](LICENSE)
