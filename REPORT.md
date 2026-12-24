# Project report

**LLM Upgrade Gate, 24 December 2026**

## Summary

Changing how an LLM is served can damage its responses without causing a single error. `llm-upgrade-gate` detects this by sending your own requests to the old and new setups and comparing the results statistically.

It works on a real vLLM server. With an unchanged setup it gave PASS. With the wrong tool parser it gave FAIL: every tool call was lost, although the server reported success on all 650 requests. With a quantized model it gave INCONCLUSIVE, because the evidence was too thin.

The first version, [0.1.0](https://github.com/NeuralSynth/llm-upgrade-gate/releases/tag/v0.1.0), is released for Linux and Windows. Version 0.2.0 adds expected tool calls, a second real server (llama.cpp) and a measurement of wrong PASS verdicts.

## The problem

Teams that host their own models regularly change the engine version, quantization, chat template, tool parser or serving flags. Two things make these changes hard to check:

- **Damage can be silent.** The server still answers with HTTP 200. [PROJECT.md](PROJECT.md#why-it-should-exist) links to two public vLLM examples.
- **Output varies anyway.** In the demo, about 30% of free-text answers differed between two runs of the *same* setup. A plain diff would flag them all.

Existing tools cover speed, load or fixed benchmarks. `llm-upgrade-gate` focuses on whether your own requests still get correct responses.

## The approach

1. Record the old setup twice, to measure normal variation.
2. Record the new setup once.
3. Compare them with seven checks: the response completed, was not cut off, has valid JSON, has valid tool calls, picked the same tools, gave the expected answer, and made the expected tool calls.
4. Give PASS or FAIL only when the evidence is strong enough, and INCONCLUSIVE otherwise.

[ARCHITECTURE.md](ARCHITECTURE.md) explains the design and the statistics.

## Results

### On a real server

650 synthetic requests to Qwen2.5-1.5B-Instruct on vLLM 0.35.0, with a 6 GB laptop GPU:

| New setup | Verdict | Finding |
|---|---|---|
| Nothing changed | **PASS** | No new failures |
| Wrong tool parser | **FAIL** | All 160 tool calls lost; 100 of 200 JSON answers empty |
| Quantized model (AWQ) | **INCONCLUSIVE** | 6 of 200 sums became wrong: 3.0%, 90% interval 1.6% to 5.7% |

- **The parser failure was invisible to normal monitoring.** Status codes and finish reasons looked normal, and median latency even improved.
- **Streaming mattered.** The JSON answers were empty only when streamed. Testing without streaming would have missed it.
- **INCONCLUSIVE is a useful answer.** The quantized model is probably worse at arithmetic, but 200 sums cannot show that the increase is above the allowed 2 points.

The [demo](demo/README.md) has the recordings, commands and versions.

The same requests on llama.cpp, with the right tool calls listed:

| New setup | Verdict | Finding |
|---|---|---|
| Nothing changed | **PASS** | No new failures |
| Wrong chat template | **FAIL** | All 160 tool calls lost, again with no server error |
| Quantized from Q8 to Q2 | **FAIL** | 49% of tool requests and 88% of sums went wrong |

### In simulation

| Target | Result |
|---|---|
| At most 5% false alarms when nothing changed | 1.6% in the worst case |
| At most 5% wrong PASS verdicts when failures rise by 2.5 points or more | 3.3% in the worst case |
| Catch at least 95% of 10-point increases with 500 requests | 96.5% to 100%, if at most 5% already fail |

At 10% already failing, only 78.5% are caught with 500 requests; 1,000 requests raise that to 97.9%. [BENCHMARKS.md](BENCHMARKS.md) has the full tables.

## What testing changed

| Problem found | Found by | Change |
|---|---|---|
| Six checks gave too many false alarms: up to 16% in small runs | Simulation | FAIL now shares the 5% chance between checks |
| PASS when every request failed in all three recordings | Code review | Now INCONCLUSIVE |
| A bad first recording could hide a regression | Code review | Now INCONCLUSIVE when the two old runs clearly differ |
| Tool calls in some SGLang and older vLLM reply formats were misread | Code review | Both formats are handled and tested |
| Replies cut off partway counted as completed, so a failing server could get PASS | Code review | They now fail `completed` |
| Calling a tool twice looked the same as calling it once | Code review | The number of calls is compared too |
| Part of the API key could be saved when a long error was shortened | Development | The key is removed before shortening |
| The API key could be saved if a normal reply repeated it | Code review | Removed from responses too, for keys of 12 or more characters |

One suggested fix was rejected. Ignoring errors in the control run would have made lost tool calls easier to see, but simulated false FAILs rose to as many as 319 in 1,000.

## Limits

**What `llm-upgrade-gate` cannot see**
- Fluent nonsense in plain chat, when a request has no expected answer, JSON format or tools
- Tool arguments that are valid but wrong, unless the request lists the right ones
- Small regressions in small request sets

**What the evidence does not show**
- The demos cover one small model, two servers and synthetic requests. They say nothing about quantization in general.
- SGLang formats are tested with a fake server, not a real one. HTTPS has not been tried.
- The large public vLLM regressions were not reproduced, because they need far bigger GPUs.
- No other team has used `llm-upgrade-gate` yet, so demand is unproven.

[ARCHITECTURE.md](ARCHITECTURE.md#known-limits) lists the technical limits.

## Status

| Milestone | State |
|---|---|
| M1. Record | Done |
| M2. Compare | Done; all simulation targets met |
| M3. Prove | Demo and first release published, CI passing; a repeat of the demo by someone else remains |
| M4. Find which change caused a failure | Not started |

All tests pass on Linux and Windows in [CI](https://github.com/NeuralSynth/llm-upgrade-gate/actions).

## Next steps

1. Have someone else repeat the demo from its README.
2. Ask 10 teams that run vLLM what broke in their last upgrade. Their answers decide whether this grows beyond a portfolio project.
3. Start M4, using what the demo taught.
