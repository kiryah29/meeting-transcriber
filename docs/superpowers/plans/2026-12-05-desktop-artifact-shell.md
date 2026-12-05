# Meeting Transcriber — Desktop Artifact Shell Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Claude desktop artifact ("Meeting Notes") that records, shows the live transcript, runs the local engine after Stop and shows meetings with their topic summaries, plus the two small engine changes it needs.

**Architecture:** The engine CLI (`mt-spike`) gains a `--json` mode (one JSON event per stdout line) and a clean stop via stdin. The artifact is one self-contained HTML page: pure logic in `app/logic.js` (unit-tested with `node --test`), UI in `app/page.html`, joined by `app/build.mjs` into `app/dist/index.html`, published with the `desktop` capability. A `?demo` mode fakes the desktop API so the screens can be checked in a browser.

**Tech Stack:** Rust (existing workspace), plain HTML/CSS/JS (no framework, no CDN), Node 18+ for tests/build, Claude artifacts `desktop` capability.

**Spec:** `docs/superpowers/specs/2026-12-05-desktop-artifact-shell-design.md` (on top of `2026-12-05-meeting-transcriber-design.md`)

## Global Constraints

- No network calls from the page except model downloads the user presses (`curl.exe` via the engine-side shell).
- Paths: engine `~/MeetingTranscriber/bin/mt-spike.exe`, `~/MeetingTranscriber/bin/mt-llm-worker.exe`; models `~/MeetingTranscriber/models/`; settings `~/MeetingTranscriber/settings.json`; meetings default `~/Documents/Meetings`.
- Manifest permissions exactly: `["full-access", "menu-bar", "notifications", "shortcuts"]`.
- Global shortcut: `Ctrl+Shift+M` start/stop. Tray icon red while recording.
- Labels `You` / `Others`; consent notice shown before the first recording.
- Values from the engine or files are set with `textContent`, never as HTML.
- Delete-audio-after-summary defaults to off; deleting uses `shell.trashItem`.

## Review Focus

1. **Engine or models missing** (first run, moved files): setup screen says what's missing; nothing crashes. Test: Task 3 `setupStatus`.
2. **Noise on the engine's stdout** (whisper/llama log lines, partial lines split across chunks): ignored; only whole JSON lines become events. Test: Task 3 `LineSplitter`, `parseEvent`.
3. **App closed or crashed mid-recording:** next start shows that meeting as unfinished with a Finish button. Test: Task 3 `listMeetings` flags `unfinished`.
4. **Rename with characters Windows forbids:** same sanitizing as the engine. Test: Task 3 `sanitizeTitle` uses the Rust cases.
5. **Hundreds of meetings / odd folders in the meetings root:** newest first, non-meeting folders skipped. Test: Task 3 `listMeetings`.

---

## File Structure

```
crates/core/src/events.rs        # Event enum → one JSON line
crates/core/src/live.rs          # + LiveBuffer::take
crates/spike/src/lib.rs          # stop_requested(reader) helper (testable)
crates/spike/src/main.rs         # --json for finalize/resume
crates/spike/src/record.rs       # --json, stdin stop, flush live buffers
app/logic.js                     # pure functions (ES module)
app/logic.test.mjs               # node --test
app/page.html                    # markup, styles, UI script (imports logic via build)
app/build.mjs                    # inlines logic.js → app/dist/index.html
```

---

### Task 1: Engine JSON events

**Files:** Create `crates/core/src/events.rs`; modify `crates/core/src/lib.rs`, `crates/spike/src/main.rs`; test in `events.rs` and `crates/spike/tests/cli.rs`.

**Interfaces:**
- Produces:
  ```rust
  #[derive(Serialize)] #[serde(tag = "event", rename_all = "snake_case")]
  pub enum Event {
      Recording { dir: String },
      Live { track: String /* "You"|"Others" */, start_ms: u64, text: String },
      Level { track: String, rms: f32 },
      Device { track: String, state: String /* "lost"|"back" */ },
      LiveLevel { level: String /* "Small"|"Base"|"BaseOthersOnly"|"Paused" */, note: Option<String> },
      Saved { dir: String },
      Progress { phase: String /* "transcribing"|"summarizing"|"writing" */, pct: u8 },
      Finished { dir: String, outcome: String /* FinalizeOutcome as Debug */, seconds: f64 },
      NothingToFinish,
      Error { message: String },
  }
  impl Event { pub fn line(&self) -> String }  // compact JSON + "\n"
  ```
  `mt-spike finalize|resume … --json` prints only Event lines on stdout (human text goes to stderr); on failure prints `Error` and exits non-zero.

