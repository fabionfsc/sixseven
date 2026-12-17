use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::HRESULT;

use super::Host;

pub(super) struct FrameCsv {
    frames: BufWriter<File>,
    memory: BufWriter<File>,
    started: Instant,
    previous: Instant,
    last_sample: Option<Instant>,
    last_cpu: Option<u64>,
    logical_cpus: usize,
    drawn: u64,
    metadata: String,
}

impl FrameCsv {
    pub(super) fn open(host: &Host) -> Option<Self> {
        let path = larp_core::config::env_path("LARP_BENCH_CSV")?;
        match Self::create(host, &path) {
            Ok(csv) => Some(csv),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not start performance capture");
                None
            }
        }
    }

    fn create(host: &Host, path: &Path) -> io::Result<Self> {
        let stem = path
            .file_stem()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "capture path has no filename"))?;
        let mut companion = stem.to_owned();
        companion.push("-memory.csv");
        let open = |path: &Path| OpenOptions::new().write(true).create_new(true).open(path).map(BufWriter::new);
        let mut frames = open(path)?;
        let mut memory = open(&path.with_file_name(companion))?;
        writeln!(frames, "elapsed_ms,frame_ms,runtime_frame,utc_unix_ms,draws,present_outcome,present_hresult,cpu_model,gpu_model,gpu_dedicated_mib,ram_gib,windows_build,fsr_prepare_failures_total,fsr_generated_total")?;
        writeln!(memory, "elapsed_ms,runtime_frame,utc_unix_ms,physical_available_bytes,process_working_set_bytes,process_private_commit_bytes,system_commit_used_bytes,system_commit_limit_bytes,commit_available_bytes,dxgi_local_budget_bytes,dxgi_local_used_bytes,dxgi_shared_budget_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,process_cpu_pct,process_cpu_interval_ms")?;
        frames.flush()?;
        memory.flush()?;
        let identity = host.adapter.as_ref().and_then(|a| {
            // SAFETY: a live adapter and a synchronous query.
            unsafe { a.GetDesc1() }.ok()
        });
        let gpu = identity.as_ref().map_or_else(String::new, |desc| {
            let end = desc.Description.iter().position(|&ch| ch == 0).unwrap_or(desc.Description.len());
            String::from_utf16_lossy(&desc.Description[..end])
        });
        let metadata = [
            csv_text(&std::env::var("LARP_BENCH_CPU_MODEL").unwrap_or_default()),
            csv_text(&gpu),
            field(identity.map(|desc| desc.DedicatedVideoMemory >> 20)),
            csv_text(&std::env::var("LARP_BENCH_RAM_GIB").unwrap_or_default()),
            csv_text(&std::env::var("LARP_BENCH_WINDOWS_BUILD").unwrap_or_default()),
        ]
        .join(",");
        let now = Instant::now();
        Ok(Self {
            frames,
            memory,
            started: now,
            previous: now,
            last_sample: None,
            last_cpu: None,
            logical_cpus: std::thread::available_parallelism().map_or(1, usize::from),
            drawn: crate::draw::drawn(),
            metadata,
        })
    }

    pub(super) fn flush_pending(&mut self) -> io::Result<()> {
        flush_pair(&mut self.frames, &mut self.memory)
    }

    pub(super) fn record(&mut self, host: &Host, frame: u64, result: Option<HRESULT>) -> io::Result<()> {
        let now = Instant::now();
        let elapsed = (now - self.started).as_secs_f64() * 1000.0;
        let duration = (now - std::mem::replace(&mut self.previous, now)).as_secs_f64() * 1000.0;
        let utc = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let drawn = crate::draw::drawn();
        let draws = drawn.saturating_sub(std::mem::replace(&mut self.drawn, drawn));
        let outcome = match result.map(|r| r.0) {
            Some(0) => "accepted",
            Some(0x087a_0001) => "occluded", // DXGI_STATUS_OCCLUDED
            Some(code) if code < 0 => "failed",
            Some(_) => "other_status",
            None => "", // The frame-generation presenter schedules its own presents.
        };
        let hresult = result.map_or_else(String::new, |r| format!("{:#010x}", r.0 as u32));
        let (fsr_failures, fsr_generated) = crate::fsrfg::diagnostics();
        writeln!(self.frames, "{elapsed:.3},{duration:.3},{frame},{utc},{draws},{outcome},{hresult},{},{fsr_failures},{fsr_generated}", self.metadata)?;
        if self.last_sample.is_none_or(|last| now - last >= Duration::from_secs(1)) {
            let cpu = process_cpu_time();
            let interval = self.last_sample.replace(now).map(|last| (now - last).as_secs_f64());
            let percent = cpu.zip(std::mem::replace(&mut self.last_cpu, cpu)).zip(interval)
                .map(|((current, previous), seconds)| 100.0 * current.saturating_sub(previous) as f64 / (10_000_000.0 * seconds * self.logical_cpus as f64))
                .filter(|percent| (0.0..=100.0).contains(percent));
            let [local_budget, local_used, shared_budget, shared_used] = host.video_memory().map_or([None; 4], |sample| sample.map(Some));
            let (working, private) = process_memory().map_or((None, None), |(working, private)| (Some(working), Some(private)));
            let (commit, limit, available) = super::system_commit().map_or((None, None, None), |(commit, limit)| (Some(commit), Some(limit), Some(limit.saturating_sub(commit))));
            let values = [
                field(super::available_physical_ram()), field(working), field(private),
                field(commit), field(limit), field(available),
                field(local_budget), field(local_used), field(shared_budget), field(shared_used), field(crate::cardmem::last_figures().map(|sample| sample.budget)),
                percent.map_or_else(String::new, |value| format!("{value:.3}")),
                interval.map_or_else(String::new, |value| format!("{:.3}", value * 1000.0)),
            ];
            writeln!(self.memory, "{elapsed:.3},{frame},{utc},{}", values.join(","))?;
            self.flush_pending()?;
        } else if result.is_some_and(|hr| hr.is_err()) {
            // A failed Present can lead directly to process termination.
            self.flush_pending()?;
        }
        Ok(())
    }
}

