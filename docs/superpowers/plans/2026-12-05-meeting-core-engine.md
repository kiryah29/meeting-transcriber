# Meeting Transcriber — Core Engine Implementation Plan (Plan 1 of 2)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the Rust engine that records mic + system audio to crash-safe WAV files, transcribes them live and after Stop, and writes a topic summary with action items to `meeting.md`, driven by a CLI (`mt-spike`) used to run the performance spike on Hugo's ARM64 laptop.

**Architecture:** A Cargo workspace. `mt-core` holds all platform-independent logic (WAV, resample, VAD, merge, cleanup, summary, pipeline) behind two traits, `Transcriber` and `Llm`, so it is fully unit-tested on any OS with fakes. `mt-engines` implements those traits with whisper.cpp (`whisper-rs`) and llama.cpp (`llama-cpp-2`). `mt-capture` does WASAPI mic + loopback capture (Windows only). `mt-spike` is the CLI. Plan 2 wraps this in the Tauri app.

**Tech Stack:** Rust (stable, edition 2021), `hound` (WAV read), `rubato` (resampling), `whisper-rs`, `llama-cpp-2`, `wasapi` (Windows capture), `serde`/`serde_json`, `strsim` (text similarity), `clap` (CLI), `anyhow`/`thiserror`.

**Spec:** `docs/superpowers/specs/2026-12-05-meeting-transcriber-design.md`

**Out of scope here (Plan 2):** Tauri shell and UI, tray icon, first-run model download + hardware check, history view, re-run buttons, settings, licences screen, installers.

## Global Constraints

- Targets: `aarch64-pc-windows-msvc` (primary) and `x86_64-pc-windows-msvc`. Nothing ARM-only. `mt-core` must also build and test on Linux/macOS (CI and dev).
- CPU only. No CUDA, no GPU features enabled in whisper/llama builds.
- No network access anywhere in this plan. Models are read from local paths.
- Internal audio format: 16 kHz, mono, f32 in memory; WAV on disk is 16 kHz mono 16-bit PCM.
- Files per meeting: `mic.wav`, `system.wav`, `meeting.md` (plus `live.jsonl` for the live draft, see Task 8).
- Line labels: exactly `You` (mic track) and `Others` (system track).
- Speech models: multilingual only (never `.en`). Language: `auto` | `nl` | `en`.
- Performance target: final transcript + summary of a 60-minute meeting within ~10 minutes of Stop on the target ARM machine; summary ≤ ~4 min of that.
- CPU priority order: (1) call stays smooth, (2) recording never drops audio, (3) live preview. Inference threads run below normal priority.
- Action items: never invent owner names; unknown owner renders as `(no owner)`.
- Commits made while executing this plan end with the session's attribution lines.

## Review Focus

1. **Silent or near-empty meeting** (all silence, or under 5 s of speech): `meeting.md` is still written with "No speech detected." and the LLM is never called. Test: Task 9.
2. **App killed mid-recording:** WAV header sizes are wrong; `repair_wav` makes the file readable with all written audio. Test: Task 1.
3. **Speaker sound leaking into the mic:** the same utterance appears on both tracks; output keeps one line, labelled by the louder track. Test: Task 4.
4. **LLM returns malformed or partial JSON:** retry once; if it fails again, the transcript is still saved and the summary section says the summary failed and can be re-run. Test: Tasks 6 and 9.
5. **Meeting titles with characters invalid in Windows filenames** (`: / \ * ? " < > |`, trailing dots or spaces): folder names are sanitized, not rejected. Test: Task 8.

---

## File Structure