- [ ] Test `event_lines`: `Event::Progress{phase:"summarizing".into(),pct:40}.line()` == `{"event":"progress","phase":"summarizing","pct":40}\n`; `Event::NothingToFinish.line()` == `{"event":"nothing_to_finish"}\n`.
- [ ] CLI tests: `resume --root <empty> --json …` stdout == `{"event":"nothing_to_finish"}\n`; `finalize <dir> --json --stt-model /nonexistent/x.bin …` exits non-zero and stdout's last line parses with `event == "error"` and message containing `x.bin`.
- [ ] Run → FAIL; implement; `cargo test -p mt-core --lib events && cargo test -p mt-spike` → PASS; commit `feat(engine): --json event output`.

### Task 2: Clean stop and flush for record

**Files:** Create `crates/spike/src/lib.rs`; modify `crates/core/src/live.rs`, `crates/spike/src/record.rs`, `crates/spike/Cargo.toml`.

**Interfaces:**
- Produces: `LiveBuffer::take(&mut self) -> Option<(u64, Vec<f32>)>` (returns buffered audio if any, empties the buffer); `mt_spike::stop_requested(r: impl BufRead) -> bool` (blocks until a line equal to `stop` after trim, case-insensitive → true; EOF → true). `record` gets `--json`; a thread reads stdin with `stop_requested` and sets the stop flag (Ctrl+C still works); at the end each track's `take()` clip is transcribed and emitted before `Saved`.
- [ ] Tests: `take_returns_rest_and_empties` (push 700 ms loud → `take()` gives (start, 700 ms) then `None`); `stop_on_stop_line` (`Cursor::new("hello\n STOP \n")` → true); `stop_on_eof` (`Cursor::new("")` → true).
- [ ] Run → FAIL; implement; tests → PASS; `cargo build -p mt-spike`; commit `feat(engine): record stops on stdin and flushes live audio`.

### Task 3: Page logic

**Files:** Create `app/logic.js`, `app/logic.test.mjs`.

**Interfaces (all exported from `app/logic.js`):**
- `class LineSplitter { push(chunk: string): string[] }` — returns complete lines, keeps the remainder.
- `parseEvent(line: string): object|null` — JSON with an `event` field, else `null`.
- `sanitizeTitle(s: string): string` — same rules as Rust `sanitize_title` (replace `<>:"/\|?*` and control chars with `-`, max 80 chars, trim trailing dots/spaces, empty → `Meeting`).
- `parseFolderName(name: string): {started: Date, title: string}|null` — `yyyy-mm-dd HHmm <title>`.
- `listMeetings(entries: {name, isDirectory, files: string[]}[]): {name, title, started, unfinished}[]` — meeting folders only (parsable name and at least one of `mic.wav`/`system.wav`/`meeting.md`), `unfinished` = audio but no `meeting.md`, newest first.
- `parseMeetingMd(md: string): {title, meta, summaryMd, actionItems: {done, owner, task, due}[], transcript: {time, who, text}[], failed: bool, noSpeech: bool, draft: bool}` — matches the Plan 1 renderer's layout.
- `setupStatus(exists: Record<string, boolean>, settings): {ready: bool, missing: string[]}` — keys: `engine`, `worker`, `sttModel`, `liveModel`, `llmModel`.
- `formatClock(ms: number): string` → `mm:ss`, or `h:mm:ss` from 1 hour.
- `MODELS`: list of `{key, label, file, url, sizeMB}` for ggml-small-q5_1, ggml-base-q5_1, ggml-medium-q5_0, ggml-large-v3-turbo-q5_0, Qwen3-4B Q4_K_M, Qwen3-8B Q4_K_M (Hugging Face resolve URLs).
- `DEFAULT_SETTINGS = {meetingsRoot: "~/Documents/Meetings", lang: "auto", liveModel: "ggml-small-q5_1.bin", baseModel: "ggml-base-q5_1.bin", sttModel: "ggml-large-v3-turbo-q5_0.bin", llmModel: "Qwen3-4B-Q4_K_M.gguf", deleteAudio: false, consented: false}`.

