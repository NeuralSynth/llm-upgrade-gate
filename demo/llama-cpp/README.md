# llama.cpp demo

The same 650 synthetic requests as the [vLLM demo](../README.md), sent to a real llama.cpp server. The 200 tool requests also say which calls are right, using `expect_tools`.

| New setup | Verdict | What happened |
|---|---|---|
| Nothing changed, server restarted ([report](no-change.txt)) | **PASS** | No new failures |
| Wrong chat template ([report](wrong-template.txt)) | **FAIL** | All 160 tool calls were lost |
| Quantized much harder, Q8 to Q2 ([report](quantized.txt)) | **FAIL** | 88% of sums no longer gave the exact answer, and 49% of tool requests went wrong |

**The wrong template never raised an error.** llama.cpp's built-in `chatml` template leaves out the list of tools, so the model never saw them and answered in plain text. Every response was HTTP 200 with a normal finish reason.

**Q2 is an extreme setting for a model this small,** chosen to show clear damage. It says nothing about milder quantization. Some sums failed only because the model showed its working instead of "the number only".

**`expect_tools` compares text exactly.** One old recording failed a request because the model wrote `CAIRO` instead of `Cairo`.

## Check the results without a GPU

From the repository root:

```bash
cargo build --release
./target/release/llm-upgrade-gate compare --old demo/llama-cpp/old-1.jsonl --control demo/llama-cpp/old-2.jsonl --new demo/llama-cpp/wrong-template.jsonl
```

Use `no-change.jsonl` or `quantized.jsonl` for the other two.

## Record it again

You need [llama.cpp](https://github.com/ggml-org/llama.cpp/releases), a GPU with about 4 GB free, and the two [model files](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF) listed below in one folder (2.7 GB). In Linux or Git Bash:

```bash
rm demo/llama-cpp/{old-1,old-2,no-change,wrong-template,quantized}.jsonl
LLAMA=/path/to/llama-server MODELS=/path/to/models bash demo/llama-cpp/run.sh
```

This took under 8 minutes on the machine below. If you have more than one GPU, choose one with `LLAMA_ARG_DEVICE`, using a name from `llama-server --list-devices`. Some answers are sampled at random, so your numbers will differ slightly.

## Versions

| | |
|---|---|
| llama.cpp | 1.2.0, build `b13368`, Vulkan |
| Model | `qwen2.5-1.5b-instruct-q8_0.gguf` from `Qwen/Qwen2.5-1.5B-Instruct-GGUF` at `91cad51170dc346986eccefdc2dd33a9da36ead9` |
| Quantized model | `qwen2.5-1.5b-instruct-q2_k.gguf` from the same place |
| Machine | RTX 3050 6 GB laptop, NVIDIA driver 616.64, Windows 11 |
| Recorded | 2026-12-24 |
