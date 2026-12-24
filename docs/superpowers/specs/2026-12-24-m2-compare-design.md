# Milestone 2: `llm-upgrade-gate compare`

Implements R3, R4 and R5 from [PROJECT.md](../../../PROJECT.md). These are choices the spec left open.

- **Pairs:** a check compares only requests where it applies on both sides. Lost tool calls are caught by `same_tool_choice`.
- **Unusable reference:** `same_tool_choice` skips requests that did not complete in `old-1`. Errors in the control run do count, as they do in the new run: ignoring them on one side only gave a false FAIL in up to 32% of simulations.
- **JSON requests answered with only a tool call** are not judged by `valid_json`.
- **Schemas `llm-upgrade-gate` cannot read** (including remote references, which are never fetched): only the JSON syntax is checked, and the report says so.
- **Coverage:** the report counts requests with no `expect`, JSON format or tools, because fluent nonsense passes the rest.
- **Rejected files:** interrupted recordings, different request files, or the same file given twice.
- **FAIL is stricter with several checks:** the 5% false-alarm chance is shared between the checks that apply. PASS and the shown 90% intervals are unchanged, and the report flags a check that falls between the two.
- **Latency** covers completed requests only, so fast failures do not look like a speed-up.

| File | Job |
|---|---|
| `src/checks.rs` | The six checks |
| `src/interval.rs` | Tango's score interval and the verdict rule |
| `src/compare.rs` | Loading recordings and building the report |
| `src/report.rs` | Terminal and JSON output |
