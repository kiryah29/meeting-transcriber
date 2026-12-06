import { test } from "node:test";
import assert from "node:assert/strict";
import {
  LineSplitter, parseEvent, sanitizeTitle, parseFolderName, listMeetings,
  parseMeetingMd, setupStatus, formatClock, MODELS, DEFAULT_SETTINGS,
} from "./logic.js";

test("LineSplitter keeps partial lines", () => {
  const s = new LineSplitter();
  assert.deepEqual(s.push('{"a"'), []);
  assert.deepEqual(s.push(':1}\nnoise\n{"event":"x"}\n'), ['{"a":1}', "noise", '{"event":"x"}']);
  assert.deepEqual(s.push("tail\r\n"), ["tail"]);
});

test("parseEvent only accepts JSON with an event", () => {
  assert.equal(parseEvent("noise"), null);
  assert.equal(parseEvent('{"a":1}'), null);
  assert.equal(parseEvent('{"event":"live","text":"hi"}').text, "hi");
  assert.equal(parseEvent(""), null);
});

test("sanitizeTitle matches the engine", () => {
  assert.equal(sanitizeTitle("Q4: plan/budget?"), "Q4- plan-budget-");
  assert.equal(sanitizeTitle("notes. "), "notes");
  assert.equal(sanitizeTitle(""), "Meeting");
  assert.equal(sanitizeTitle("a\u0007b"), "a-b");
  assert.equal(sanitizeTitle("a\u0085b"), "a-b");
  assert.equal(sanitizeTitle("x".repeat(200)).length, 80);
});

test("parseFolderName", () => {
  const p = parseFolderName("2026-12-05 0930 Weekly sync (2)");
  assert.equal(p.title, "Weekly sync (2)");
  assert.equal(p.started.getHours(), 9);
  assert.equal(p.started.getMinutes(), 30);
  assert.equal(p.started.getDate(), 5);
  assert.equal(parseFolderName("random"), null);
  assert.equal(parseFolderName("2026-13-45 9999 x"), null);
});

test("listMeetings: meetings only, newest first, unfinished flagged", () => {
  const list = listMeetings([
    { name: "2026-12-01 1000 Old", isDirectory: true, files: ["mic.wav", "system.wav", "meeting.md"] },
    { name: "2026-12-05 0930 Cut off", isDirectory: true, files: ["mic.wav", "live.jsonl"] },
    { name: "random folder", isDirectory: true, files: ["meeting.md"] },
    { name: "2026-12-04 0800 Empty", isDirectory: true, files: [] },
    { name: "2026-12-03 0800 notes.txt", isDirectory: false, files: [] },
  ]);
  assert.deepEqual(list.map((m) => [m.title, m.unfinished, m.hasAudio]), [["Cut off", true, true], ["Old", false, true]]);
  const noAudio = listMeetings([{ name: "2026-12-01 1000 Trashed", isDirectory: true, files: ["meeting.md"] }]);
  assert.equal(noAudio[0].hasAudio, false);
  const skip = listMeetings([{ name: "2026-12-05 1030 Live", isDirectory: true, files: ["mic.wav"] }], "2026-12-05 1030 Live");
  assert.deepEqual(skip, []);
});

const GOLDEN = "# Weekoverleg — 2026-12-05 09:30\n" +
  "Duration: 01:02 · Language: nl\n\n" +
  "## Summary\n\n" +
  "### Budget\n- Te krap\n- Decision: Extra €500\n\n" +
  "### Planning\n- Uitstel\n\n" +
  "## Action items\n\n" +
  "- [ ] Hugo: Budget sturen (vrijdag)\n" +
  "- [ ] (no owner): Zaal boeken\n\n" +
  "## Transcript\n\n" +
  "[00:00:01] You: Hoi\n[00:00:03] Others: Hallo\n";

test("parseMeetingMd reads the engine's layout", () => {
  const m = parseMeetingMd(GOLDEN);
  assert.equal(m.title, "Weekoverleg — 2026-12-05 09:30");
  assert.equal(m.meta, "Duration: 01:02 · Language: nl");
  assert.ok(m.summaryMd.includes("### Budget") && m.summaryMd.includes("Decision: Extra €500"));
  assert.ok(!m.summaryMd.includes("Action items"));
  assert.deepEqual(m.actionItems, [
    { done: false, owner: "Hugo", task: "Budget sturen", due: "vrijdag" },
    { done: false, owner: null, task: "Zaal boeken", due: null },
  ]);
  assert.deepEqual(m.transcript, [
    { time: "00:00:01", who: "You", text: "Hoi" },
    { time: "00:00:03", who: "Others", text: "Hallo" },
  ]);
  assert.equal(m.failed || m.noSpeech || m.draft, false);
});

