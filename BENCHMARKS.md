# Benchmarks

Measured on 2026-12-24 with `llm-upgrade-gate` 0.1.0.

| Question | Answer |
|---|---|
| How often does it raise a false alarm? | At most 1.6% of simulated comparisons; the limit is 5% |
| How often does it catch a 10-point increase in failures? | 96.5% to 100% with 500 requests, if at most 5% already fail |
| How fast is `compare`? | 0.04 s for 650 requests, 2.7 s for 65,000 |

These measure `llm-upgrade-gate`, not vLLM. The [vLLM timings](#timings-from-the-vllm-demo) come from one laptop and are not a performance comparison.

## Verdict accuracy

Each number is how many of 1,000 simulated comparisons returned FAIL. The simulated requests are a mix of JSON, tool and exact-answer requests that uses all six checks. The margin is 2 points and the random seeds are fixed, so the results repeat exactly.

### False alarms

Old and new are equally good here, so every FAIL is wrong. The last column shows what happens if the 5% false-alarm chance is not shared between the checks.

| Requests | Already failing | False FAILs | Without sharing |
|---:|---:|---:|---:|
| 500 | 0% | 0 | 0 |
| 500 | 1% | 1 | 7 |
| 500 | 5% | 5 | 37 |
| 500 | 10% | 3 | **59** |
| 500 | 20% | 10 | **92** |
| 60 | 10% | 10 | **136** |
| 60 | 20% | 16 | **160** |

Bold numbers break the limit of 50. This is why `llm-upgrade-gate` uses a stricter rule for FAIL.

### Catching real damage

Here the new setup cuts off 10 points more responses, so FAIL is the right answer.

| Requests | Already failing | Caught | Without sharing |
|---:|---:|---:|---:|
| 100 | 0% | 790 | 976 |
| 100 | 5% | 274 | 629 |
| 250 | 0% | 1,000 | 1,000 |
| 250 | 5% | 732 | 924 |
| 500 | 0% | 1,000 | 1,000 |
| 500 | 2% | 999 | 1,000 |
| 500 | 5% | 965 | 990 |
| 500 | 10% | 785 | 934 |
| 1,000 | 10% | 979 | 996 |

Fewer false alarms cost some sensitivity, most of all in small runs. **Use 500 or more requests, and 1,000 if about 10% of responses already fail.**

### Requests needed for a PASS

This is the minimum per check when nothing fails on either side. Any failure raises it.

| Margin | Requests |
|---:|---:|
| 1 point | 268 |
| 2 points (default) | 133 |
| 5 points | 52 |

### What the simulations leave out

- Failures are independent of each other. Real ones often come in groups, for example during an outage.
- Only one kind of damage was simulated: more cut-off responses.
- How often `llm-upgrade-gate` gives a wrong PASS was not simulated.

## Speed and memory of `compare`

| Requests | Three recordings, total | Time (median) | Peak memory |
|---:|---:|---:|---:|
| 650 | 1.6 MB | 0.035 s | 19 MB |
| 6,500 | 16.3 MB | 0.26 s | 131 MB |
| 65,000 | 163 MB | 2.7 s | **1.25 GB** |

Time grows in line with the number of requests. Memory is the limit to watch, at about 7 to 8 times the size of the recordings.

The larger files repeat the demo recordings (`old-1`, `old-2`, `no-change`) with new IDs. Times are medians of 5 runs, or 3 for the largest, after one warm-up run. The release program is 11 MB.

## Timings from the vLLM demo

Each run sent the same 650 requests, 8 at a time. Time to first token covers the 200 streamed requests.

| Recording | Total time, median / p95 | First token, median / p95 |
|---|---:|---:|
| Old setup, run 1 | 798 / 1,107 ms | 82 / 341 ms |
| Old setup, run 2 | 816 / 1,052 ms | 83 / 332 ms |
| No change | 815 / 1,037 ms | 81 / 343 ms |
| Wrong tool parser | 688 / 1,019 ms | 78 / 100 ms |
| Quantized model | 903 / 1,214 ms | 93 / 373 ms |

**The wrong parser looks faster only because it lost output.** Its 100 empty responses are left out of both columns, so it is not measured on the same requests. The quantized model was slower here, in one run on a small GPU.

The [demo README](demo/README.md#versions) lists the exact vLLM and model versions.

## Not measured

- The highest request rate `record` can send, and the delay it adds itself
- Speed and memory on Linux, or timings from servers other than vLLM

## Reproduce

| Result | How |
|---|---|
| False alarms, and 500 requests at 0, 2 and 5% | `cargo test --locked -- --nocapture compare` |
| Other rows in "Catching real damage" | Add the sizes to `cases` in `ten_point_increase_is_caught` in `src/compare.rs`. The test then fails its 95% limit, as expected, but still prints the counts |
| "Without sharing" columns | Also set `FAIL_Z` in `src/interval.rs` to `[Z; 6]` |
| Demo timings | Totals are in the `demo/*.txt` reports; first-token times are `ttft_ms` in the recordings |

Machine: Intel Core i7-13650HX, 16 GB RAM, RTX 3050 6 GB laptop GPU, Windows 11, Rust 1.99.1.
