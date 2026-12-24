# Demo

Three changes to a real vLLM server, judged by `llm-upgrade-gate`. All requests are synthetic, so everything here is safe to publish. There is also a [llama.cpp demo](llama-cpp/README.md).

| New setup | Verdict | What happened |
|---|---|---|
| Nothing changed, server restarted ([report](no-change.txt)) | **PASS** | No new failures, although 31% of free-text answers were worded differently |
| Wrong tool parser ([report](wrong-parser.txt)) | **FAIL** | All 160 tool calls were lost, and 100 of 200 JSON answers came back empty |
| Quantized model ([report](quantized.txt)) | **INCONCLUSIVE** | 6 of 200 sums that were right became wrong |

**The wrong parser never raised an error.** Every response was HTTP 200 with a normal finish reason. Tool calls arrived as plain text. JSON answers were empty when streamed, but complete when the same request was not streamed.

**The quantized model probably is worse at arithmetic** (3.0%, 90% interval 1.6% to 5.7%), but 200 sums are too few to be sure the increase is above the allowed 2 points. This is one small model and one kind of question, so it says nothing about quantization in general.

## Check the results without a GPU

The recordings are included. From the repository root:

```bash
cargo build --release
./target/release/llm-upgrade-gate compare --old demo/old-1.jsonl --control demo/old-2.jsonl --new demo/wrong-parser.jsonl
```

Use `no-change.jsonl` or `quantized.jsonl` for the other two.

## Record it again

You need Docker, an NVIDIA GPU with 6 GB free, and about 35 GB of disk. In Linux or Git Bash:

```bash
rm demo/old-1.jsonl demo/old-2.jsonl demo/no-change.jsonl demo/wrong-parser.jsonl demo/quantized.jsonl
bash demo/run.sh
```

After the downloads, this took 12 minutes on the machine below. Set `MODELS=/some/folder` to choose where the 4.5 GB of models go. Some answers are sampled at random, so your numbers will differ slightly.

[run.sh](run.sh) has the exact commands. [make_requests.py](make_requests.py) wrote [requests.jsonl](requests.jsonl): 200 tool requests, 200 JSON, 200 arithmetic and 50 plain chat.

## Versions

| | |
|---|---|
| vLLM | 0.35.0, `vllm/vllm-openai@sha256:3a146a30ea343f243a5339eccb44a69d7a33e4ef4e8dbab9895e5990564d8e45` |
| Model | `Qwen/Qwen2.5-1.5B-Instruct` at `989aa7980e4cf806f80c7fef2b1adb7bc71aa306` |
| Quantized model | `Qwen/Qwen2.5-1.5B-Instruct-AWQ` at `3ecffa0ceb27851800f45519bab9c457a04405e1` |
| Tool parser | `hermes` (right), `llama3_json` (wrong) |
| Machine | RTX 3050 6 GB laptop, NVIDIA driver 616.64, Docker 29.8.2, Windows 11 |
| Recorded | 2026-12-24 |