test("parseMeetingMd variants", () => {
  const failed = parseMeetingMd("# T — 2026-12-05 09:30\nDuration: 00:10 · Language: en\n\n## Summary\n\n_Summary failed. Use \"Re-summarize\" to try again._\n\n## Transcript\n\n[00:00:01] You: Hi\n");
  assert.equal(failed.failed, true);
  assert.equal(failed.transcript.length, 1);
  const none = parseMeetingMd("# T — 2026-12-05 09:30\nDuration: 00:00 · Language: en\n\n## Summary\n\n_No speech detected._\n");
  assert.equal(none.noSpeech, true);
  assert.deepEqual(none.transcript, []);
  const draft = parseMeetingMd("# T — 2026-12-05 09:30\nDuration: 00:10 · Language: nl\n> Draft transcript (live preview); final transcription failed.\n\n## Summary\n\n_Summary failed. Use \"Re-summarize\" to try again._\n");
  assert.equal(draft.draft, true);
});

test("setupStatus", () => {
  const all = { engine: true, worker: true, sttModel: true, liveModel: true, baseModel: true, llmModel: true };
  assert.deepEqual(setupStatus({ ...all, baseModel: false }), { ready: false, missing: ["baseModel"] });
  assert.deepEqual(setupStatus(all), { ready: true, missing: [] });
  assert.deepEqual(setupStatus({ ...all, sttModel: false, llmModel: false }),
    { ready: false, missing: ["sttModel", "llmModel"] });
});

test("formatClock", () => {
  assert.equal(formatClock(65_000), "01:05");
  assert.equal(formatClock(3_723_000), "1:02:03");
  assert.equal(formatClock(0), "00:00");
});

test("defaults point at listed models", () => {
  const files = MODELS.map((m) => m.file);
  for (const k of ["liveModel", "baseModel", "sttModel", "llmModel"]) assert.ok(files.includes(DEFAULT_SETTINGS[k]), k);
  assert.equal(DEFAULT_SETTINGS.deleteAudio, false);
  assert.ok(MODELS.every((m) => m.url.startsWith("https://huggingface.co/")));
});

test("buildHint names the missing tool", async () => {
  const { buildHint } = await import("./logic.js");
  assert.match(buildHint("error: linker `link.exe` not found"), /Build Tools/);
  assert.match(buildHint("failed to execute command: program not found\nis `cmake` not installed?"), /CMake/);
  assert.match(buildHint("Unable to find libclang: \"couldn't find any valid shared libraries\""), /LLVM/);
  assert.match(buildHint("'cargo' is not recognized as an internal or external command"), /restart/i);
  assert.match(buildHint("CMake project was already configured. Skipping configuration step.\nMSBUILD : error MSB1009: Project file does not exist.\nSwitch: install.vcxproj"), /cargo clean/);
  assert.equal(buildHint("error[E0308]: mismatched types"), "");
  // A log that mentions cmake and, much later, "not found" for something else is not "CMake missing".
  assert.doesNotMatch(buildHint('running: "cmake" "--build" x\nerror: file not found: foo.h'), /CMake is missing/);
  // Generator without ARM64 tools (Build Tools 2026 picked over 2022).
  assert.match(buildHint("Failed to run MSBuild command:\n to get the value of VCTargetsPath:\n Configuration='Debug'  Platform='ARM64'"), /CMAKE_GENERATOR/);
});

test("engine downloads come from the repo's latest release", async () => {
  const { ENGINE_DOWNLOADS } = await import("./logic.js");
  assert.deepEqual(ENGINE_DOWNLOADS.map((e) => e.file), ["mt-spike.exe", "mt-llm-worker.exe"]);
  for (const e of ENGINE_DOWNLOADS) assert.equal(e.url, `https://github.com/kiryah29/meeting-transcriber/releases/latest/download/${e.file}`);
});
