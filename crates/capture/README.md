# mt-capture

Records the microphone (`mic.wav`, "You") and everything the PC plays (`system.wav`,
"Others", WASAPI loopback on the output device) as 16 kHz mono WAV, crash-safe.

`src/track.rs` (resampling, WAV writing, 500 ms live chunks, silence padding to keep
both tracks aligned) is platform independent and unit-tested: `cargo test -p mt-capture`.
`src/wasapi_capture.rs` is the Windows glue and is only compiled on Windows.

## Manual test on Windows (ARM64 laptop)

1. `cargo build -p mt-spike --release`
2. Start a YouTube video, then run
   `target\release\mt-spike record --root %TEMP%\mt-test --title capture-test --live-model <ggml-small.bin>`
3. Talk for a bit, then press Ctrl+C after about 30 seconds.
4. Check: in the new folder, `mic.wav` and `system.wav` are both 30 ± 0.5 s and play
   back; `mic.wav` has your voice, `system.wav` has the video audio.
5. Repeat and unplug the headset in the middle: the CLI prints `DeviceLost`, then
   `Reattached` when Windows switches device; recording continues and both files still
   have the same length.
