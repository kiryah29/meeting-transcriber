# Meeting Notes (desktop artifact)

Published artifact: https://claude.ai/artifact/N1HBpgcMiMnBJFvmTz7WQy (private to you).

## Install and first run (Windows)

1. Open the link in the Claude desktop app and choose **Install as app**
   (or press the button on the page). Open "Meeting Notes" from your apps.
2. Press **Allow access**: the app needs it to run its engine and read your
   meetings folder.
3. **Build the engine** once. Install the build tools (PowerShell):

   ```
   winget install Rustlang.Rustup
   winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --add Microsoft.VisualStudio.Component.VC.Tools.ARM64"
   winget install Kitware.CMake
   winget install LLVM.LLVM
   setx LIBCLANG_PATH "C:\Program Files\LLVM\bin"
   ```

   Then quit the Claude desktop app completely (also from the tray) and open it
   again, so it sees the new tools. Unzip the source, type that folder in the setup
   card and press **Build engine**. The two programs are copied to
   `%USERPROFILE%\MeetingTranscriber\bin`.
4. Press **Download** for each missing model (about 3.3 GB in total with the defaults).
5. In Settings, press **Tray icon, shortcut and notifications** if you want them.

Recordings go to `Documents\Meetings`, one folder per meeting with `meeting.md`.

## Develop

- `node --test app/logic.test.mjs` — page logic tests
- `node app/build.mjs` — writes `app/dist/index.html` (logic.js inlined into page.html)
- `app/dist/index.html#demo` in a browser shows every screen with sample data.
