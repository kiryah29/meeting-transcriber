//! mt-spike: command-line driver for the performance spike on the target laptop.
//!   record   — capture mic + system audio with a live preview (Windows only)
//!   finalize — final transcript + summary for one meeting folder, with timings
//!   resume   — finalize every unfinished meeting folder under a root
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use mt_core::engine::Llm;
use mt_core::events::Event;
use mt_core::meeting::{find_unfinished, parse_folder_name, MeetingDir};
use mt_core::pipeline::{finalize_meeting, FinalizeConfig};
use mt_core::types::{Language, Progress};
use mt_core::worker_llm::WorkerLlm;
use mt_engines::WhisperTranscriber;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[cfg(windows)]
mod record;

#[derive(Parser)]
#[command(about = "Meeting transcriber performance spike")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args, Clone)]
struct ModelArgs {
    /// Whisper model for the final pass (ggml .bin)
    #[arg(long)]
    stt_model: PathBuf,
    /// Summary model (.gguf)
    #[arg(long)]
    llm_model: PathBuf,
    /// auto | nl | en
    #[arg(long, default_value = "auto")]
    lang: String,
    /// Path to mt-llm-worker (default: next to this program)
    #[arg(long)]
    llm_worker: Option<PathBuf>,
    #[arg(long, default_value_t = 8192)]
    ctx: u32,
    /// Print one JSON event per line on stdout (for the desktop app)
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Cmd {
    Record {
        #[arg(long)]
        root: PathBuf,
        #[arg(long, default_value = "Meeting")]
        title: String,
        /// Whisper model for the live preview (e.g. ggml-small)
        #[arg(long)]
        live_model: PathBuf,
        /// Smaller model used when the live preview falls behind (e.g. ggml-base)
        #[arg(long)]
        base_model: Option<PathBuf>,
        #[arg(long, default_value = "auto")]
        lang: String,
        /// Print one JSON event per line on stdout; stop with a "stop" line on stdin
        #[arg(long)]
        json: bool,
    },
    Finalize {
        dir: PathBuf,
        #[command(flatten)]
        models: ModelArgs,
    },
    Resume {
        #[arg(long)]
        root: PathBuf,
        #[command(flatten)]
        models: ModelArgs,
    },
}

pub fn parse_lang(s: &str) -> Result<Language> {
    Ok(match s {
        "auto" => Language::Auto,
        "nl" => Language::Nl,
        "en" => Language::En,
        other => bail!("--lang must be auto, nl or en (got {other})"),
    })
}

fn worker_path(arg: &Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = arg {
        return Ok(p.clone());
    }
    let exe = std::env::current_exe()?;
    let name = if cfg!(windows) { "mt-llm-worker.exe" } else { "mt-llm-worker" };
    Ok(exe.parent().context("exe has no folder")?.join(name))
}

fn finalize_one(dir: &Path, m: &ModelArgs, stt: &WhisperTranscriber, llm: &dyn Llm) -> Result<()> {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let (started, title) = parse_folder_name(name)
        .unwrap_or_else(|| (chrono::Local::now().naive_local(), name.to_string()));
    let cfg = FinalizeConfig { language: parse_lang(&m.lang)?, vad: Default::default(), title, started };

    let t0 = Instant::now();
    let marks: RefCell<Vec<(&'static str, Instant)>> = RefCell::new(vec![("start", t0)]);
    let last_pct = RefCell::new(255u8);
    let progress = |p: Progress| {
        let (phase, pct) = match p {
            Progress::Transcribing { pct } => ("transcribing", pct),
            Progress::Summarizing { pct } => ("summarizing", pct),
            Progress::Writing => ("writing", 100),
            Progress::Done => ("done", 100),
        };
        let mut mk = marks.borrow_mut();
        if mk.last().map(|m| m.0) != Some(phase) {
            mk.push((phase, Instant::now()));
            *last_pct.borrow_mut() = 255;
        }
        if *last_pct.borrow() != pct && pct % 5 == 0 {
            *last_pct.borrow_mut() = pct;
            if m.json && phase != "done" {
                Event::Progress { phase: phase.into(), pct }.emit();
            } else {
                eprintln!("  {phase} {pct}%");
            }
        }
    };
    let outcome = finalize_meeting(&MeetingDir::open(dir), &cfg, stt, llm, &progress)?;
    let mk = marks.into_inner();
    if m.json {
        Event::Finished { dir: dir.display().to_string(), outcome: format!("{outcome:?}"),
                          seconds: t0.elapsed().as_secs_f64() }.emit();
        return Ok(());
    }
    println!("{} → {:?}", dir.display(), outcome);
    for w in mk.windows(2) {
        if w[0].0 != "start" {
            println!("  {:<13} {:>7.1} s", w[0].0, (w[1].1 - w[0].1).as_secs_f64());
        }
    }
    println!("  {:<13} {:>7.1} s", "total", t0.elapsed().as_secs_f64());
    Ok(())
}

fn load_models(m: &ModelArgs) -> Result<(WhisperTranscriber, WorkerLlm)> {
    parse_lang(&m.lang)?;
    mt_engines::lower_process_priority();
    let threads = mt_engines::default_threads();
    let t = Instant::now();
    let stt = WhisperTranscriber::load(&m.stt_model, threads)?;
    let llm = WorkerLlm::spawn(&worker_path(&m.llm_worker)?, &[
        "--model".into(), m.llm_model.display().to_string(),
        "--ctx".into(), m.ctx.to_string(),
        "--threads".into(), threads.to_string(),
    ])?;
    eprintln!("models loaded in {:.1} s ({threads} threads)", t.elapsed().as_secs_f64());
    Ok((stt, llm))
}

fn main() {
    let cli = Cli::parse();
    let json = match &cli.cmd {
        Cmd::Record { json, .. } => *json,
        Cmd::Finalize { models, .. } | Cmd::Resume { models, .. } => models.json,
    };
    if let Err(e) = run(cli) {
        if json {
            Event::Error { message: format!("{e:#}") }.emit();
        }
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Finalize { dir, models } => {
            let (stt, llm) = load_models(&models)?;
            finalize_one(&dir, &models, &stt, &llm)
        }
        Cmd::Resume { root, models } => {
            let todo = find_unfinished(&root);
            if todo.is_empty() {
                if models.json {
                    Event::NothingToFinish.emit();
                } else {
                    println!("nothing to finish under {}", root.display());
                }
                return Ok(());
            }
            let (stt, llm) = load_models(&models)?;
            for dir in todo {
                if let Err(e) = finalize_one(&dir, &models, &stt, &llm) {
                    if models.json {
                        Event::Error { message: format!("{}: {e:#}", dir.display()) }.emit();
                    }
                    eprintln!("{}: {e:#}", dir.display());
                }
            }
            Ok(())
        }
        #[cfg(windows)]
        Cmd::Record { root, title, live_model, base_model, lang, json } => {
            record::run(&root, &title, &live_model, base_model.as_deref(), parse_lang(&lang)?, json)
        }
        #[cfg(not(windows))]
        Cmd::Record { .. } => bail!("record needs Windows (WASAPI capture)"),
    }
}