```
meeting-transcriber/
  Cargo.toml                      # workspace
  crates/core/                    # mt-core (platform independent)
    src/lib.rs
    src/types.rs                  # Segment, Track, Language, SpeechSpan, Progress
    src/audio/wav.rs              # CrashSafeWavWriter, repair_wav, read_wav_16k
    src/audio/resample.rs         # to_mono_16k
    src/vad.rs                    # detect_speech
    src/transcript/merge.rs       # merge_tracks (+ dedup)
    src/transcript/cleanup.rs     # clean_text
    src/transcript/render.rs      # render_transcript_lines
    src/summary/model.rs          # Summary, Topic, ActionItem (serde)
    src/summary/chunk.rs          # chunk_transcript
    src/summary/prompt.rs         # chunk_prompt, merge_prompt
    src/summary/run.rs            # summarize (retry, chunk + merge)
    src/markdown.rs               # render_meeting_md
    src/meeting.rs                # MeetingDir, sanitize_title, find_unfinished
    src/engine.rs                 # trait Transcriber, trait Llm
    src/pipeline.rs               # finalize_meeting
    src/live.rs                   # LiveScheduler (degrade levels)
    tests/fixtures/               # small generated WAVs (created by tests)
  crates/engines/                 # mt-engines: WhisperTranscriber, LlamaLlm
  crates/capture/                 # mt-capture: WASAPI (cfg(windows))
  crates/spike/                   # mt-spike CLI
  docs/perf-results.md            # filled in by Task 13
```

## Shared Interfaces (defined in Task 1 and Task 5, used everywhere)

```rust
// types.rs
pub enum Track { Mic, System }            // Mic => "You", System => "Others"
pub enum Language { Auto, Nl, En }
pub struct SpeechSpan { pub start_ms: u64, pub end_ms: u64 }
pub struct Segment {
    pub track: Track, pub start_ms: u64, pub end_ms: u64,
    pub text: String, pub lang: Option<String>, // "nl"/"en" as detected
    pub rms: f32,                              // mean RMS of the span's audio
}
pub enum Progress { Transcribing { pct: u8 }, Summarizing { pct: u8 }, Writing, Done }

// engine.rs
pub trait Transcriber: Send + Sync {
    /// samples: 16 kHz mono f32. Returns text and detected language for this clip.
    fn transcribe(&self, samples: &[f32], lang: Language) -> anyhow::Result<(String, Option<String>)>;
}
pub trait Llm: Send + Sync {
    fn complete(&self, prompt: &str, max_tokens: u32) -> anyhow::Result<String>;
    fn context_tokens(&self) -> u32;
}
```

---

### Task 1: Workspace, shared types, crash-safe WAV

**Files:**
- Create: `Cargo.toml`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/core/src/types.rs`, `crates/core/src/audio/mod.rs`, `crates/core/src/audio/wav.rs`
- Test: `crates/core/src/audio/wav.rs` (`#[cfg(test)]`)

**Interfaces:**
- Produces: types above; `CrashSafeWavWriter::create(path: &Path) -> Result<Self>`, `.write(&mut self, samples: &[f32]) -> Result<()>` (f32 → i16, clamped), `.finish(self) -> Result<()>`; header sizes rewritten every 2 s of audio and on `finish`. `repair_wav(path: &Path) -> Result<u64>` (returns sample count after fixing RIFF/data sizes from file length). `read_wav_16k(path: &Path) -> Result<Vec<f32>>` (requires 16 kHz mono, errors otherwise).

- [ ] **Step 1: Write failing tests**
  - `roundtrip_writes_and_reads`: write 1.0 s of a 440 Hz sine, `finish`, `read_wav_16k` → 16 000 samples, max abs diff vs input < 1e-3.
  - `repair_after_kill`: write 3.0 s, `std::mem::forget(writer)` (no finish), then overwrite bytes 4..8 and 40..44 with zeros, `repair_wav` → returns 48 000 and `read_wav_16k` yields 48 000 samples.
  - `clamps_out_of_range`: writing `[2.0, -2.0]` reads back `[≈1.0, ≈-1.0]`.
- [ ] **Step 2:** `cargo test -p mt-core wav` → FAIL (not defined).
- [ ] **Step 3:** Implement. Write a 44-byte PCM header by hand (hound's writer can't be left valid mid-stream); flush file after each header update.
- [ ] **Step 4:** `cargo test -p mt-core wav` → PASS.
- [ ] **Step 5:** Commit `feat(core): workspace, shared types, crash-safe wav`.