- [ ] Tests (node:test): `LineSplitter` with `'{"a"'`, `':1}\nnoise\n{"event":"x"}\n'` → lines `['{"a":1}','noise','{"event":"x"}']`; `parseEvent('noise')===null`, `parseEvent('{"a":1}')===null`, `parseEvent('{"event":"live","text":"hi"}').text==='hi'`; `sanitizeTitle` cases `"Q4: plan/budget?"→"Q4- plan-budget-"`, `"notes. "→"notes"`, `""→"Meeting"`, 200×`x` → length 80; `parseFolderName("2026-12-05 0930 Weekly sync (2)")` → 09:30, title `Weekly sync (2)`, `"random"→null`; `listMeetings` with one finished, one audio-only, one random folder, one empty dated folder → 2 meetings, newest first, audio-only `unfinished:true`; `parseMeetingMd` on the Plan 1 golden output (topics, 2 action items incl. `(no owner)` and due, 2 transcript lines) and on the Failed / NoSpeech / draft variants; `setupStatus` all true → ready, missing models → `missing` lists them; `formatClock(65_000)==="01:05"`, `formatClock(3_723_000)==="1:02:03"`.
- [ ] `node --test app/` → FAIL; implement; → PASS; commit `feat(app): page logic`.

### Task 4: Page UI and desktop integration

**Files:** Create `app/page.html`, `app/build.mjs`; generates `app/dist/index.html`.

**Interfaces:**
- Consumes: Task 3 exports; Task 1/2 events; desktop API (`fs`, `childProcess.spawn`, `tray.set`, `globalShortcut.register`, `notification.show`, `shell.openPath`, `shell.trashItem`, `install`, `app.dock.setIcon`).
- `build.mjs`: reads `logic.js`, strips `export ` keywords, inserts it at `/*LOGIC*/` in `page.html`, writes `dist/index.html`; fails if the marker is missing.
- Page behaviour (spec "Screens"): not installed → explanation + Install/Open button; installed → setup check (Task 3 `setupStatus`) → consent notice once → tabs Record / Meetings / Settings. Record spawns `mt-spike record --root <root> --title <t> --live-model <models>/<liveModel> --base-model … --lang … --json`, splits stdout with `LineSplitter`, renders `live` lines, `level` meters, `device` and `live_level` notices; Stop writes `stop\n`; on `saved` spawns `finalize … --json` and shows `progress`; on `finished` notifies, moves `mic.wav`/`system.wav` to the Recycle Bin with `shell.trashItem` when `deleteAudio` is on and the outcome is `Complete`, and opens the meeting. Meetings tab lists `listMeetings` of `fs.readdir` results, Finish runs `finalize` on unfinished ones, meeting view renders `parseMeetingMd` with Copy summary / Open folder / Re-summarize / Re-transcribe (both: `finalize`) / Rename (`fs.rename` to the sanitized name keeping the date prefix). Settings saves `settings.json`. Setup: Build engine runs `cargo build --release -p mt-spike -p mt-llm-worker` in a source folder the user types, streams output, then copies both exes to `bin`; model buttons run `curl.exe -L -o <file>.part <url>` then rename, showing progress from `--progress-bar` output.
- Tray: icon drawn on canvas (grey idle, red recording) with menu Start/Stop recording, Show. Shortcut Ctrl+Shift+M toggles recording. App icon drawn on a 256 px canvas.
- `?demo` (or no desktop API and URL has `#demo`): an in-page fake desktop with canned meetings and a fake recording that emits live lines, so screens can be checked in a browser.
- [ ] `node app/build.mjs` → writes `app/dist/index.html`; `node --test app/` still PASS.
- [ ] Open `dist/index.html#demo` in a headless browser (artifact-emulator skill or Playwright): screenshots of Record (live lines visible), Meetings list (one unfinished flagged), Meeting view (topics + action items), Settings; no console errors.
- [ ] Commit `feat(app): meeting notes desktop page`.

### Task 5: Publish

- [ ] Publish `app/dist/index.html` as a new artifact titled "Meeting Notes" (icon word `mic`), then `declare_capabilities` with `{desktop: {}}`.
- [ ] Check the published page loads (install button state "available"/"unavailable" path renders, no console errors).
- [ ] Commit the final `dist/index.html` and record the artifact link in `app/README.md` with install + first-run steps.
