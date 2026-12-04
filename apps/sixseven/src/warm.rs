//! `sixseven warm`: host pipelines made ahead of a run (`known_pipelines`), in
//! processes of their own: a compiler that crashes or hangs costs one pipeline.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sixseven_hle::known_pipelines as known;

/// Pipelines a process makes before another takes its place: the compiler's
/// and the translations' memory goes with it.
const AT_ONCE: usize = 40;
/// A pipeline that takes longer is taken for one the compiler hangs on.
const LONGEST: Duration = Duration::from_secs(180);

/// As the runs count one that takes long.
const SLOW_MS: f64 = 1000.0;

// Older records did not distinguish a built pipeline from a failed attempt.
const DONE_FORMAT: &str = "built";

fn warmed_keys<'a>(journal: &'a str, fingerprint: &str) -> HashSet<&'a str> {
    journal.lines().filter_map(|line| {
        let mut fields = line.split_ascii_whitespace();
        if fields.next()? != DONE_FORMAT || fields.next()? != fingerprint {
            return None;
        }
        let key = fields.next()?;
        (fields.next().is_none() && key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())).then_some(key)
    }).collect()
}

fn record_warmed(out: &mut impl Write, fingerprint: &str, key: &str, built: bool) -> std::io::Result<()> {
    if built {
        out.write_all(format!("{DONE_FORMAT} {fingerprint} {key}\n").as_bytes())?;
    }
    Ok(())
}

fn folder() -> Result<PathBuf> {
    let cfg = sixseven_core::Config::load()?;
    Ok(cfg.cache_subdir("shaders")?.with_file_name("pipelines"))
}

pub fn run(jobs: Option<usize>, limit: Option<usize>, again: bool, used: bool, these: Option<String>) -> Result<()> {
    let dir = folder()?;
    if let Some(these) = these {
        return make(&dir, &these);
    }
    let began = Instant::now();
    sixseven_hle::known_pipelines::use_translations(dir.with_file_name("shaders"));
    let fingerprint = known::fingerprint();
    let done_file = dir.join("warm-done.txt");
    let bad_file = dir.join("warm-bad.txt");
    let keys = known::keys(&dir);
    let listed = std::fs::read_to_string(&done_file).unwrap_or_default();
    let done = warmed_keys(&listed, &fingerprint);
    let bad = std::fs::read_to_string(&bad_file).unwrap_or_default();
    let bad: HashSet<&str> = bad.lines().filter_map(|l| l.split(' ').next()).collect();
    let early = std::fs::read_to_string(dir.join("early-pipelines.txt")).unwrap_or_default();
    let early: HashSet<&str> = early.lines().collect();
    // Those earlier runs drew with first, the others in no order (by key).
    let mut all: Vec<usize> = (0..keys.len())
        .filter(|&n| {
            let key = keys[n].as_str();
            (again || !done.contains(key)) && !bad.contains(key) && (!used || early.contains(key))
        })
        .collect();
    all.sort_by_key(|&n| (!early.contains(keys[n].as_str()), &keys[n]));
    all.truncate(limit.unwrap_or(usize::MAX));
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let jobs = jobs.unwrap_or(cores * 2 / 3).max(1);
    println!(
        "{} pipelines known, {} made before ({fingerprint}), {} bad; {} to make, {jobs} processes",
        keys.len(),
        done.len(),
        bad.len(),
        all.len()
    );
    let chunks: Vec<&[usize]> = all.chunks(AT_ONCE).collect();
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let state = Mutex::new((Vec::<f64>::new(), 0usize, 0usize));
    let done_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&done_file)?);
    // (Read back by the runs: these are made beside the others, not before.)
    let slow_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(dir.join("slow-pipelines.txt"))?);
    let bad_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&bad_file)?);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(chunks.len()) {
            s.spawn(|| {
                while !failed.load(Ordering::Relaxed) {
                    let Some(&chunk) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                    let mut rest = chunk;
                    while !rest.is_empty() && !failed.load(Ordering::Relaxed) {
                        let ended = child(rest, |n, ms, there| {
                            if ms >= SLOW_MS {
                                let _ = writeln!(lock(&slow_out), "\n{} {ms:.0}", keys[n]);
                            }
                            let mut state = lock(&state);
                            state.0.push(ms);
                            state.1 += usize::from(!there);
                            let count = state.0.len();
                            if count.is_multiple_of(1000) {
                                println!("{count} of {}, {:.0} s", all.len(), began.elapsed().as_secs_f64());
                            }
                            drop(state);
                            record_warmed(&mut *lock(&done_out), &fingerprint, &keys[n], there)
                                .context("writing the pipeline warm-up journal")
                        });
                        match ended {
                            Ok(Some((at, why))) => {
                                let n = rest[at];
                                println!("pipeline {n} {}: {why}", keys[n]);
                                let _ = writeln!(lock(&bad_out), "{} {why}", keys[n]);
                                lock(&state).2 += 1;
                                rest = &rest[at + 1..];
                            }
                            Ok(None) => break,
                            Err(error) => {
                                lock(&failure).get_or_insert(error);
                                failed.store(true, Ordering::Relaxed);
                                return;
                            }
                        }
                    }
                }
            });
        }
    });
    if let Some(error) = lock(&failure).take() {
        return Err(error);
    }
    let (mut times, refused, crashed) = state.into_inner().unwrap_or_else(|e| e.into_inner());
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times.get((times.len() as f64 * q) as usize).copied().unwrap_or(0.0);
    println!(
        "{} built in {:.0} s ({refused} remain eligible for retry, {crashed} ended their process); ms per reported attempt: median {:.1}, p90 {:.1}, p99 {:.1}, most {:.0}, sum {:.0} s",
        times.len() - refused,
        began.elapsed().as_secs_f64(),
        at(0.5),
        at(0.9),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        times.iter().sum::<f64>() / 1e3
    );
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Has a process make `these`, returning the batch position only for an
/// observed compiler failure. Other failures leave the batch retryable.
fn child(these: &[usize], each: impl FnMut(usize, f64, bool) -> Result<()>) -> Result<Option<(usize, String)>> {
    use std::os::windows::process::CommandExt;
    const IDLE_PRIORITY_CLASS: u32 = 0x40;
    let list: Vec<String> = these.iter().map(usize::to_string).collect();
    let exe = std::env::current_exe().context("locating the warm-up worker executable")?;
    let mut command = Command::new(exe);
    command.args(["warm", "--these", &list.join(",")]).stderr(Stdio::null()).creation_flags(IDLE_PRIORITY_CLASS);
    run_worker(&mut command, these, each)
}

