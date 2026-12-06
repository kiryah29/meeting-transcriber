# Meeting Notes (desktop artifact)

Published artifact: https://claude.ai/artifact/N1HBpgcMiMnBJFvmTz7WQy (private to you).

## Install and first run (Windows)

1. Open the link in the Claude desktop app and choose **Install as app**
   (or press the button on the page). Open "Meeting Notes" from your apps.
2. Press **Allow access**: the app needs it to run its engine and read your
   meetings folder.
3. Press **Install engine**. It downloads `mt-spike.exe` and `mt-llm-worker.exe`
   (Windows ARM64) from the latest GitHub release of this repo into
   `%USERPROFILE%\MeetingTranscriber\bin`. Building from source is still possible
   under "Build from source instead", but needs clang; see the GitHub workflow.
4. Press **Download** for each missing model (about 3.3 GB in total with the defaults).
5. In Settings, press **Tray icon, shortcut and notifications** if you want them.

Recordings go to `Documents\Meetings`, one folder per meeting with `meeting.md`.

## Develop

- `node --test app/logic.test.mjs` — page logic tests
- `node app/build.mjs` — writes `app/dist/index.html` (logic.js inlined into page.html)
- `app/dist/index.html#demo` in a browser shows every screen with sample data.
