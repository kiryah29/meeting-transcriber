# Performance spike — results

To be filled in on Hugo's ARM64 Windows laptop (plan Task 13, steps 2–4).
The decisions at the bottom set the default models for Plan 2.

## Setup

- Laptop / CPU / RAM:
- Windows version:
- Build: `cargo build --release -p mt-spike -p mt-llm-worker` (both exes in `target\release`)
- Models (put them in one folder):
  - live: `ggml-small` (quantized, e.g. q5_1), optional `ggml-base` for `--base-model`
  - final: `ggml-medium` (q5_0) and `ggml-large-v3-turbo` (q5_0)
  - summary: Qwen3-4B Instruct Q4_K_M, Qwen3-8B Q4_K_M (GGUF)
- Also record `crates/engines/tests/fixtures/nl_hallo.wav`: 5 s of Dutch speech,
  16 kHz mono 16-bit (any recording from step 1, trimmed).

## 1. Live preview during a real Teams call (≥ 10 min)

`mt-spike record --root C:\Meetings-test --title spike --live-model ggml-small-q5_1.bin --base-model ggml-base-q5_1.bin`

| Check | Result |
|---|---|
| Call audio/video stuttered? (yes/no) | |
| Final live level (Small / Base / BaseOthersOnly / Paused) | |
| CPU % during call (Task Manager) | |
| Both WAVs same length, both play back | |

## 2. Final pass + summary on a 60-minute recording

`mt-spike finalize "<meeting folder>" --stt-model <model> --llm-model <model>`

| STT model | LLM | transcribing (s) | summarizing (s) | total (s) | Dutch quality 1–5 | English quality 1–5 |
|---|---|---|---|---|---|---|
| medium q5_0 | Qwen3-4B | | | | | |
| large-v3-turbo q5_0 | Qwen3-4B | | | | | |
| (best of the two) | Qwen3-8B | | | | | |

Target: total ≤ ~10 min (600 s), summary ≤ ~4 min.

## 3. Real-model tests

- `set MT_WHISPER_MODEL=…` then `cargo test -p mt-engines -- --ignored`
- `set MT_LLM_MODEL=…` then `cargo test -p mt-llm-worker -- --ignored`

## Decisions (feed Plan 2's first-run model picker)

- Default live model:
- Default final STT model:
- Default summary model:
