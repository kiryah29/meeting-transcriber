# Meeting Transcriber — Design

Date: 2026-12-05
Status: draft, awaiting owner approval

## Intent and why

Hugo wants a local Windows app, in the spirit of Superwhisper, whose main job is
**capturing meetings**: record a call (Teams, Zoom, Meet, or anything playing on
the PC), transcribe it, and produce a **summary organized by the topics that were
discussed**. Everything runs on the machine, with no cloud services.

He wants to **share the app with others eventually**, so it must install as one
self-contained package without asking users to install other tools.

Target machine: Windows on an **ARM64 CPU** (Snapdragon X class). No CUDA. Inference
runs on the CPU.

## Goals

1. Record a meeting from two sources at once: the user's microphone and the PC's
   system audio (everything that plays through speakers or headphones).
2. Show a live transcript during the meeting.
3. When the meeting ends, produce a more accurate final transcript and a summary
   grouped by topic.
4. Save each meeting as a Markdown file: summary on top, full transcript below.
   Provide a "copy summary" button.
5. Handle Dutch, English and mixed Dutch/English meetings.
6. Ship as one installer: speech engine and LLM engine bundled inside.

## Non-goals (v1)

- Push-to-talk dictation into other apps (the original Superwhisper-style
  feature). Hugo's priority is meetings; dictation can come later and the audio
  and transcription core should not prevent it.
- Real speaker diarization (naming individual remote participants). v1 labels
  lines as **"You"** (mic track) vs **"Others"** (system audio track).
- Cloud transcription or cloud LLMs.
- Calendar integration, auto-joining meetings, bots.
- Sending summaries by email or to other apps.
- macOS / Linux.

## Anti-goals (failure even if it "works")

- Any audio, transcript or summary leaving the machine.
- Recording without a clearly visible indicator.
- The live transcript making the meeting stutter (the call app must stay
  responsive; transcription must not starve the CPU).
- Losing a recording because the app crashed or the summary step failed. Audio
  is written to disk continuously and is the source of truth.
- An installer that needs Python, Ollama, CUDA or any other separate install.

## Constraints

- **Platform:** Windows 11 on ARM64 (`aarch64-pc-windows-msvc`) is the primary
  target. Because the app is meant to be shared, the build should also produce an
  x64 installer; nothing in the design may be ARM-only.
- **Compute:** CPU only. Live transcription must keep up in real time on a
  Snapdragon X class CPU while a video call is running.
- **Installer size:** models are **not** bundled in the installer (they are
  hundreds of MB to several GB). The app downloads them on first run from a
  fixed source (Hugging Face), with progress, checksum verification, and resume.
  After download, the app works fully offline.
- **Consent:** in many places, including the Netherlands, recording people
  responsibly means telling them. The app shows a one-time notice on first
  recording and keeps a visible recording indicator. It does not enforce
  anything beyond that.

## Approaches considered

| Option | What it is | Trade-off |
|---|---|---|
| A. Tauri + whisper.cpp + Ollama | Rust/Tauri app, whisper.cpp in-process, summaries via a separately installed Ollama | Least build work, easy model swaps; but users must install Ollama → bad for sharing |
| **B. Tauri, everything bundled (chosen)** | Rust/Tauri app with whisper.cpp and llama.cpp linked in; one installer | More build work; app manages its own model files |
| C. Electron + native audio helper | Web UI in Electron, separate native exe for loopback capture, sidecars for models | Heavier, more moving parts, no benefit for meeting capture |

**Picked: B**, because Hugo wants to share the app and a single installer with no
external dependencies matters more than the extra build work.

## Architecture (decided)

- **Shell:** Tauri 2. Rust backend, web frontend (framework left to the builder).
- **Audio capture (Rust):** WASAPI.
  - Mic: default capture device (user can pick another in settings).
  - System audio: WASAPI **loopback** on the default render device (user can pick
    another output device).
  - Each source is captured on its own thread, resampled to 16 kHz mono, and
    written continuously to its own WAV file in the meeting folder
    (`mic.wav`, `system.wav`). Crash-safe: the files must be playable/recoverable
    even if the app is killed mid-meeting.
- **Speech-to-text:** whisper.cpp linked into the Rust backend (e.g. via
  `whisper-rs`), built with ARM NEON optimizations for ARM64.
  - **Live pass:** small multilingual model (default `small`, option `base`),
    run on rolling chunks of each track separately, with voice-activity detection
    to skip silence. Live text is a preview and may be rough.
  - **Final pass:** after "Stop", re-transcribe with a larger multilingual
    model, **only the speech segments VAD found** (silence skipped).
    **Owner's requirement: final transcript + summary of a 60-minute meeting
    ready within ~10 minutes of pressing Stop** on the target ARM machine.
    Default model is whichever of `medium` or `large-v3-turbo` (quantized)
    meets that target with the best accuracy, chosen by benchmark (see
    "Build order"). Slower/more accurate models stay available as an option
    and via "Re-transcribe".
  - Language: auto-detect per segment, with a setting to force Dutch or English.
    English-only (`.en`) models are not used.
