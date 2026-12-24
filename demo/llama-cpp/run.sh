#!/usr/bin/env bash
# Records and compares every llama.cpp setup. Works in Linux and Git Bash.
# Usage: LLAMA=/path/to/llama-server MODELS=/folder/with/models bash demo/llama-cpp/run.sh
# Refuses to overwrite recordings, so delete old ones first.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${LLAMA:?set LLAMA to the llama-server program}" "${MODELS:?set MODELS to the folder with the .gguf files}"

cargo build --release
gate=target/release/llm-upgrade-gate
demo=demo/llama-cpp
server=
stop() {
  if [ -n "$server" ]; then
    kill "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
    server=
  fi
}
trap stop EXIT

serve() { # quantization, then extra server options
  stop
  local model="$MODELS/qwen2.5-1.5b-instruct-$1.gguf"
  shift
  if curl -s http://127.0.0.1:8001 >/dev/null; then
    echo "Port 8001 is already in use, so the wrong server could be recorded." >&2
    exit 1
  fi
  "$LLAMA" --model "$model" --alias demo --host 127.0.0.1 --port 8001 \
    --gpu-layers all --parallel 8 --ctx-size 16384 "$@" >target/llama.log 2>&1 &
  server=$!
  until curl -sf http://127.0.0.1:8001/health >/dev/null; do
    if ! kill -0 "$server" 2>/dev/null; then
      echo "llama-server stopped. Its log is in target/llama.log." >&2
      exit 1
    fi
    sleep 1
  done
}

record() { # name
  "$gate" record --url http://127.0.0.1:8001 --requests $demo/requests.jsonl \
    --out "$demo/$1.jsonl" --label "$1"
}

compare() { # name
  local code=0
  "$gate" compare --old $demo/old-1.jsonl --control $demo/old-2.jsonl \
    --new "$demo/$1.jsonl" >"$demo/$1.txt" || code=$?
  echo "$1: exit code $code, $(head -1 "$demo/$1.txt")"
}

serve q8_0
record old-1
record old-2
serve q8_0
record no-change
serve q8_0 --chat-template chatml # This built-in template leaves out the tools.
record wrong-template
serve q2_k
record quantized
stop

compare no-change
compare wrong-template
compare quantized
