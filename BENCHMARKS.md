# Benchmarks

Speed and memory were measured on 2026-12-24 with version 0.2.0, and the simulations on 2026-12-25 with 0.3.0.

| Question | Answer |
|---|---|
| How often does it raise a false alarm? | At most 1.6% of simulated comparisons; the limit is 5% |
| How often does it catch a 10-point increase in failures? | 96.5% to 100% with 500 requests, if at most 5% already fail |
| How often does a harmful change get PASS? | At most 3.3% of simulated comparisons, for increases of 2.5 points or more |
| Do these hold when similar requests fail together? | Only if they are marked with `group`; see [below](#failures-that-come-in-groups) |
| How fast is `compare`? | 0.03 s for 650 requests, 1.7 s for 65,000 |

These measure `llm-upgrade-gate`, not vLLM. The [vLLM timings](#timings-from-the-vllm-demo) come from one laptop and are not a performance comparison.

## Verdict accuracy

Each number is how many of 1,000 simulated comparisons returned FAIL, or PASS where the table says so. Except for wrong PASS verdicts, the simulated requests are a mix of JSON, tool and exact-answer requests that uses six of the seven checks (all but `expected_tools`). The margin is 2 points and the random seeds are fixed, so the results repeat exactly.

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

### Wrong PASS verdicts

Here the new setup cuts off more responses than the 2-point margin allows, so PASS is the wrong answer. To make this as hard as possible, nothing else can fail: any other failing check would only make PASS rarer.

| Requests | Already failing | 2 points worse (at the margin) | 2.5 points worse | 3 points worse |
|---:|---:|---:|---:|---:|
| 133 | 0% | 71 | 33 | 22 |
| 500 | 0% | 21 | 4 | 1 |
| 500 | 5% | 38 | 21 | 10 |
| 500 | 10% | 44 | 22 | 11 |

An increase of exactly 2 points is allowed, so PASS is not wrong there. That column shows the worst case for an increase barely above the margin: about 7% with the fewest requests that can pass, slightly more than the 5% the method aims for. **PASS means the increase is very probably within the margin, not that nothing got worse.**

### Requests needed for a PASS

This is the minimum per check when nothing fails on either side. Any failure raises it.

| Margin | Requests |
|---:|---:|
| 1 point | 268 |
| 2 points (default) | 133 |
| 5 points | 52 |

### Several regressions at once

Here every kind of failure rises by 10 points, not only cut-off responses.

| Requests | Already failing | Caught |
|---:|---:|---:|
| 500 | 0% | 1,000 |
| 500 | 5% | 1,000 |
| 500 | 10% | 994 |

This is easier to catch than one regression, because more checks can show it.

### One kind of request

The other tables use an even mix of requests. With only one kind, and nothing changed, false FAILs stay under the limit of 50.

| Requests | Already failing | Only JSON | Only tools |
|---:|---:|---:|---:|
| 500 | 5% | 0 | 1 |
| 500 | 10% | 0 | 4 |
| 500 | 20% | 10 | 5 |

### Failures that come in groups

If 10 near-identical requests always fail together, they are really one piece of evidence. Give them the same [`group`](README.md#record), and they count as one. **Without it, the 5% limits do not hold.**

These simulations are deliberately harsh: groups of the same kind of request, where each group fails completely or not at all, and separately in each recording. Real failures are usually only partly linked. In every row, 5% already fail.

| Requests | Group size | False FAIL: unmarked | marked | Wrong PASS, 2.5 points worse: unmarked | marked |
|---:|---:|---:|---:|---:|---:|
| 500 | 5 | **326** | 3 | **151** | 0 |
| 1,000 | 5 | **216** | 7 | **150** | 27 |
| 500 | 10 | **512** | 2 | **151** | 0 |
| 2,000 | 10 | **347** | 7 | **198** | 27 |
| 500 | 25 | **620** | 0 | **75** | 0 |
| 2,000 | 25 | **550** | 3 | **174** | 0 |

Bold numbers break the limit of 50. Where wrong PASS is 0, the groups are worth fewer than the 133 separate requests a PASS needs, so PASS was impossible.

**Marking groups makes real damage harder to catch,** because there is less separate evidence than the number of requests suggests. This is how often a 10-point increase returned FAIL; nearly all the rest were INCONCLUSIVE.

| Requests | No groups | Groups of 5 | Groups of 10 | Groups of 25 |
|---:|---:|---:|---:|---:|
| 500 | 965 | 274 | 116 | 8 |
| 1,000 | 1,000 | 591 | 274 | 75 |
| 2,000 | 1,000 | 913 | 591 | 189 |

**More different prompts help far more than more copies of the same one.**

A `group` cannot help with a short outage, because nobody knows in advance which requests it will hit. If the failures behind a FAIL happened close together, record again before trusting it.

### What the simulations leave out

- Groups that are only partly linked, and links between the old and new recordings
- Damage that affects different kinds of request by different amounts

## Speed and memory of `compare`

| Requests | Three recordings, total | Time (median) | Peak memory |
|---:|---:|---:|---:|
| 650 | 1.6 MB | 0.026 s | 15 MB |
| 6,500 | 16.3 MB | 0.17 s | 75 MB |
| 65,000 | 163 MB | 1.7 s | **0.69 GB** |

Time grows in line with the number of requests. Memory is the limit to watch, at about 4 to 5 times the size of the recordings. Version 0.1.0 needed 1.25 GB for 65,000 requests.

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
- Speed and memory on Linux, or a fair speed comparison between servers

## Reproduce

| Result | How |
|---|---|
| False alarms, wrong PASS verdicts, several regressions, one kind of request, and 500 requests at 0, 2 and 5% | `cargo test --locked -- --nocapture compare` |
| Failures that come in groups | `cargo test --release --locked -- --ignored --nocapture grouped` |
| Other rows in "Catching real damage" | Add the sizes to `cases` in the test `ten_point_increase_is_caught` in `src/compare.rs`. The test then fails its 95% limit, as expected, but still prints the counts |
| "Without sharing" columns | Also set `FAIL_Z` in `src/interval.rs` to `[Z; 7]` |
| Demo timings | Totals are in the `demo/*.txt` reports; first-token times are `ttft_ms` in the recordings |

Machine: Intel Core i7-13650HX, 16 GB RAM, RTX 3050 6 GB laptop GPU, Windows 11, Rust 1.99.1.