### Task 2: Resampling to 16 kHz mono

**Files:** Create `crates/core/src/audio/resample.rs`; test in same file.

**Interfaces:**
- Produces: `struct Resampler16k` with `new(in_rate: u32, in_channels: u16) -> Result<Self>` and `process(&mut self, interleaved: &[f32]) -> Vec<f32>` (streaming; keeps internal remainder between calls), `flush(&mut self) -> Vec<f32>`.

- [ ] **Step 1: Failing tests**
  - `stereo_48k_to_mono_16k_length`: 1.0 s of 48 kHz stereo fed in 10 ms chunks + flush → 16 000 ± 32 samples.
  - `downmix_averages_channels`: stereo L=0.5, R=-0.5 constant → output ≈ 0.0.
  - `passthrough_16k_mono`: 16 kHz mono input returns identical samples.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement with `rubato` (`SincFixedIn` or `FftFixedIn`); downmix by averaging before resampling.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): streaming resampler to 16k mono`.

### Task 3: Voice activity detection

**Files:** Create `crates/core/src/vad.rs`; test in same file.

**Interfaces:**
- Produces: `detect_speech(samples: &[f32], cfg: &VadConfig) -> Vec<SpeechSpan>`; `VadConfig { frame_ms: 30, threshold_db: -40.0, min_speech_ms: 250, hangover_ms: 300, pad_ms: 200, max_span_ms: 28_000 }` as `Default`. Spans are padded, merged when gaps < hangover, split at `max_span_ms` (whisper's 30 s window). Also `rms(samples: &[f32]) -> f32`.

- [ ] **Step 1: Failing tests** (synthetic audio: silence = zeros + noise at -60 dB, speech = sine at -20 dB)
  - `finds_single_burst`: 2 s silence, 1 s tone, 2 s silence → one span ≈ 1800–3200 ms.
  - `merges_short_gap`: tone, 200 ms silence, tone → one span.
  - `drops_click`: 100 ms tone only → no spans.
  - `splits_long_speech`: 70 s tone → 3 spans, each ≤ 28 000 ms, contiguous.
  - `all_silence_empty`: 10 s silence → `[]`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement energy-based frame classifier (dBFS per 30 ms frame).
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): energy VAD with padding and max span`.

### Task 4: Merge tracks and drop duplicates

**Files:** Create `crates/core/src/transcript/{mod.rs,merge.rs}`; test in `merge.rs`.

**Interfaces:**
- Consumes: `Segment`, `Track`.
- Produces: `merge_tracks(mic: Vec<Segment>, system: Vec<Segment>) -> Vec<Segment>` sorted by `start_ms`. Duplicate rule: two segments from different tracks whose time overlap is ≥ 50% of the shorter one AND whose normalized text similarity (`strsim::normalized_levenshtein` on lowercased, punctuation-stripped text) ≥ 0.8 → keep only the one with higher `rms`.

- [ ] **Step 1: Failing tests**
  - `interleaves_by_time`: mic@0s, system@1s, mic@2s → order Mic, System, Mic.
  - `drops_leaked_duplicate`: system "We moeten het budget afronden" 10–13 s rms 0.3; mic "we moeten het budget afronden." 10.2–13.1 s rms 0.05 → one segment, `Track::System`.
  - `keeps_crosstalk_with_different_text`: overlapping in time, similarity < 0.8 → both kept.
  - `empty_inputs`: both empty → empty.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): merge tracks with leak dedup`.

### Task 5: Rule-based cleanup, transcript rendering, engine traits

**Files:** Create `crates/core/src/transcript/cleanup.rs`, `crates/core/src/transcript/render.rs`, `crates/core/src/engine.rs`; tests in the first two.

**Interfaces:**
- Produces: `clean_text(s: &str) -> String`; `render_transcript_lines(segs: &[Segment]) -> String` producing lines `[HH:MM:SS] You: text`; the `Transcriber` and `Llm` traits exactly as in Shared Interfaces.

- [ ] **Step 1: Failing tests** (`clean_text`)
  - removes standalone fillers: `"uh ik denk eh dat uhm het werkt"` → `"Ik denk dat het werkt"`.
  - Dutch phrases: `"het is, zeg maar, klaar. nou ja, prima"` → `"Het is klaar. Prima"`.
  - English filler only when comma-delimited: `"It was, like, fine, you know."` → `"It was fine."`; `"I like this"` unchanged.
  - collapses repeats: `"the the plan plan"` → `"The plan"`.
  - spacing/capitals: `"hello .  world"` → `"Hello. World"`.
  - `render_transcript_lines`: Mic at 3 723 000 ms "Hoi" → `"[01:02:03] You: Hoi"`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement with `regex`. Filler set from spec: uh, eh, uhm, "nou ja", "zeg maar"; "like" and "you know" only between commas or sentence start + comma.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): cleanup rules, transcript rendering, engine traits`.

### Task 6: Summary model, chunking, prompts, summarize

**Files:** Create `crates/core/src/summary/{mod.rs,model.rs,chunk.rs,prompt.rs,run.rs}`; tests in `chunk.rs` and `run.rs`.

**Interfaces:**
- Consumes: `Llm`.
- Produces:
  ```rust
  #[derive(Serialize, Deserialize)]
  pub struct Summary { pub language: String, pub topics: Vec<Topic>, pub action_items: Vec<ActionItem> }
  pub struct Topic { pub title: String, pub points: Vec<String>, pub decisions: Vec<String> }
  pub struct ActionItem { pub owner: Option<String>, pub task: String, pub due: Option<String> }
  pub fn chunk_transcript(lines: &str, max_tokens: u32) -> Vec<String>  // token estimate = chars/4; split only on line boundaries
  pub fn chunk_prompt(chunk: &str, lang_hint: &str) -> String
  pub fn merge_prompt(partials: &[Summary], lang_hint: &str) -> String
  pub fn summarize(llm: &dyn Llm, transcript_lines: &str, lang_hint: &str,
                   progress: &dyn Fn(u8)) -> Result<Summary, SummaryError>
  ```
  `max_tokens` for chunks = `llm.context_tokens() - 2048` (room for prompt + answer). One chunk → no merge call.
- Prompt content (fixed): ask for JSON only matching the `Summary` schema; group by topics actually discussed; decisions only if explicitly agreed; action items with owner only when a name is said in the transcript, else `null`; never invent names; answer in `lang_hint` language; start prompt with `/no_think` (Qwen3 thinking off). Extract JSON as the substring from first `{` to last `}` before parsing.

- [ ] **Step 1: Failing tests**
  - `chunk_respects_limit_and_lines`: 1 000 lines of 80 chars, max 5 000 tokens → every chunk ≤ 20 000 chars, no line split, concatenation equals input.
  - `single_chunk_no_merge`: fake LLM counting calls, short transcript → exactly 1 call.
  - `multi_chunk_merges`: transcript forcing 3 chunks → 4 calls; result is the merge call's parsed JSON.
  - `retries_bad_json_once`: fake returns `"oops"` then valid JSON → Ok, 2 calls.
  - `fails_after_second_bad_json`: fake always `"{broken"` → `Err(SummaryError::InvalidOutput)`.
  - `null_owner_preserved`: JSON with `"owner": null` → `ActionItem.owner == None`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): chunked topic summary with retry`.

### Task 7: Markdown output

**Files:** Create `crates/core/src/markdown.rs`; test in same file.

**Interfaces:**
- Consumes: `Summary`, transcript lines string.
- Produces: `render_meeting_md(meta: &MeetingMeta, summary: SummaryState, transcript_lines: &str) -> String` where
  `MeetingMeta { title: String, started: chrono::NaiveDateTime, duration_s: u64, language: String /* "nl"|"en"|"mixed" */ , draft: bool }` and
  `enum SummaryState { Ok(Summary), NoSpeech, Failed }`.
  Layout exactly as the spec's "Summary format" plus `## Action items` with `- [ ] Owner: task (due)`; `(no owner)` when `None`; `(due)` omitted when `None`. `Failed` renders `_Summary failed. Use "Re-summarize" to try again._`. `NoSpeech` renders `_No speech detected._`. `draft: true` adds `> Draft transcript (live preview); final transcription failed.` under the header.

- [ ] **Step 1: Failing tests:** golden-string tests for `Ok` (2 topics, one with decisions, 2 action items: one owner + due, one `None`), `NoSpeech`, `Failed`, `draft`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): meeting markdown renderer`.

### Task 8: Meeting folders and recovery detection

**Files:** Create `crates/core/src/meeting.rs`; test in same file.

**Interfaces:**
- Produces: `sanitize_title(s: &str) -> String` (replace `<>:"/\|?*` and control chars with `-`, trim trailing dots/spaces, max 80 chars, empty → `"Meeting"`); `MeetingDir::create(root: &Path, started: NaiveDateTime, title: &str) -> Result<MeetingDir>` → folder `yyyy-mm-dd HHmm <title>` (suffix ` (2)` if exists); accessors `mic_wav()`, `system_wav()`, `md()`, `live_jsonl()`; `find_unfinished(root: &Path) -> Vec<PathBuf>` = folders with `mic.wav` or `system.wav` but no `meeting.md`. Live draft lines are appended to `live.jsonl` as serialized `Segment`s.

- [ ] **Step 1: Failing tests**
  - `sanitizes_windows_chars`: `"Q4: plan/budget?"` → `"Q4- plan-budget-"`; `"notes. "` → `"notes"`; `""` → `"Meeting"`.
  - `creates_unique_folder`: create twice same minute/title → second ends with ` (2)`.
  - `finds_unfinished`: tempdir with one complete and one audio-only folder → returns only the audio-only one.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): meeting folders, title sanitizing, recovery scan`.

### Task 9: Finalize pipeline

**Files:** Create `crates/core/src/pipeline.rs`; test in same file (fake `Transcriber` + fake `Llm`).

**Interfaces:**
- Consumes: Tasks 1–8.
- Produces:
  ```rust
  pub struct FinalizeConfig { pub language: Language, pub vad: VadConfig, pub title: String,
                              pub started: NaiveDateTime }
  pub enum FinalizeOutcome { Complete, SummaryFailed, NoSpeech, DraftOnly }
  pub fn finalize_meeting(dir: &MeetingDir, cfg: &FinalizeConfig, stt: &dyn Transcriber,
                          llm: &dyn Llm, progress: &dyn Fn(Progress)) -> Result<FinalizeOutcome>
  ```
  Steps: `repair_wav` both files (missing file = empty track) → read → `detect_speech` per track → transcribe each span (Transcribing pct = spans done / total) → build `Segment`s with `rms` → `merge_tracks` → `clean_text` each → language: by total speech duration per detected lang; "mixed" if minority ≥ 25% → if total speech < 5 s: write `NoSpeech`, no LLM call → else `summarize` (Summarizing pct) → write `meeting.md` atomically (write `meeting.md.tmp`, rename). On `SummaryError` write with `SummaryState::Failed`. If transcription returns `Err` for the whole run, render from `live.jsonl` with `draft: true` → `DraftOnly`.

- [ ] **Step 1: Failing tests**
  - `happy_path_writes_md`: WAVs with tone bursts, fake STT returns "hallo", fake LLM returns valid JSON → `Complete`; md contains `## Summary`, `## Action items`, `You:` and `Others:`.
  - `silence_skips_llm`: silent WAVs → `NoSpeech`, LLM call count 0, md contains `_No speech detected._`.
  - `llm_failure_still_saves_transcript`: LLM always bad JSON → `SummaryFailed`, md contains transcript lines and the failed note.
  - `stt_failure_uses_live_draft`: STT always `Err`, `live.jsonl` with 2 segments → `DraftOnly`, md has draft banner and both lines.
  - `missing_system_track_ok`: only `mic.wav` present → `Complete`, only `You:` lines.
  - `unrepaired_header_is_repaired`: mic.wav with zeroed sizes → still transcribed.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p mt-core` (full crate) → PASS.
- [ ] **Step 5:** Commit `feat(core): finalize pipeline with fallbacks`.

### Task 10: Live scheduler (degrade logic)

**Files:** Create `crates/core/src/live.rs`; test in same file.

**Interfaces:**
- Produces: `enum LiveLevel { Small, Base, BaseOthersOnly, Paused }`; `LiveScheduler::new() -> Self` (starts at `Small`); `.report(lag_ms: u64) -> LiveLevel` called after each processed chunk with "audio time not yet transcribed"; steps down one level when lag > 10 000 ms on 2 consecutive reports; never steps up during a meeting (spec only requires degrading; keeps behaviour predictable). `.level() -> LiveLevel`; `.status_text() -> Option<&'static str>` returns `"Live preview paused, full transcript after Stop"` when `Paused`.

