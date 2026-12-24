# LLM Upgrade Gate

A Rust command-line tool that answers one question for teams hosting their own LLMs:

> **I am about to change my serving setup. Will my own requests still get equally good responses?**

A "change" is a new engine version, quantization, chat template, tool parser or serving flag.

The package and command are both called `llm-upgrade-gate`. The name was free on crates.io on 2026-12-24.

## Why it should exist

- Serving upgrades can break output without raising an error. Examples: [vLLM #61100](https://github.com/vllm-project/vllm/issues/61100) (incoherent text after an upgrade) and [vLLM #42801](https://github.com/vllm-project/vllm/issues/42801) (MMLU fell from 0.99 to 0.91 between versions).
- LLM output varies between runs, so a plain diff raises false alarms. The tool must separate normal variation from real damage.

| Existing tool | What it covers | What it leaves open |
|---|---|---|
| [inference-doctor](https://github.com/dundysm/inference-doctor) | Speed, with pass/fail/inconclusive verdicts | Whether the responses are still right |
| [slogate](https://github.com/dlinlabs/slogate) | Speed, plus four fixed prompts | Your own requests |
| [K2-Vendor-Verifier](https://github.com/MoonshotAI/K2-Vendor-Verifier) | Tool-call accuracy | Statistical verdict, other checks |
| [AIPerf](https://github.com/ai-dynamo/aiperf) | Load testing, trace replay, benchmark accuracy | Old-vs-new verdict on your own responses |

**Focus: response correctness.** Speed verdicts are already covered by inference-doctor, so v1 only reports speed.

## How it is used

```bash
# 1. Record the old setup twice. The second run measures normal variation.
llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out old-1.jsonl
llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out old-2.jsonl

# 2. Switch to the new setup and record once.
llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out new.jsonl

# 3. Compare. No server is needed.
llm-upgrade-gate compare --old old-1.jsonl --control old-2.jsonl --new new.jsonl
```

Recording and comparing are separate so that old and new never need to run at the same time. One GPU is enough.

## Version 1 requirements

### R1. Input
- [x] Read JSONL, one request per line: `id` (unique), `body` (an OpenAI chat-completions request), and optional `at_ms` (send time), `expect` (the exact correct answer) and `expect_tools` (the correct tool calls, added in 0.2.0).
- [x] Check the whole file before sending anything. Report bad lines and duplicate IDs by line number.

### R2. Record
- [x] Send requests to any OpenAI-compatible `/v1/chat/completions` endpoint.
- [x] Use `at_ms` for timing when every request has it; otherwise send as fast as the concurrency limit allows.
- [x] Limit concurrency (`--concurrency`, default 8) and time out each request (`--timeout`, default 120 s).
- [x] Support streaming and non-streaming requests, joining streamed text and tool-call fragments correctly.
- [x] Save the response text, tool calls, finish reason, HTTP status or error, time to first token (streaming only) and total time.
- [x] Save failures as results. Never retry silently, because that hides the problem being measured.
- [x] Refuse to overwrite an existing output file.
- [x] Store a hash of the request file and an optional `--label` in the output.

### R3. Checks
Each check gives pass, fail or not applicable for each response.

| Check | Fails when | Applies to |
|---|---|---|
| `completed` | HTTP error, timeout, no text and no tool call, a finish reason of `abort` or `error`, or a stream with no finish reason | Every request |
| `not_truncated` | Finish reason is `length` | Completed responses |
| `valid_json` | The response does not parse, or breaks the supplied schema | Requests that ask for JSON |
| `valid_tool_call` | Unknown tool, arguments that do not parse, or arguments that break the tool's schema | Responses with tool calls |
| `same_tool_choice` | The tools called, or how many times, differ from `old-1` | Requests that offer tools |
| `expected_answer` | The trimmed response differs from `expect` | Requests with `expect` |
| `expected_tools` | The calls differ from `expect_tools`, in number, name or a listed argument | Requests with `expect_tools` |

- [x] A response that did not complete also fails `valid_json`, `same_tool_choice`, `expected_answer` and `expected_tools` where they apply, so an outage cannot hide a regression.
- [x] Tool calls are only inspected, **never executed**.
- [x] Report how often free text differs from `old-1`, with the same figure for the control. This never affects the verdict: different wording is not necessarily worse.

### R4. Verdict
For each check, compare the failure rates of `old-1` and `new` on the same requests, with a 90% confidence interval for the increase. `same_tool_choice` has no failure rate for `old-1`, so it compares `new` with the control instead.

| Verdict | Rule |
|---|---|
| **FAIL** | The whole interval is above the allowed increase (`--margin`, default 2 percentage points), using a stricter interval when several checks apply |
| **PASS** | The whole interval is at or below the allowed increase |
| **INCONCLUSIVE** | Anything else |

- [x] Share the 5% chance of a false FAIL between the checks that apply. Added in M2: without this, a setup where 10% of responses already failed got a false FAIL in 5.9% of simulated comparisons, above the 5% limit in R7.
- [x] Use a paired score interval (Tango's method), which still works when there are no failures. A simple bootstrap would report false certainty there.
- [x] Return INCONCLUSIVE for every check whose control run also fails against `old-1`: the old setup is not stable enough to judge. This does not apply to `same_tool_choice`, which already uses the control.
- [x] Also return INCONCLUSIVE when the control run is clearly *better* than `old-1`, or when the old setup failed a check every time. Added after review: otherwise a bad old run could excuse a bad new one.
- [x] Overall result: FAIL if any check fails; otherwise INCONCLUSIVE if any applicable check is undecided; otherwise PASS.
- [x] Refuse to compare recordings made from different request files.
- [x] Show the sample size. With no failures on either side, a PASS needs about 135 applicable requests at a 2-point margin, or about 270 at 1 point.

### R5. Output
- [x] Terminal summary: overall verdict, then each check's old rate, new rate, interval, sample size and verdict.
- [x] Up to five newly failing requests per check, showing the old and new responses side by side.
- [x] Median and p95 latency for each recording, marked as information only.
- [x] `--json` for machine-readable output, with a version number (added in 0.2.0).
- [x] Exit codes for CI: `0` PASS, `1` FAIL, `2` INCONCLUSIVE, `3` usage or file error.

### R6. Safety and privacy
- [x] Read the API key from an environment variable only. Never print or save it.
- [x] Send data only to the given URL. No telemetry.
- [x] Warn in the README that recordings contain real prompts and responses and must not be committed.
- [x] Treat model output as untrusted: strip terminal control characters before printing it.

### R7. Quality
- [x] Runs on Linux and Windows. CI runs `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test`.
- [x] No GPU needed for tests: use a small fake server that can inject bad JSON, wrong tools, errors, delays and split streaming chunks.
- [x] Check the interval code against published or independently computed values.
- [x] Simulate 1,000 comparisons with no real change: at most 5% may return FAIL overall.
- [x] Simulate a 10-point increase in failures over 500 requests: at least 95% must return FAIL. Met when up to 5% of responses already fail; at 10% already failing, about 79% are caught.
- [x] Simulate increases of 2.5 and 3 points, just above the 2-point margin: at most 5% may return PASS. Added in 0.2.0.

## Demo that proves it works

The two vLLM bugs above need a 70B model and an eight-GPU server, so they will not run on a 6 GB laptop GPU. Use a small tool-calling model (about 0.5B to 1.5B) in vLLM through Docker or WSL2 instead:

1. **No change:** same setup on both sides. Expected: not FAIL. **Result: PASS.**
2. **Broken setup:** switch to the wrong tool parser or a faulty chat template. Expected: FAIL on a tool check. **Result: FAIL.**
3. **Real change:** compare two vLLM versions or quantizations. Publish whatever it shows. **Result: INCONCLUSIVE** for a quantized model.

- [x] Publish the request file, recordings, exact commands and versions for all three, using synthetic or openly licensed requests. Published in [demo](demo/README.md).
- [x] Repeat the demo on a second server, llama.cpp. Added in 0.2.0: PASS with no change, FAIL with a wrong chat template, FAIL with a much smaller quantization.
- [ ] Stretch goal: rent a GPU and reproduce a public vLLM regression.

## Build order

| Milestone | Delivers | Done when |
|---|---|---|
| **M1. Record** | R1, R2, R6, fake server | Recordings match what the fake server sent, including streamed tool calls |
| **M2. Compare** | R3, R4, R5 | Both simulation targets in R7 are met |
| **M3. Prove** | Demo, README, CI, first release | Someone else can repeat the demo from the README |
| **M4. Find the cause** | See below | Starts only after M3 |

**M4** is the main differentiator. Given recordings where one thing changed at a time (engine version, quantization, chat template or tool parser), report which change brought in the failures. Write its requirements after M3, using what the demo teaches.

## Not in version 1

- Finding the fastest settings (rigtune and others do this)
- Speed verdicts (use inference-doctor)
- Using another LLM to judge answers
- Starting or managing model servers
- Capturing live traffic, a proxy, a dashboard or a hosted service
- APIs other than OpenAI chat completions

## Suggested crates

`tokio`, `reqwest`, `serde`, `serde_json`, `clap`, `jsonschema`. Write the interval calculation by hand: it is small, and it is the part worth explaining in an interview.

## Startup check

Treat this as an open-source project until there is evidence of demand. After M3, ask 10 teams that run vLLM:

> What broke in your last upgrade, and how did you find out?

- [ ] **Three or more painful stories:** ask whether they would run this on their next upgrade.
- [ ] **Fewer than three:** keep it as a portfolio project.

The main risk is that vLLM, AIPerf or inference-doctor adds response checks.

## Open decisions

- [x] Final name: `llm-upgrade-gate`
- [x] License: Apache-2.0
- [x] Demo model and request set: Qwen2.5-1.5B-Instruct with 650 synthetic requests
