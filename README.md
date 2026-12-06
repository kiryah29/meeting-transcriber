# meeting-transcriber

Easy to use transcription app: records your meetings on Windows (your microphone
and what the other people say through your PC), transcribes them locally and
writes a summary by topic with action items. Nothing leaves your computer.

## Parts

| Folder | What it is |
|---|---|
| `crates/core` | Pipeline logic: WAV, VAD, merge, cleanup, summary, meeting folders (tested on any OS) |
| `crates/capture` | WASAPI capture of microphone + system audio (Windows) |
| `crates/engines` | whisper.cpp speech-to-text |
| `crates/llm-worker` | llama.cpp summary model, run as its own process |
| `crates/spike` | `mt-spike` command line: `record`, `finalize`, `resume` (`--json` for the app) |
| `app/` | **Meeting Notes**, the Claude desktop artifact UI ([app/README.md](app/README.md)) |
| `docs/` | Design specs and implementation plans |

## Build

The engine is built for Windows ARM64 by GitHub Actions
([.github/workflows/windows-arm64.yml](.github/workflows/windows-arm64.yml)),
with clang-cl because whisper.cpp and llama.cpp do not build with MSVC on ARM.
Download `mt-spike.exe` and `mt-llm-worker.exe` from the latest run or release.

Tests: `cargo test --workspace` and `node --test app/logic.test.mjs`.

## License

MIT, see [LICENSE](LICENSE).
