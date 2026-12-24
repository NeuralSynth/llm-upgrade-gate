#!/usr/bin/env bash
# Records and compares every demo setup. Needs Docker with an NVIDIA GPU (6 GB is enough).
# Works in Linux and Git Bash. Refuses to overwrite recordings, so delete old ones first.
set -euo pipefail
cd "$(dirname "$0")/.."
export MSYS_NO_PATHCONV=1 # Stops Git Bash rewriting container paths.

IMAGE=vllm/vllm-openai:v0.35.0-x86_64-zstd
# Docker volume or folder for the downloaded models, such as MODELS=D:/Models/gate-demo.
MODELS=${MODELS:-gate-demo-models}
MODEL=Qwen/Qwen2.5-1.5B-Instruct
REVISION=989aa7980e4cf806f80c7fef2b1adb7bc71aa306
QUANTIZED=Qwen/Qwen2.5-1.5B-Instruct-AWQ
QUANTIZED_REVISION=3ecffa0ceb27851800f45519bab9c457a04405e1

cargo build --release
gate=target/release/llm-upgrade-gate
trap 'docker rm -f gate-demo >/dev/null 2>&1 || true' EXIT

serve() { # model, revision, tool parser
  local try
  for try in 1 2 3; do
    docker rm -f gate-demo >/dev/null 2>&1 || true
    # The small batch and eager mode leave room for the cache on a 6 GB GPU.
    docker run -d --name gate-demo --gpus all --ipc=host -p 127.0.0.1:8000:8000 \
      -v "$MODELS":/root/.cache/huggingface "$IMAGE" \
      --model "$1" --revision "$2" --served-model-name demo \
      --enable-auto-tool-choice --tool-call-parser "$3" \
      --max-model-len 2048 --max-num-seqs 8 --enforce-eager \
      --gpu-memory-utilization 0.8 >/dev/null && break
    # Docker on Windows sometimes cannot reach an idle laptop GPU at first.
    [ "$try" -lt 3 ] || exit 1
    sleep 5
  done
  until curl -sf http://127.0.0.1:8000/health >/dev/null; do
    if [ "$(docker inspect -f '{{.State.Running}}' gate-demo)" != true ]; then
      docker logs gate-demo >target/vllm.log 2>&1
      echo "vLLM stopped. Its log is in target/vllm.log." >&2
      exit 1
    fi
    sleep 3
  done
}

record() { # name
  "$gate" record --url http://127.0.0.1:8000 --requests demo/requests.jsonl \
    --out "demo/$1.jsonl" --label "$1"
}

compare() { # name
  local code=0
  "$gate" compare --old demo/old-1.jsonl --control demo/old-2.jsonl \
    --new "demo/$1.jsonl" >"demo/$1.txt" || code=$?
  echo "$1: exit code $code, $(head -1 "demo/$1.txt")"
}

serve "$MODEL" "$REVISION" hermes
record old-1
record old-2
serve "$MODEL" "$REVISION" hermes
record no-change
serve "$MODEL" "$REVISION" llama3_json # Qwen2.5 needs hermes.
record wrong-parser
serve "$QUANTIZED" "$QUANTIZED_REVISION" hermes
record quantized

compare no-change
compare wrong-parser
compare quantized