fn run_worker(command: &mut Command, these: &[usize], mut each: impl FnMut(usize, f64, bool) -> Result<()>) -> Result<Option<(usize, String)>> {
    let mut process = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn()
        .context("starting the pipeline warm-up worker")?;
    let Some(out) = process.stdout.take() else {
        let _ = process.kill();
        let _ = process.wait();
        bail!("pipeline warm-up worker stdout is unavailable");
    };
    let process = Mutex::new(process);
    let (heard, over) = (Mutex::new(Instant::now()), AtomicBool::new(false));
    let hung = AtomicBool::new(false);
    let mut made = 0;
    let mut active = false;
    let reading = std::thread::scope(|s| {
        let watchdog = s.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                std::thread::park_timeout(Duration::from_millis(500));
                if over.load(Ordering::Relaxed) {
                    return;
                }
                if lock(&heard).elapsed() > LONGEST {
                    hung.store(true, Ordering::Relaxed);
                    let _ = lock(&process).kill();
                    return;
                }
            }
        });
        let reading = (|| -> Result<()> {
            for line in BufReader::new(out).lines() {
                let line = line.context("reading pipeline warm-up progress")?;
                let mut words = line.split_ascii_whitespace();
                let Some(kind @ ("at" | "made")) = words.next() else { continue };
                let n = words.next().and_then(|n| n.parse().ok()).context("invalid warm-up pipeline index")?;
                if these.get(made) != Some(&n) || (kind == "at") == active {
                    bail!("unexpected warm-up progress for pipeline {n}");
                }
                active = kind == "at";
                if !active {
                    let ms = words.next().and_then(|ms| ms.parse().ok()).context("invalid warm-up timing")?;
                    let there = match words.next() {
                        Some("0") => false,
                        Some("1") => true,
                        _ => bail!("invalid warm-up pipeline result"),
                    };
                    made += 1;
                    each(n, ms, there)?;
                }
                *lock(&heard) = Instant::now();
            }
            Ok(())
        })();
        over.store(true, Ordering::Relaxed);
        watchdog.thread().unpark();
        if reading.is_err() {
            let _ = lock(&process).kill();
        }
        reading
    });
    let status = lock(&process).wait().context("waiting for the pipeline warm-up worker");
    reading?;
    let status = status?;
    if status.success() && made == these.len() {
        return Ok(None);
    }
    let why = if hung.load(Ordering::Relaxed) {
        format!("hung for {} s", LONGEST.as_secs())
    } else {
        status.to_string()
    };
    const STATUS_ACCESS_VIOLATION: u32 = 0xc000_0005;
    const STATUS_STACK_OVERFLOW: u32 = 0xc000_00fd;
    const STATUS_HEAP_CORRUPTION: u32 = 0xc000_0374;
    let compiler_fault = status.code().is_some_and(|code| {
        matches!(code as u32, STATUS_ACCESS_VIOLATION | STATUS_HEAP_CORRUPTION | STATUS_STACK_OVERFLOW)
    });
    if active && (hung.load(Ordering::Relaxed) || compiler_fault) {
        return Ok(Some((made, why)));
    }
    bail!("pipeline warm-up worker stopped after {made}/{} reports ({why})", these.len());
}

/// What such a process does.
fn make(dir: &Path, these: &str) -> Result<()> {
    let these: Vec<usize> = these.split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    let cfg = sixseven_core::Config::load()?;
    sixseven_hle::known_pipelines::use_translations(cfg.cache_subdir("shaders")?);
    let mut out = std::io::stdout();
    known::make(dir, &these, |n, came| {
        let told = match came {
            None => writeln!(out, "at {n}"),
            Some((ms, there)) => writeln!(out, "made {n} {ms:.2} {}", u8::from(there)),
        };
        if told.and_then(|()| out.flush()).is_err() {
            // Whoever asked is gone.
            std::process::exit(1);
        }
    });
    // Without what a run's end does (nothing to save, the host's threads).
    let _ = out.flush();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    fn worker(script: &str) -> Command {
        let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let mut command = Command::new(cmd);
        command.args(["/d", "/c"]).raw_arg(script);
        command
    }

    #[test]
    fn worker_setup_and_incomplete_batches_fail() {
        let mut missing = Command::new(std::env::current_exe().unwrap().join("missing-worker.exe"));
        let ignore = |_, _, _| panic!("unexpected pipeline report");
        let error = run_worker(&mut missing, &[5], ignore).unwrap_err();
        assert!(error.to_string().contains("starting the pipeline warm-up worker"));

        for script in ["exit /b 0", "exit /b 1", "echo at 5&exit /b 1"] {
            assert!(run_worker(&mut worker(script), &[5], ignore).is_err(), "{script}");
        }
    }

    #[test]
    fn worker_checkpoints_completed_pipelines_before_a_compiler_fault() {
        let mut reports = Vec::new();
        let ended = run_worker(
            &mut worker("echo at 5&echo made 5 8.00 1&echo at 7&exit /b -1073741819"),
            &[5, 7, 9],
            |n, ms, there| { reports.push((n, ms, there)); Ok(()) },
        ).unwrap();
        assert_eq!(reports, [(5, 8.0, true)]);
        assert_eq!(ended.unwrap().0, 1);
    }

    #[test]
    fn worker_accepts_complete_reports_and_rejects_wrong_indices() {
        let mut reports = Vec::new();
        let ended = run_worker(&mut worker("echo at 5&echo made 5 8.00 1"), &[5], |n, _, _| { reports.push(n); Ok(()) }).unwrap();
        assert!(ended.is_none());
        assert_eq!(reports, [5]);
        assert!(run_worker(&mut worker("echo at 7"), &[5], |_, _, _| panic!("unexpected report")).is_err());
    }

    #[test]
    fn only_successful_warm_up_reports_are_checkpointed() {
        let good = "a".repeat(32);
        let refused = "b".repeat(32);
        let mut journal = format!("current {refused}\nbuilt other {refused}\nbuilt current short\n").into_bytes();
        let ended = run_worker(
            &mut worker("echo at 5&echo made 5 8.00 0&echo at 7&echo made 7 2.00 1"),
            &[5, 7],
            |n, _, built| record_warmed(&mut journal, "current", if n == 5 { &refused } else { &good }, built).map_err(Into::into),
        ).unwrap();
        assert!(ended.is_none());
        assert_eq!(warmed_keys(std::str::from_utf8(&journal).unwrap(), "current"), HashSet::from([good.as_str()]));
    }
}