fn csv_text(value: &str) -> String {
    format!("\"{}\"", value.replace(['\r', '\n'], " ").replace('"', "\"\""))
}

fn field(value: Option<impl ToString>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

fn process_memory() -> Option<(usize, usize)> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX { cb: size, ..Default::default() };
    // SAFETY: our own process and a writable structure of the supplied size.
    (unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size) } != 0)
        .then_some((counters.WorkingSetSize, counters.PrivateUsage))
}

fn process_cpu_time() -> Option<u64> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let [mut created, mut exited, mut kernel, mut user] = [Default::default(); 4];
    // SAFETY: our own process and four non-overlapping writable FILETIMEs.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) };
    let ticks = |time: windows_sys::Win32::Foundation::FILETIME| {
        u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
    };
    (ok != 0).then(|| ticks(kernel).saturating_add(ticks(user)))
}

// Always attempt both writers, even if the first disk write fails.
fn flush_pair(frames: &mut impl Write, memory: &mut impl Write) -> io::Result<()> {
    frames.flush().and(memory.flush())
}

#[test]
fn fatal_capture_flush_preserves_pending_frames_and_attempts_both_files() {
    let mut frames = BufWriter::new(Vec::new());
    let mut memory = BufWriter::new(Vec::new());
    frames.write_all(b"last frame\n").unwrap();
    memory.write_all(b"sample\n").unwrap();
    flush_pair(&mut frames, &mut memory).unwrap();
    assert_eq!(frames.get_ref(), b"last frame\n");
    assert_eq!(memory.get_ref(), b"sample\n");

    struct Failed;
    impl Write for Failed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> { unreachable!() }
        fn flush(&mut self) -> io::Result<()> { Err(io::Error::other("failed")) }
    }
    memory.write_all(b"tail\n").unwrap();
    assert!(flush_pair(&mut Failed, &mut memory).is_err());
    assert_eq!(memory.get_ref(), b"sample\ntail\n");
}
