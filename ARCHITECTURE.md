# Architecture

How `llm-upgrade-gate` works inside, and why. For usage see [README.md](README.md); for requirements see [PROJECT.md](PROJECT.md).

## Overview

`llm-upgrade-gate` is one Rust program with two commands. They share nothing but recording files.

```mermaid
flowchart LR
    T[Request file] --> R[llm-upgrade-gate record]
    R <--> S[LLM server]
    R --> F[Recordings<br/>old-1, old-2, new]
    F --> C[llm-upgrade-gate compare]
    C --> V[Report and exit code]
```

Keeping them apart means the old and new setups never run at the same time, so one GPU is enough. It also means a verdict can be checked later by anyone who has the recordings.

## Source files

| File | Job |
|---|---|
| `src/main.rs` | Command line and exit codes |
| `src/requests.rs` | Reads and checks the request file |
| `src/record.rs` | Schedules and sends requests, writes the recording |
| `src/response.rs` | Turns plain and streamed replies into one saved form |
| `src/compare.rs` | Loads recordings, pairs the responses, builds the report |
| `src/checks.rs` | The seven checks on a single response |
| `src/interval.rs` | The confidence interval and the verdict rule |
| `src/report.rs` | Terminal and JSON output |
| `tests/common/mod.rs` | Fake server for the tests |

## Recording

1. **Check everything first.** The whole request file is read, and every bad line is reported, before anything is sent.
2. **Send.** A semaphore limits requests in flight. If every request has `at_ms`, requests are sent at those times, and `late_ms` records any delay.
3. **Read the reply.** Streamed replies are parsed byte by byte, because the network can split them anywhere, even inside a character. Text and tool-call fragments are joined into the same form as a plain reply.
4. **Save.** Each response is written as it arrives, so an interrupted run keeps what it had.

Two rules protect the measurement:

- **Request bodies are sent byte for byte.** Reordering the keys of a tool schema can change the prompt the model sees.
- **Failures are results.** Nothing is retried, because a retry would hide the problem being measured.

### Recording format

JSONL. The first line is a header, followed by one line per response in the order they finished.

| Header field | Meaning |
|---|---|
| `gate_recording` | Format version, currently 2. Version 1 files can still be compared |
| `requests_sha256` | Hash of the request file |
| `request_count` | Responses expected; fewer means the run was interrupted |
| `label` | Optional name for the setup |

| Response field | Meaning |
|---|---|
| `id`, `body`, `group`, `expect`, `expect_tools` | Copied from the request, so `compare` needs no other file |
| `late_ms` | Delay after `at_ms`, or null if timing was not used |
| `status`, `error` | HTTP status, and what went wrong if anything did |
| `text`, `tool_calls`, `finish_reason` | What the model returned |
| `ttft_ms`, `total_ms` | Time to first token (streaming only) and total time |

## Comparing

1. **Load** the three recordings. Incomplete files, different request files, or one file given twice are refused.
2. **Check** every response with the seven checks. Each gives pass, fail or not applicable.
3. **Pair** results by request, keeping only pairs where the check applies on both sides.
4. **Judge** each check from two counts: requests that failed only in the new run, and only in the baseline.
5. **Combine.** Any FAIL makes the result FAIL. Otherwise any INCONCLUSIVE makes it INCONCLUSIVE.

| Check | Question | Baseline |
|---|---|---|
| `completed` | Did a whole, usable response arrive? | `old` |
| `not_truncated` | Did it end before the length limit? | `old` |
| `valid_json` | Does it parse and match the schema? | `old` |
| `valid_tool_call` | Is the tool known, and are its arguments valid? | `old` |
| `same_tool_choice` | Were the same tools called as in `old`, the same number of times? | `control` |
| `expected_answer` | Does it match `expect`? | `old` |
| `expected_tools` | Were the calls in `expect_tools` made, and no others? | `old` |

`same_tool_choice` compares against `old` itself, so `old` has no failure rate. The control run supplies one: how often the unchanged setup picks different tools.

`expected_tools` compares listed arguments by value, so `5` equals `5.0`, and ignores arguments that are not listed. Whole numbers are compared exactly, because a long account number would lose digits as a decimal.

### The JSON report

`--json` starts with `report_version`, currently 1. It goes up when a field is removed or changes meaning. New fields and new checks can appear without a change, so scripts should ignore ones they don't know.

### The verdict

For each check, `llm-upgrade-gate` calculates a 90% confidence interval for the increase in failures, using Tango's score interval for paired data.

| Verdict | Rule |
|---|---|
| PASS | The whole interval is at or below the margin (2 points by default) |
| FAIL | The whole of a stricter interval is above the margin |
| INCONCLUSIVE | Neither |

- **Why paired:** the same requests are used on both sides, so only requests whose result changed carry information about the change.
- **Why Tango's method:** it still gives a sensible width when nothing failed. A simple bootstrap would claim certainty there.
- **Why FAIL is stricter:** with seven checks there are seven chances of a false alarm, so the 5% chance is shared between the checks that apply. [BENCHMARKS.md](BENCHMARKS.md#false-alarms) shows the effect.

**Groups:** requests with the same `group` are treated as if they always fail together. With `n` requests in groups of sizes `m`, the evidence is `n² / Σm²`: 500 requests in 50 equal groups are worth 50. The counts are scaled down to that size before the interval is calculated, so the rates stay the same and the interval gets wider. Without groups, nothing changes. Estimating from the data how closely each group is linked was tried and rejected: in simulations it gave a wrong PASS in up to 22% of cases.

A check is also INCONCLUSIVE when the old setup cannot serve as a reference: it failed every time, or its two runs clearly differ. The second rule skips `same_tool_choice`, which already uses the control run.

## Safety

| Risk | What `llm-upgrade-gate` does |
|---|---|
| API key leaks | Reads it only from `GATE_API_KEY`. Removes it from saved errors, and from normal replies if it has 12 or more characters. Warns about shorter keys, which can be ordinary words |
| Data sent elsewhere | Sends only to `--url`. Ignores proxies and redirects, and never fetches remote schemas |
| Model output controlling the terminal | Strips control and text-reordering characters |
| Tool calls doing something | Only inspects them, never runs them |
| Losing a recording | Refuses to overwrite a file |

Recordings themselves are **not** encrypted or anonymised. They hold real prompts and responses.

## Known limits

- **Unmarked groups:** requests without a `group` count as separate evidence. When such requests fail together, as in an outage, wrong verdicts become [much more common](BENCHMARKS.md#failures-that-come-in-groups).
- **Memory:** `compare` loads all three recordings at once. [Measured use](BENCHMARKS.md#speed-and-memory-of-compare) is about 4 to 5 times their combined size for larger files.
- **Unusual keys:** an API key containing quotes or backslashes may not be recognised, and so not removed, if a server repeats it in escaped form.
- **Wide characters:** Chinese and similar text shifts the divider in side-by-side examples.

## Tests

The tests need no GPU, model or internet access. They run the real program against a small raw-socket server that can send bad JSON, errors, delays, dropped connections and chunks split at any byte. An HTTP mocking library was not used because it cannot do the last two.

The statistics are tested in two ways: against values calculated separately in Python, and with 1,000 simulated comparisons per case.
