# Meeting Transcriber — Desktop Artifact Shell (replaces the Tauri app, Plan 2)

Date: 2026-12-05
Status: draft, awaiting owner approval
Builds on: `2026-12-05-meeting-transcriber-design.md` (all goals, anti-goals and
the core engine stay as they are).

## What changes and why

Hugo asked to build the app as a Claude artifact. The app window, history,
settings and tray icon become a **desktop artifact**: a published artifact that
Hugo installs as a Windows app from the Claude desktop app. With the
`full-access` permission it can run programs and read files on his PC, so it
drives the **local engine from Plan 1** (`mt-spike`, `mt-llm-worker`). Audio,
transcripts and summaries never leave the machine: the page makes no network
calls except optional model downloads Hugo starts himself.

## Approaches considered

| Option | Trade-off |
|---|---|
| **Desktop artifact + local engine (chosen)** | Fast to build UI, installs from Claude, stays local. `full-access` is only allowed for people in Hugo's own organization, so friends outside it can't use it yet. Needs the Claude desktop app. |
| Browser artifact using Claude dictation + Claude summary | No Windows build, but only hears Hugo's mic (not the others) and sends audio/text to the cloud. Breaks the core goal. |
| Tauri app (original Plan 2) | Freely shareable installer, more build work. Stays available later; the engine is the same. |

## How it works

- **Engine location:** `~\MeetingTranscriber\` holds `bin\mt-spike.exe`,
  `bin\mt-llm-worker.exe`, `models\`, `settings.json`. Meetings go to
  `~\Documents\Meetings\` (configurable), same folder layout as Plan 1.
- **Recording:** the page spawns `mt-spike record … --json`. The engine prints
  one JSON line per event (live line, level, device lost/back, degrade level).
  **Stop** writes `stop` to its stdin so it finishes cleanly (killing would
  still be recoverable thanks to the crash-safe WAVs).
- **After Stop:** the page spawns `mt-spike finalize <folder> --json` and shows
  its progress events, then opens the meeting.
- **Engine changes needed (small, tested):** `--json` event output for
  `record`, `finalize` and `resume`; `record` stops on a `stop` line on stdin and
  also transcribes what's left in the live buffer (closes a deferred minor).

## Screens

- **Record:** big Record/Stop button, timer, red indicator, mic and system level
  meters, live transcript (You / Others), degrade notice.
- **Processing:** "Transcribing 40%" → "Summarizing" → done; a notification
  when the summary is ready.
- **Meeting:** summary by topic, action items, transcript; Copy summary, Open
  folder, Re-summarize, Re-transcribe, Rename.
- **History:** past meetings from the meetings folder, newest first; unfinished
  ones flagged with a "Finish" button (resume).
- **Settings:** meetings folder, language (auto / nl / en), model files,
  delete-audio-after-summary (off by default).
- **First run / setup check:** consent notice; checks that the two engine
  programs and the models exist. Missing engine → a "Build engine" step that runs
  `cargo build --release` in the source folder Hugo points to, with live output
  (Hugo still installs Rust and the C++ build tools once). Missing models →
  download buttons (`curl.exe` from Hugging Face, with progress and size check);
  Hugo presses each one.
- **Tray icon** (red while recording) with Start/Stop and Show; global shortcut
  **Ctrl+Shift+M** to start/stop.

## Outside the installed app

In a browser or the artifact panel, the page shows what the app is and an
"Install as app" button (the desktop API is only there once installed).

## Left to the builder

Visual design, JSON event field names, how model download URLs are listed,
exact layout of the level meters.

## Known limits

- Can only be tested on Hugo's PC (the desktop API exists only in the installed
  app); this workspace can only check the page in a browser.
- The engine must still be built on Windows once.
- Sharing with friends outside Hugo's organization waits for the Tauri route.