- [ ] **Step 1: Failing tests:** stays `Small` with lag 3 000 forever; one spike of 12 000 then 2 000 → stays `Small`; 12 000 ×2 → `Base`; ×6 → `Paused` and stays; status text only when paused.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(core): live preview degrade scheduler`.

### Task 11: Engines (whisper.cpp, llama.cpp)

**Files:** Create `crates/engines/Cargo.toml`, `crates/engines/src/{lib.rs,whisper.rs,llama.rs}`; tests `crates/engines/tests/models.rs`.

**Interfaces:**
- Consumes: `Transcriber`, `Llm`, `Language`.
- Produces: `WhisperTranscriber::load(model_path: &Path, threads: u32) -> Result<Self>` (impl `Transcriber`; `Language::Auto` → whisper auto-detect, returns detected code; greedy decoding, no timestamps, `no_context = true`); `LlamaLlm::load(model_path: &Path, ctx_tokens: u32 /*8192*/, threads: u32) -> Result<Self>` (impl `Llm`; temperature 0.2; uses model's chat template). Default `threads` = physical cores − 2, min 2 (leave room for the call app). Set the inference thread priority below normal on Windows (`SetThreadPriority(THREAD_PRIORITY_BELOW_NORMAL)`), no-op elsewhere.

- [ ] **Step 1: Write integration tests** marked `#[ignore]`, reading model paths from env `MT_WHISPER_MODEL`, `MT_LLM_MODEL`:
  - `whisper_transcribes_fixture`: a committed 5 s Dutch clip `tests/fixtures/nl_hallo.wav` (record during Task 13, or generate with any TTS) → non-empty text, lang `"nl"`.
  - `llama_returns_json`: `chunk_prompt` on a 10-line fake transcript → output parses as `Summary`.
- [ ] **Step 2:** `cargo build -p mt-engines --release` on Windows ARM64 and x64 → compiles (CPU only, no GPU features).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** With models present: `cargo test -p mt-engines -- --ignored` → PASS.
- [ ] **Step 5:** Commit `feat(engines): whisper and llama implementations`.

### Task 12: WASAPI capture (Windows)

**Files:** Create `crates/capture/Cargo.toml`, `crates/capture/src/{lib.rs,wasapi_capture.rs}` (all `#[cfg(windows)]`, crate compiles to an empty lib elsewhere).

