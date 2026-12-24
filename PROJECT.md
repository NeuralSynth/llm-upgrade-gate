# LLM Upgrade Gate: Project Specification

**Applies to version 0.3.0 | Status: all version 1 requirements are implemented, with [two stated exceptions](#r7-quality)**

`llm-upgrade-gate` is a command-line tool, written in Rust, for teams that host their own LLMs. It answers one question:

> **After I change my serving setup, will my own requests still get equally good responses?**

A change can be a new engine version, quantization, chat template, tool parser or serving flag.

This document defines what the tool must do and what it leaves out. For usage see [README.md](README.md), for the design see [ARCHITECTURE.md](ARCHITECTURE.md), and for results see [REPORT.md](REPORT.md).

## Contents

1. [Motivation](#1-motivation)
2. [Scope](#2-scope)
3. [Workflow](#3-workflow)
4. [Requirements](#4-requirements)
5. [Validation](#5-validation)
6. [Risks](#6-risks)
7. [Roadmap](#7-roadmap)

## 1. Motivation

- **Serving changes can break output without raising an error.** Public examples include [vLLM #61100](https://github.com/vllm-project/vllm/issues/61100), incoherent text after an upgrade, and [vLLM #42801](https://github.com/vllm-project/vllm/issues/42801), where the MMLU score fell from 0.99 to 0.91 between versions.
- **LLM output varies between runs.** A plain text comparison raises false alarms, so normal variation must be separated from real damage.

Related tools cover neighbouring problems:

| Tool | Covers | Leaves open |
|---|---|---|
| [inference-doctor](https://github.com/dundysm/inference-doctor) | Speed, with pass, fail and inconclusive verdicts | Whether responses are still correct |
| [slogate](https://github.com/dlinlabs/slogate) | Speed, plus four fixed prompts | A team's own requests |
| [K2-Vendor-Verifier](https://github.com/MoonshotAI/K2-Vendor-Verifier) | Tool-call accuracy | A statistical verdict and other checks |
| [AIPerf](https://github.com/ai-dynamo/aiperf) | Load testing, trace replay and benchmark accuracy | An old-versus-new verdict on a team's own responses |

## 2. Scope

### In scope

- Response correctness for OpenAI-compatible chat completions
- Comparison of an old and a new setup, using the team's own requests
- A verdict that can be used in CI

### Out of scope

- Finding the fastest settings
- Speed verdicts; latency is reported for information only
- Using another LLM to judge answers
- Starting or managing model servers
- Capturing live traffic, or providing a proxy, dashboard or hosted service
- APIs other than OpenAI chat completions

## 3. Workflow

```bash
# 1. Record the old setup twice. The second run measures normal variation.
llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out old-1.jsonl
llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out old-2.jsonl

# 2. Switch to the new setup and record once.
llm-upgrade-gate record --url http://localhost:8000 --requests traffic.jsonl --out new.jsonl

# 3. Compare. No server is needed.
llm-upgrade-gate compare --old old-1.jsonl --control old-2.jsonl --new new.jsonl
```

Recording and comparing are separate, so the two setups never need to run at the same time. One GPU is enough.

## 4. Requirements

### R1. Input

- Read JSONL with one request per line.
- Check the whole file before sending anything, and report bad lines and duplicate IDs by line number.

| Field | Required | Meaning |
|---|---|---|
| `id` | Yes | Unique identifier |
| `body` | Yes | An OpenAI chat-completions request |
| `expect` | No | The exact correct answer |
| `expect_tools` | No | The correct tool calls |
| `group` | No | A name shared by variations of the same prompt |
| `at_ms` | No | When to send the request |

### R2. Recording

- Send requests to any OpenAI-compatible `/v1/chat/completions` endpoint.
- Follow `at_ms` when every request has it; otherwise send as fast as the concurrency limit allows.
- Limit concurrency (`--concurrency`, default 8) and the time for each request (`--timeout`, default 120 s).
- Support streamed and plain replies, and join streamed text and tool-call fragments correctly.
- Save the text, tool calls, finish reason, HTTP status or error, time to first token (streaming only) and total time.
- Save failures as results. Never retry, because a retry hides the problem being measured.
- Never overwrite an existing recording.
- Store a hash of the request file and an optional `--label`.

### R3. Checks

Each check returns pass, fail or not applicable for each response.

| Check | Fails when | Applies to |
|---|---|---|
| `completed` | HTTP error, timeout, no text and no tool call, a finish reason of `abort` or `error`, or a stream with no finish reason | Every request |
| `not_truncated` | The finish reason is `length` | Completed responses |
| `valid_json` | The response does not parse, or breaks the supplied schema | Requests that ask for JSON |
| `valid_tool_call` | Unknown tool, arguments that do not parse, or arguments that break the tool's schema | Responses with tool calls |
| `same_tool_choice` | The tools called, or how many times, differ from the first old recording | Requests that offer tools |
| `expected_answer` | The trimmed response differs from `expect` | Requests with `expect` |
| `expected_tools` | The calls differ from `expect_tools` in number, name or a listed argument | Requests with `expect_tools` |

- A response that did not complete also fails `valid_json`, `same_tool_choice`, `expected_answer` and `expected_tools` where they apply, so an outage cannot hide a regression.
- Tool calls are inspected and **never executed**.
- Differences in free text are reported but never affect the verdict, because different wording is not necessarily worse.

### R4. Verdict

For each check, compare the failure rates of the old and new recordings on the same requests, with a 90% confidence interval for the increase. `same_tool_choice` compares the new recording with the control instead.

| Verdict | Rule |
|---|---|
| **PASS** | The whole interval is at or below the allowed increase (`--margin`, default 2 percentage points) |
| **FAIL** | The whole interval is above the allowed increase, using a stricter interval when several checks apply |
| **INCONCLUSIVE** | Anything else |

- **Overall result:** FAIL if any check fails; otherwise INCONCLUSIVE if any applicable check is undecided; otherwise PASS.
- **Several checks:** share the 5% chance of a false FAIL between the checks that apply.
- **Groups:** count requests with the same `group` as one piece of evidence.
- **Interval:** use Tango's paired score method, which still works when there are no failures.
- **Unreliable old setup:** return INCONCLUSIVE when the control clearly differs from the first old recording, or when the old setup failed a check every time.
- **Mismatched input:** refuse to compare recordings made from different request files.

With no failures on either side, a PASS needs 133 separate applicable requests at a 2-point margin, or 268 at 1 point.

### R5. Output

- Show the overall verdict, then the old rate, new rate, interval, sample size and verdict of each check.
- Show up to five newly failing requests per check, with old and new responses side by side.
- Show median and p95 latency for each recording, marked as information only.
- Provide machine-readable output with a version number (`--json`).

| Exit code | Meaning |
|---|---|
| `0` | PASS |
| `1` | FAIL |
| `2` | INCONCLUSIVE |
| `3` | Usage or file error |

### R6. Security and privacy

- Read the API key only from an environment variable, and never print it.
- Remove the key from saved errors. Also remove it from normal replies if it has 12 or more characters. A shorter key can be an ordinary word, so warn instead of changing a correct answer.
- Send data only to the given URL. No telemetry.
- Warn users that recordings contain real prompts and responses.
- Treat model output as untrusted, and remove terminal control characters before printing it.

### R7. Quality

- Support Linux, Windows and macOS, with formatting, lint and test checks in CI.
- Run all tests without a GPU, using a fake server that can send bad JSON, wrong tools, errors, delays and split streams.
- Check the interval code against independently computed values.
- Meet these limits, each measured over 1,000 simulated comparisons. The first two must also hold when marked groups fail together:

| Scenario | Limit | Met |
|---|---|---|
| Nothing changed | At most 5% FAIL | Yes |
| Failures rise by 2.5 or 3 points | At most 5% PASS | Yes |
| Failures rise by 10 points, with 500 requests | At least 95% FAIL | Only when up to 5% of responses already fail |

**Exceptions:**

- With 10% of responses already failing, 78.5% of 10-point increases are caught with 500 requests, and 97.9% with 1,000.
- When linked requests are not marked with `group`, the first two limits can be broken by a wide margin. See [BENCHMARKS.md](BENCHMARKS.md#failures-that-come-in-groups).

## 5. Validation

The tool must be shown to work on real servers, with the requests, recordings, commands and versions published.

| Scenario | Expected | vLLM | llama.cpp |
|---|---|---|---|
| Nothing changed | Not FAIL | PASS | PASS |
| Broken setting (tool parser or chat template) | FAIL on a tool check | FAIL | FAIL |
| Quantized model | Publish whatever it shows | INCONCLUSIVE | FAIL |

The public vLLM regressions in [section 1](#1-motivation) need models too large for the 6 GB GPU used here. Reproducing one on rented hardware remains a stretch goal. Details are in the [vLLM demo](demo/README.md) and the [llama.cpp demo](demo/llama-cpp/README.md).

## 6. Risks

| Risk | Response |
|---|---|
| Serving engines or related tools add their own response checks | Stay focused on a statistical verdict for a team's own requests, across servers |
| The problem is less common than expected | Collect upgrade experiences from teams before building larger features |
| Users trust PASS too much | State what each run could not check, and return INCONCLUSIVE when evidence is weak |
| Recordings expose private data | Ignore recordings in Git, warn in the documentation, and send no telemetry |

## 7. Roadmap

| Milestone | Delivers | Done when | Status |
|---|---|---|---|
| **M1. Record** | R1, R2, R6 and the fake server | Recordings match what the fake server sent, including streamed tool calls | Done |
| **M2. Compare** | R3, R4 and R5 | The simulation limits in R7 are met | Done, with the exceptions in R7 |
| **M3. Prove** | Demos, documentation, CI and releases | Someone outside the project repeats the demo from its README | Awaiting an independent repeat |
| **M4. Find the cause** | A report of which change introduced the failures | To be defined | Not started |

**M4** will compare recordings in which one thing changed at a time, such as the engine version, quantization, chat template or tool parser. Its requirements will be written after M3, using feedback from real upgrades.

To suggest a change to this plan, see [CONTRIBUTING.md](CONTRIBUTING.md#suggest-a-feature).
