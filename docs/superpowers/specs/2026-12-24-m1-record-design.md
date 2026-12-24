# Milestone 1: `llm-upgrade-gate record`

Implements R1, R2, the recording parts of R6, and the fake server from [PROJECT.md](../../../PROJECT.md).
Approved 2026-12-24. Not included: `compare`, CI, the demo.

## Approaches

- **One Cargo package, fake server inside the tests (chosen).** Least structure for one binary.
- Workspace with a separate fake-server program: only useful if other projects need the server.
- HTTP mocking crate: cannot split a stream at any byte or drop a connection midway.

## Decisions

- **Recording format:** JSONL. The first line is a header with the format version, request-file SHA-256,
  request count and label. Then one line per response, in completion order.
- **Interrupted runs:** lines are written as responses arrive. `compare` must reject a file with fewer
  responses than the header's count.
- **Self-contained:** each line includes the request body and `expect`, because `compare` only reads recordings.
- **Exact bodies:** request bodies are sent byte for byte. Reordering a tool schema can change the prompt.
- **Input:** unknown fields and `n` above 1 are rejected, so typos and dropped choices are not silent.
- **Timing:** `at_ms` is relative to the earliest request. If the concurrency limit delays a send, `late_ms` says by how much.
- **Failures:** partial text is kept next to the error. No retries, no redirects.
- **Network:** proxy settings are ignored, so data goes only to the given URL.
- **API key:** `GATE_API_KEY`. It is removed from saved errors, since servers can echo it, and from responses too if it has at least 12 characters. Shorter keys are often plain words such as "token".
- **Exit codes:** 0 when recording finishes, even with failed requests; 3 for usage and file errors.

## For Milestone 2

- The verdict must show how many requests had no content check (no `expect`, JSON or tools), because fluent
  nonsense passes the other checks.

## Files

| File | Job |
|---|---|
| `src/main.rs` | Command line and exit codes |
| `src/requests.rs` | Read and check the request file |
| `src/response.rs` | Turn plain and streamed replies into one saved form |
| `src/record.rs` | Scheduling, sending, writing |
| `tests/common/mod.rs` | Fake server |
| `tests/record.rs` | End-to-end tests of the real binary |

## Steps

1. End-to-end tests and fake server, seen failing.
2. Request checks, response parsing, recording.
3. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
4. README with the privacy warning; tick off finished items in PROJECT.md.