- **Merging:** final segments from both tracks are merged by timestamp into one
  transcript, each line labelled `You` or `Others` with a timestamp. Where both
  tracks contain the same speech (the user's voice leaking into system audio, or
  speaker sound leaking into the mic), near-duplicate overlapping segments are
  dropped so each utterance appears once.
- **Summarization:** llama.cpp linked into the backend (e.g. via `llama-cpp-2`).
  - Default model: Qwen3-4B Instruct, quantized (Q4_K_M). Option: Qwen3-8B for
    better quality at roughly twice the time.
  - Long meetings: transcript is split into chunks that fit the context window;
    each chunk is summarized into topics, then a final pass merges topics into
    one summary.
  - Output language follows the meeting's dominant language.
  - Summary time counts toward the ~10-minute total above (aim for ≤ ~4 min).
  - Action items: extract tasks and, when a name is said in the meeting, the
    owner. If no owner is clear, list the item as "(no owner)". Never invent
    names.

## CPU priority (builder's call, recorded here)

When resources run short, this order wins: (1) the call stays smooth,
(2) recording to disk never drops audio, (3) live preview. Live preview
degrades in steps: drop to `base` model → transcribe only the "Others" track
live → pause live preview with a note ("live preview paused, full transcript
after Stop"). Inference threads run at below-normal priority.

## Hardware floor (builder's call, recorded here)

- Recommended: 16 GB RAM. Supported: 8 GB RAM with smaller models
  (live `base`, final `small`/`medium`, summary Qwen3-4B or smaller).
- First run measures RAM and a quick CPU benchmark and preselects models that
  meet the ~10-minute target; heavier models are shown with a "slow on this
  PC" label rather than hidden.
- **Rule-based cleanup** (no LLM, always on for the final transcript): remove
  filler words (Dutch and English: "uh", "eh", "uhm", "nou ja", "zeg maar",
  "like", "you know" when used as filler), collapse repeated words, fix
  capitalization and spacing. Raw text is kept internally; cleanup applies only
  to the saved transcript.

## Summary format (decided)

```markdown
# <Meeting title> — <date, time>
Duration: <hh:mm> · Language: <nl/en/mixed>

## Summary
### <Topic 1>
- key points discussed
- decisions, if any
### <Topic 2>
...

## Action items
- [ ] <Owner>: <task> (<due date if mentioned>)
- [ ] (no owner): <task>

## Transcript
[00:00:12] You: ...
[00:00:18] Others: ...
```

Title defaults to the date and time. The user can rename it in the app, which
renames the file and folder.

## Storage

- One folder per meeting under `Documents\Meetings\<yyyy-mm-dd HHmm> <title>\`
  containing `mic.wav`, `system.wav`, `meeting.md`.
- Root folder configurable in settings.
- Setting: "Delete audio after summary is saved" (default **off**).

## User interface (decided at this level; visual design left to the builder)

- **Main window:** big Record / Stop button, timer, recording indicator, live
  transcript scrolling, input level meters for mic and system audio (so the user
  can see both are being captured).
- **Tray icon:** start/stop recording, open app; tray icon turns red while
  recording.
- **After Stop:** progress view ("Transcribing… 40%", "Summarizing…"), then the
  meeting view: summary, transcript, copy-summary button, open-folder button.
- **History:** list of past meetings (read from the meetings folder), open one to
  view it.
- **Re-run:** on a past meeting, "Re-summarize" (e.g. after switching to a bigger
  model) and "Re-transcribe".
- **First run:** pick models (with sizes and expected speed), download with
  progress, consent notice.
- **Settings:** input/output device, model choices, language, meetings folder,
  delete-audio option.

## Error handling (decided)

- If the summary step fails or is cancelled, the transcript and audio are still
  saved; the user can re-run the summary.
- If the final transcription fails, the live transcript is saved as a fallback,
  marked as draft.
- If a device disappears mid-meeting (headset unplugged), keep recording the
  other track, show a warning, and try to reattach to the new default device.
- On startup, detect any meeting folder with audio but no `meeting.md`
  (interrupted session) and offer to finish processing it.

## Sharing (decided)

Audience: **a few friends and colleagues**. So for v1:
- Unsigned installer is acceptable (users click past the SmartScreen warning).
- No auto-update and no crash reporting in v1 (crash reporting would also
  conflict with "nothing leaves the machine"). Updates = send a new installer.
- Build both ARM64 and x64 installers.
- Include a licences/credits screen for whisper.cpp, llama.cpp and the model
  licences.

## Build order (builder's call, recorded here)

Development and testing happen on Hugo's own ARM64 Windows machine. Before
building the UI, do a **performance spike** on that machine: capture mic +
loopback during a real Teams call, run live whisper on both tracks, then the
final pass and summary on a 60-minute recording. This confirms the default
models, the ~10-minute target and the no-stutter requirement before the rest
is built.

## Left to the builder

- Frontend framework and visual design.
- Exact crates/bindings and how whisper.cpp / llama.cpp are compiled for both
  ARM64 and x64.
- Chunk sizes, VAD implementation, threading and CPU-priority strategy (within
  the "don't stutter the call" anti-goal).
- Exact summarization prompts and the chunk-merge strategy.
- Duplicate-segment detection method.
- Installer type (NSIS or MSI).
- Model download source URLs and checksum list.
- Test strategy.
