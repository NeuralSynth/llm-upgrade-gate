# LLM Upgrade Gate: Technical Report

**Version 0.3.0 | 25 December 2026** | [Repository](https://github.com/NeuralSynth/llm-upgrade-gate) | [Latest release](https://github.com/NeuralSynth/llm-upgrade-gate/releases/latest)

## Abstract

Changing how a large language model is served can damage its responses without causing a single server error. `llm-upgrade-gate` detects this damage by sending the same requests to the old and new setups, applying seven correctness checks to each response, and comparing failure rates statistically. The result is PASS, FAIL or INCONCLUSIVE.

On real vLLM and llama.cpp servers, the tool returned PASS when nothing changed and FAIL when a wrong setting removed all 160 tool calls, although every request returned HTTP 200. In 1,000 simulated comparisons per scenario, with failures independent of each other, at most 1.6% raised a false alarm, and at most 3.3% passed a change that increased failures by 2.5 points or more. When similar requests fail together, these rates hold only if the requests are marked as a group.

## Contents

1. [Background](#1-background)
2. [Method](#2-method)
3. [Evaluation](#3-evaluation)
4. [Defects found during development](#4-defects-found-during-development)
5. [Limitations](#5-limitations)
6. [Status and future work](#6-status-and-future-work)
7. [Reproducing the results](#7-reproducing-the-results)

## 1. Background

Teams that host their own models regularly change the engine version, quantization, chat template, tool parser or serving flags. Two properties make these changes hard to verify:

- **Damage can be silent.** The server continues to answer with HTTP 200, so normal monitoring sees nothing wrong. The [project specification](PROJECT.md#1-motivation) links to two public vLLM examples.
- **Output varies between identical runs.** In the vLLM demo, about 30% of free-text answers differed between two runs of the same setup. A plain text comparison would flag them all.

Existing tools measure speed, generate load or run fixed benchmarks. This project addresses a different question: whether a team's own requests still receive correct responses.

## 2. Method

1. **Record the old setup twice.** The second run is a control that measures normal variation.
2. **Record the new setup once,** using the same requests.
3. **Apply seven checks** to every response where they are relevant.
4. **Compare failure rates** on paired requests, using a 90% confidence interval for the increase.

| Check | Question |
|---|---|
| `completed` | Did a whole, usable response arrive? |
| `not_truncated` | Did it finish without reaching the length limit? |
| `valid_json` | Is requested JSON valid, and does it match its schema? |
| `valid_tool_call` | Do tool calls name a real tool, with valid arguments? |
| `same_tool_choice` | Were the same tools called, the same number of times? |
| `expected_answer` | Does the response match the known answer? |
| `expected_tools` | Were the known correct tool calls made? |

By default, an increase of up to 2 percentage points is allowed. PASS and FAIL require strong evidence that the increase is within or above that margin; anything else is INCONCLUSIVE. The statistics are explained in [ARCHITECTURE.md](ARCHITECTURE.md).

## 3. Evaluation

### 3.1 Real servers

Both experiments used the same 650 synthetic requests, Qwen2.5-1.5B-Instruct and a laptop GPU with 6 GB of memory.

| Server | Change | Verdict | Finding |
|---|---|---|---|
| vLLM 0.35.0 | None | **PASS** | No new failures |
| vLLM 0.35.0 | Wrong tool parser | **FAIL** | All 160 tool calls lost; 100 of 200 JSON answers empty |
| vLLM 0.35.0 | Quantized model (AWQ) | **INCONCLUSIVE** | 6 of 200 sums became wrong (3.0%; 90% interval 1.6% to 5.7%) |
| llama.cpp b13368 | None | **PASS** | No new failures |
| llama.cpp b13368 | Wrong chat template | **FAIL** | All 160 tool calls lost |
| llama.cpp b13368 | Quantization from Q8 to Q2 | **FAIL** | 49% of tool requests and 88% of sums failed |

Three observations follow:

- **Configuration failures were invisible to the server.** With the wrong parser and the wrong template, status codes and finish reasons looked normal. With the wrong parser, median latency even improved.
- **Streaming affected the result.** With the wrong parser, JSON answers were empty only when streamed. Testing without streaming would have missed this.
- **INCONCLUSIVE carries information.** The AWQ model is probably worse at arithmetic, but 200 sums are too few to show that the increase exceeds the 2-point margin.

The Q2 setting is extreme for a model of this size and was chosen to show clear damage. Some of its sums failed only because the model showed its working instead of the number alone.

### 3.2 Simulation

Each scenario was simulated 1,000 times at the default 2-point margin.

| Property | Target | Result |
|---|---|---|
| False FAIL when nothing changed | At most 5% | At most 1.6% |
| Wrong PASS when failures rise by 2.5 points or more | At most 5% | At most 3.3% |
| Detection of a 10-point increase with 500 requests, up to 5% already failing | At least 95% | 96.5% to 100% |
| The same, with 10% already failing | At least 95% | **78.5%: not met** |
| Detection when every kind of failure rises by 10 points | At least 95% | 99.4% to 100% |

With 10% already failing, 1,000 requests raise detection to 97.9%. For an increase only just above the margin, a wrong PASS can occur about 7% of the time with the fewest requests that can pass (133).

These results assume that failures are independent. In a harsh test where groups of 5 to 25 similar requests always failed together, false FAIL verdicts reached 62%. Marking the groups brought this down to at most 1.5%, and wrong PASS verdicts to at most 3%. The cost is less certainty: 500 requests in groups of five caught only 27% of 10-point increases, and 2,000 caught 91%. Full tables are in [BENCHMARKS.md](BENCHMARKS.md#failures-that-come-in-groups).

## 4. Defects found during development

| Defect | Found by | Resolution |
|---|---|---|
| Running several checks raised false alarms to as much as 16% in small runs | Simulation | The 5% false-alarm chance is shared between the checks |
| A setup where every request failed in all three recordings received PASS | Code review | Returns INCONCLUSIVE |
| A bad first recording could hide a regression | Code review | Returns INCONCLUSIVE when the two old runs clearly differ |
| Replies cut off partway counted as completed | Code review | They fail `completed` |
| Calling a tool twice was treated as calling it once | Code review | The number of calls is compared |
| Similar requests that failed together caused far too many wrong verdicts | Simulation | Requests can share a `group`, which counts as one piece of evidence |
| Tool calls in some SGLang and older vLLM formats were misread | Code review | Both formats are supported and tested |
| Matching many expected tool calls could take a very long time | Code review | A faster matching method is used, with a test |
| Part of the API key could be saved when a long error was shortened | Development | The key is removed before shortening |
| The API key could be saved if a normal reply repeated it | Code review | Keys of 12 or more characters are removed from every saved text field; shorter keys give a warning |

One proposed change was rejected. Ignoring errors in the control run would have made lost tool calls easier to detect, but it raised false FAIL verdicts to as many as 319 in 1,000 simulations.

## 5. Limitations

### What the tool cannot detect

- Fluent but wrong answers in plain chat, when a request has no expected answer, JSON format or tools
- Valid but wrong tool arguments, unless the request lists the correct calls
- Small regressions in small request sets

### What the evidence does not establish

- **Unmarked links between failures.** The error rates hold for independent failures and marked groups. An outage, or similar requests that are not marked, can cause many more false verdicts.
- **Generality.** The experiments cover one small model, two servers and synthetic requests. They support no general conclusion about quantization.
- **Known public regressions.** The vLLM issues cited in the specification were not reproduced, because they need much larger GPUs.
- **Other servers.** SGLang formats were tested only with a fake server. HTTPS was tried with a single request, but not with an LLM server.
- **Independent use.** No one outside the project is known to have used the tool or repeated the experiments.

Technical limits are listed in [ARCHITECTURE.md](ARCHITECTURE.md#known-limits).

## 6. Status and future work

Version 0.3.0 is available for Linux, Windows and macOS (Apple silicon). All tests pass on the three systems in [CI](https://github.com/NeuralSynth/llm-upgrade-gate/actions), and each download has a signed attestation of where it was built.

Planned work, in order:

1. Independent repetition of the demo
2. Feedback from teams that run vLLM in production
3. Identifying which change caused a failure, described in the [roadmap](PROJECT.md#7-roadmap)

## 7. Reproducing the results

| Result | Instructions |
|---|---|
| vLLM experiments | [demo/README.md](demo/README.md) |
| llama.cpp experiments | [demo/llama-cpp/README.md](demo/llama-cpp/README.md) |
| Simulations and performance | [BENCHMARKS.md](BENCHMARKS.md#reproduce) |

All recordings are included, so the experiment verdicts can be checked without a GPU.