**Interfaces:**
- Consumes: `CrashSafeWavWriter`, `Resampler16k`, `rms`.
- Produces:
  ```rust
  pub enum Source { Mic { device_id: Option<String> }, Loopback { device_id: Option<String> } }
  pub enum CaptureEvent { Level { track: Track, rms: f32 }, Chunk { track: Track, samples: Vec<f32> },
                          DeviceLost { track: Track }, Reattached { track: Track } }
  pub fn start_capture(mic: Source, system: Source, mic_wav: &Path, system_wav: &Path,
                       events: crossbeam_channel::Sender<CaptureEvent>) -> Result<CaptureHandle>
  impl CaptureHandle { pub fn stop(self) -> Result<()> }
  ```
  One thread per source at `THREAD_PRIORITY_TIME_CRITICAL` (audio must never drop; it does no inference). Loopback = shared-mode render endpoint opened with the loopback flag; when nothing plays, write silence for elapsed time so both tracks stay time-aligned. `Chunk` events every 500 ms for the live preview. On device error: emit `DeviceLost`, keep the other thread running, poll the default device every 2 s and reattach, writing silence for the gap, then `Reattached`.
- [ ] **Step 1:** Manual test script in `crates/capture/README.md`: record 30 s while playing a YouTube video and talking; both WAVs 30 ± 0.5 s, playable, voice in `mic.wav`, video audio in `system.wav`.
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Run the manual test on Hugo's ARM64 laptop → passes. Then unplug the headset mid-recording → `DeviceLost`, recording continues, lengths still aligned.
- [ ] **Step 4:** Commit `feat(capture): wasapi mic and loopback capture`.

### Task 13: Spike CLI and performance run

**Files:** Create `crates/spike/Cargo.toml`, `crates/spike/src/main.rs`, `docs/perf-results.md`.

**Interfaces:**
- Consumes: everything above.
- Produces CLI:
  - `mt-spike record --root <dir> --title <t> --live-model <path>`: starts capture, prints live lines (`[mm:ss] You/Others: …`) from a worker thread fed by `Chunk` events through VAD + `WhisperTranscriber`, applying `LiveScheduler`; appends to `live.jsonl`; prints level changes and `DeviceLost`; Ctrl+C stops capture.
  - `mt-spike finalize <meeting-dir> --stt-model <path> --llm-model <path> [--lang auto|nl|en]`: runs `finalize_meeting`, prints progress and wall-clock time per phase.
  - `mt-spike resume --root <dir> ...`: runs `finalize` on each `find_unfinished` folder.
- [ ] **Step 1:** Implement the CLI (thin; all logic lives in `mt-core`).
- [ ] **Step 2:** On Hugo's ARM64 laptop, during a real Teams call of ≥ 10 min: run `record` with `ggml-small` (quantized). Record in `docs/perf-results.md`: did the call audio or video stutter (yes/no), final `LiveLevel`, CPU %.
- [ ] **Step 3:** Run `finalize` on a 60-minute recording (a real meeting or a long recorded talk + speech) with each candidate: whisper `medium` (q5) and `large-v3-turbo` (q5), each with Qwen3-4B Q4_K_M; also Qwen3-8B Q4_K_M once. Record transcribe time, summary time, total, and a 1–5 quality note for Dutch and English parts.
- [ ] **Step 4:** Write the decision in `docs/perf-results.md`: default final STT model = the most accurate one with total ≤ ~10 min; default LLM; default live model. These defaults feed Plan 2's first-run model picker.
- [ ] **Step 5:** Commit `feat(spike): cli and performance results`.

---

## Self-review notes

- Spec coverage: two-track capture (12), live transcript + degrade (10, 13), final VAD-only pass (3, 9), merge/You-Others (4), language auto + mixed (9, 11), cleanup (5), topic summary + action items + no invented owners (6, 7), md layout and storage (7, 8), error handling incl. failed summary, draft fallback, device loss, unfinished meetings (9, 12, 8/13), CPU priority (10, 11, 12), ARM64 + x64 (11), perf target + spike (13). UI, downloads, history, re-run, settings, consent notice, licences, installers → Plan 2.
- "Delete audio after summary" setting is a Plan 2 setting; nothing here deletes audio.
