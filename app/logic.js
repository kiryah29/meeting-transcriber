// Pure logic for the Meeting Notes desktop page. No DOM, no desktop API:
// everything here is unit-tested with `node --test app/`.

/** Splits a stream of stdout chunks into whole lines. */
export class LineSplitter {
  constructor() { this.rest = ""; }
  push(chunk) {
    const parts = (this.rest + chunk).split("\n");
    this.rest = parts.pop();
    return parts.map((l) => l.replace(/\r$/, ""));
  }
}

/** One engine event, or null for anything else (log noise, partial output). */
export function parseEvent(line) {
  const t = line.trim();
  if (!t.startsWith("{")) return null;
  try {
    const v = JSON.parse(t);
    return v && typeof v.event === "string" ? v : null;
  } catch {
    return null;
  }
}

/** Same rules as the engine's sanitize_title (Windows-safe folder names). */
export function sanitizeTitle(s) {
  const replaced = Array.from(s)
    .map((c) => (/[\u0000-\u001f\u007f-\u009f<>:"/\\|?*]/.test(c) ? "-" : c))
    .slice(0, 80)
    .join("");
  const trimmed = replaced.replace(/[. ]+$/, "").replace(/^\s+/, "");
  return trimmed === "" ? "Meeting" : trimmed;
}

const FOLDER_RE = /^(\d{4})-(\d{2})-(\d{2}) (\d{2})(\d{2}) (.+)$/;

/** `yyyy-mm-dd HHmm <title>` → { started, title }, or null. */
export function parseFolderName(name) {
  const m = FOLDER_RE.exec(name);
  if (!m) return null;
  const [y, mo, d, h, mi] = m.slice(1, 6).map(Number);
  const started = new Date(y, mo - 1, d, h, mi);
  const valid = started.getFullYear() === y && started.getMonth() === mo - 1 && started.getDate() === d
    && started.getHours() === h && started.getMinutes() === mi;
  return valid ? { started, title: m[6] } : null;
}

/** Meeting folders from a directory listing, newest first. `recordingName` (the
 *  folder being recorded right now) is left out so it can't be "finished" early. */
export function listMeetings(entries, recordingName = "") {
  return entries
    .filter((e) => e.isDirectory && e.name !== recordingName)
    .map((e) => {
      const p = parseFolderName(e.name);
      if (!p) return null;
      const audio = e.files.includes("mic.wav") || e.files.includes("system.wav");
      const md = e.files.includes("meeting.md");
      if (!audio && !md) return null;
      return { name: e.name, title: p.title, started: p.started, unfinished: audio && !md, hasAudio: audio };
    })
    .filter(Boolean)
    .sort((a, b) => b.started - a.started || b.name.localeCompare(a.name));
}

const ACTION_RE = /^- \[( |x)\] (.+?): (.+?)(?: \(([^()]+)\))?$/;
const LINE_RE = /^\[(\d\d:\d\d:\d\d)\] (You|Others): (.*)$/;

/** Reads meeting.md as written by the engine (see crates/core/src/markdown.rs). */
export function parseMeetingMd(md) {
  const lines = md.replace(/\r/g, "").split("\n");
  const title = (lines[0] || "").replace(/^# /, "");
  const meta = lines[1] || "";
  const draft = lines.some((l) => l.startsWith("> Draft transcript"));
  const section = (name) => {
    const start = lines.indexOf(`## ${name}`);
    if (start < 0) return [];
    let end = lines.findIndex((l, i) => i > start && l.startsWith("## "));
    if (end < 0) end = lines.length;
    return lines.slice(start + 1, end);
  };
  const summary = section("Summary");
  const summaryMd = summary.join("\n").trim();
  const actionItems = section("Action items")
    .map((l) => ACTION_RE.exec(l))
    .filter(Boolean)
    .map(([, x, owner, task, due]) => ({
      done: x === "x",
      owner: owner === "(no owner)" ? null : owner,
      task,
      due: due ?? null,
    }));
  const transcript = section("Transcript")
    .map((l) => LINE_RE.exec(l))
    .filter(Boolean)
    .map(([, time, who, text]) => ({ time, who, text }));
  return {
    title,
    meta,
    summaryMd,
    actionItems,
    transcript,
    failed: summaryMd.startsWith("_Summary failed."),
    noSpeech: summaryMd.startsWith("_No speech detected._"),
    draft,
  };
}

const SETUP_KEYS = ["engine", "worker", "sttModel", "liveModel", "baseModel", "llmModel"];

/** Which required pieces are missing. `exists` maps each key to true/false. */
export function setupStatus(exists) {
  const missing = SETUP_KEYS.filter((k) => !exists[k]);
  return { ready: missing.length === 0, missing };
}

export function formatClock(ms) {
  const s = Math.floor(ms / 1000);
  const two = (n) => String(n).padStart(2, "0");
  const h = Math.floor(s / 3600);
  return h > 0 ? `${h}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${two(Math.floor(s / 60))}:${two(s % 60)}`;
}

const WHISPER = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

/** Downloadable models. Sizes are approximate, for progress and a sanity check. */
export const MODELS = [
  { key: "live", label: "Live preview — Whisper small (q5_1)", file: "ggml-small-q5_1.bin", url: WHISPER + "ggml-small-q5_1.bin", sizeMB: 181 },
  { key: "base", label: "Live fallback — Whisper base (q5_1)", file: "ggml-base-q5_1.bin", url: WHISPER + "ggml-base-q5_1.bin", sizeMB: 57 },
  { key: "stt", label: "Final transcript — Whisper large-v3-turbo (q5_0)", file: "ggml-large-v3-turbo-q5_0.bin", url: WHISPER + "ggml-large-v3-turbo-q5_0.bin", sizeMB: 547 },
  { key: "stt", label: "Final transcript — Whisper medium (q5_0)", file: "ggml-medium-q5_0.bin", url: WHISPER + "ggml-medium-q5_0.bin", sizeMB: 514 },
  { key: "llm", label: "Summary — Qwen3 4B (Q4_K_M)", file: "Qwen3-4B-Q4_K_M.gguf", url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf", sizeMB: 2500 },
  { key: "llm", label: "Summary — Qwen3 8B (Q4_K_M, slower, better)", file: "Qwen3-8B-Q4_K_M.gguf", url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-Q4_K_M.gguf", sizeMB: 5030 },
];

export const DEFAULT_SETTINGS = {
  meetingsRoot: "~/Documents/Meetings",
  lang: "auto",
  liveModel: "ggml-small-q5_1.bin",
  baseModel: "ggml-base-q5_1.bin",
  sttModel: "ggml-large-v3-turbo-q5_0.bin",
  llmModel: "Qwen3-4B-Q4_K_M.gguf",
  deleteAudio: false,
  consented: false,
  sourceDir: "",
};

/** Plain advice for the build failures people actually hit on Windows ("" if unknown). */
export function buildHint(log) {
  if (/MSB1009|already configured\. Skipping configuration/i.test(log))
    return "An earlier, interrupted build left a half-finished CMake folder behind. Press \"Clean and build again\" (or run cargo clean in the source folder) and build again.";
  if (/link\.exe` not found|link\.exe.*not found/i.test(log))
    return "The Microsoft C++ linker is missing. Install Visual Studio Build Tools with \"Desktop development with C++\" (on an ARM laptop also the ARM64 build tools), then quit and reopen the Claude desktop app and build again.";
  if (/VCTargetsPath/.test(log) && /Platform='ARM64'/.test(log))
    return "CMake picked a Visual Studio version without ARM64 C++ tools. Run: setx CMAKE_GENERATOR \"Visual Studio 17 2022\" — then quit and reopen the Claude desktop app, press \"Clean and build again\".";
  if (/is `cmake` not installed|failed to execute command: program not found\s*\n\s*is `cmake`/i.test(log))
    return "CMake is missing. Run: winget install Kitware.CMake — then quit and reopen the Claude desktop app and build again.";
  if (/libclang/i.test(log))
    return "LLVM (libclang) is missing. Run: winget install LLVM.LLVM and setx LIBCLANG_PATH \"C:\\Program Files\\LLVM\\bin\" — then quit and reopen the Claude desktop app and build again.";
  if (/'cargo' is not recognized|cargo: command not found/i.test(log))
    return "Rust isn't visible to the app yet. Quit and restart the Claude desktop app (it reads your PATH when it starts), then build again.";
  return "";
}

const RELEASE = "https://github.com/kiryah29/meeting-transcriber/releases/latest/download/";

/** The two engine programs, built for Windows ARM64 by GitHub Actions. */
export const ENGINE_DOWNLOADS = ["mt-spike.exe", "mt-llm-worker.exe"].map((file) => ({ file, url: RELEASE + file }));
