use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, ensure};

const MIB: f64 = (1 << 20) as f64;
// Subtracting two rounded CSV times can place an interval one microsecond early.
const START_ROUNDING_MS: f64 = 0.001_001;

struct Csv<'a> {
    headers: Vec<&'a str>,
    rows: Vec<Vec<&'a str>>,
}

impl<'a> Csv<'a> {
    fn parse(text: &'a str) -> Result<Self> {
        let mut lines = text.lines().peekable();
        let headers: Vec<_> = lines
            .next()
            .context("missing CSV header")?
            .trim_start_matches('\u{feff}')
            .split(',')
            .collect();
        let mut rows = Vec::new();
        let mut line_number = 1;
        while let Some(line) = lines.next() {
            line_number += 1;
            let row: Vec<_> = line.split(',').collect();
            if row.len() < headers.len() && lines.peek().is_none() && !text.ends_with('\n') {
                eprintln!("Ignoring an incomplete final CSV row on line {line_number}.");
                break;
            }
            ensure!(
                row.len() == headers.len(),
                "wrong number of fields on line {line_number}"
            );
            rows.push(row);
        }
        Ok(Self { headers, rows })
    }

    fn column(&self, name: &str) -> Result<usize> {
        self.headers
            .iter()
            .position(|header| *header == name)
            .with_context(|| format!("missing CSV column {name}"))
    }
}

#[derive(Clone, Copy)]
struct Frame {
    elapsed_ms: f64,
    frame_ms: f64,
    present: Option<PresentOutcome>,
    draws: Option<u64>,
    skipped_work: [Option<u64>; SKIPPED_WORK_COLUMNS.len()],
    urgent_sweeps: Option<u64>,
    shared_texture_retired_bytes: Option<u64>,
    sweep_us: Option<u64>,
    sweep_settle_us: Option<u64>,
    allocation_reclaim_us: Option<u64>,
    fence_wait_us: Option<u64>,
    fence_wait_by_operation: [Option<u64>; FENCE_WAIT_COLUMNS.len()],
    allocation_oom: [Option<u64>; ALLOCATION_OOM_COLUMNS.len()],
    reclaimed_bytes: [Option<u64>; RECLAIM_BYTES_COLUMNS.len()],
    texture_activity: [Option<u64>; TEXTURE_ACTIVITY_COLUMNS.len()],
}

#[derive(Clone, Copy)]
enum PresentOutcome {
    Accepted,
    Held,
    Occluded,
    Failed,
    OtherStatus,
}

const PRESENT_OUTCOME_LABELS: [&str; 5] = [
    "Accepted DXGI presents",
    "Held presents",
    "Occluded presents",
    "Failed presents",
    "Other DXGI status",
];

impl PresentOutcome {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "accepted" => Ok(Self::Accepted),
            "held" => Ok(Self::Held),
            "occluded" => Ok(Self::Occluded),
            "failed" => Ok(Self::Failed),
            "other_status" => Ok(Self::OtherStatus),
            _ => anyhow::bail!("invalid present outcome {value:?}"),
        }
    }
}

const FENCE_WAIT_COLUMNS: [(&str, &str); 9] = [
    ("fence_mapping_us", "Fence wait: mapping queue (ms)"),
    ("fence_relay_landing_us", "Fence wait: relay landing (ms)"),
    ("fence_relay_copy_readback_us", "Fence wait: relay copy readback (ms)"),
    ("fence_relay_direct_readback_us", "Fence wait: relay direct readback (ms)"),
    ("fence_shader_readback_us", "Fence wait: shader readback (ms)"),
    ("fence_settle_submissions_us", "Fence wait: settle submissions (ms)"),
    ("fence_synchronous_submission_us", "Fence wait: synchronous submission (ms)"),
    ("fence_texture_upload_us", "Fence wait: texture upload (ms)"),
    ("fence_replay_us", "Fence wait: replay (ms)"),
];

const RECLAIM_BYTES_COLUMNS: [(&str, &str); 8] = [
    ("sweep_idle_pool_bytes", "Idle pool released by sweeps (MiB)"),
    ("oom_idle_pool_bytes", "Idle pool released on OOM (MiB)"),
    ("sweep_copy_pool_bytes", "Copy pool released by sweeps (MiB)"),
    ("oom_copy_pool_bytes", "Copy pool released on OOM (MiB)"),
    ("local_texture_sweep_target_bytes", "Local-budget texture sweep target (MiB)"),
    ("local_texture_sweep_retired_bytes", "Local-budget textures retired (MiB)"),
    ("shared_texture_sweep_target_bytes", "Shared texture sweep target (MiB)"),
    ("shared_texture_sweep_retired_bytes", "Shared sweep textures retired (MiB)"),
];

const TEXTURE_ACTIVITY_COLUMNS: [(&str, &str); 16] = [
    ("texture_refresh_deferred", "Texture refreshes deferred"),
    ("texture_refresh_short", "Texture fills with short reads"),
    ("local_texture_heaps_created", "Local texture heaps created"),
    ("sampled_texture_commits", "Committed sampled textures"),
    ("local_texture_sweep_candidates", "Local-budget texture sweep candidates"),
    ("local_texture_sweep_visited", "Local-budget texture sweep visits"),
    ("shared_texture_sweep_visited", "Shared texture sweep visits"),
    ("texture_staging_hits", "Staging hits"),
    ("texture_staging_misses", "Staging misses"),
    ("texture_staging_pooled", "Staging pooled misses"),
    ("texture_staging_dedicated", "Staging dedicated misses"),
    ("texture_staging_wait_ns", "Staging lock wait (ms)"),
    ("texture_staging_hit_hold_ns", "Staging hit lock hold (ms)"),
    ("texture_staging_pooled_hold_ns", "Staging pooled lock hold (ms)"),
    ("texture_staging_dedicated_hold_ns", "Staging dedicated lock hold (ms)"),
    ("texture_staging_unbacked_hold_ns", "Staging other miss lock hold (ms)"),
];

const SKIPPED_WORK_COLUMNS: [(&str, &str); 3] = [
    ("dropped_commands", "Dropped commands"),
    ("dropped_indirect", "Dropped indirect executions"),
    ("omitted_pipeline_requests", "Omitted pipeline requests"),
];

const ALLOCATION_OOM_COLUMNS: [(&str, &str); 5] = [
    ("allocation_oom_no_retry", "Allocation OOMs without retry"),
    (
        "allocation_oom_recovered",
        "Allocation OOM retries recovered",
    ),
    (
        "allocation_oom_retry_failed",
        "Allocation OOM retries failed",
    ),
    (
        "allocation_oom_concurrent_recovered",
        "Concurrent reclaim recovered",
    ),
    (
        "allocation_oom_concurrent_failed",
        "Concurrent reclaim retry failed",
    ),
];

impl Frame {
    fn start_ms(self) -> f64 {
        (self.elapsed_ms - self.frame_ms).max(0.0)
    }
}

fn milliseconds(value: &str) -> Result<f64> {
    let number: f64 = value.parse()?;
    ensure!(
        number.is_finite() && number >= 0.0,
        "invalid milliseconds {value:?}"
    );
    Ok(number)
}

fn read_frames(path: &Path) -> Result<Vec<Frame>> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse_frames(&text, path)
}

fn parse_frames(text: &str, path: &Path) -> Result<Vec<Frame>> {
    let csv = Csv::parse(text).with_context(|| format!("parsing {}", path.display()))?;
    let elapsed = csv.column("elapsed_ms")?;
    let duration = csv.column("frame_ms")?;
    let present = csv.column("present_outcome").ok();
    let draws = csv.column("draws").ok();
    let skipped_columns = SKIPPED_WORK_COLUMNS.map(|(name, _)| csv.column(name).ok());
    let urgent = csv.column("urgent_memory_sweeps").ok();
    let retired = csv.column("shared_texture_retired_bytes").ok();
    let sweep = csv.column("memory_sweep_us").ok();
    let sweep_settle = csv.column("memory_sweep_settle_us").ok();
    let allocation_reclaim = csv.column("allocation_reclaim_us").ok();
    let fence_wait = csv.column("checked_fence_wait_us").ok();
    let fence_columns = FENCE_WAIT_COLUMNS.map(|(name, _)| csv.column(name).ok());
    let allocation_oom_columns = ALLOCATION_OOM_COLUMNS.map(|(name, _)| csv.column(name).ok());
    let reclaim_bytes_columns = RECLAIM_BYTES_COLUMNS.map(|(name, _)| csv.column(name).ok());
    let texture_columns = TEXTURE_ACTIVITY_COLUMNS.map(|(name, _)| csv.column(name).ok());
    let mut frames = Vec::new();
    for (index, row) in csv.rows.iter().enumerate() {
        let parse = || -> Result<_> {
            let mut fence_wait_by_operation = [None; FENCE_WAIT_COLUMNS.len()];
            for (value, column) in fence_wait_by_operation.iter_mut().zip(fence_columns) {
                *value = column.map(|column| row[column].parse()).transpose()?;
            }
            let mut allocation_oom = [None; ALLOCATION_OOM_COLUMNS.len()];
            for (value, column) in allocation_oom.iter_mut().zip(allocation_oom_columns) {
                *value = column.map(|column| row[column].parse()).transpose()?;
            }
            let mut reclaimed_bytes = [None; RECLAIM_BYTES_COLUMNS.len()];
            for (value, column) in reclaimed_bytes.iter_mut().zip(reclaim_bytes_columns) {
                *value = column.map(|column| row[column].parse()).transpose()?;
            }
            let mut texture_activity = [None; TEXTURE_ACTIVITY_COLUMNS.len()];
            for (value, column) in texture_activity.iter_mut().zip(texture_columns) {
                *value = column.map(|column| row[column].parse()).transpose()?;
            }
            let mut skipped_work = [None; SKIPPED_WORK_COLUMNS.len()];
            for (value, column) in skipped_work.iter_mut().zip(skipped_columns) {
                *value = column.map(|column| row[column].parse()).transpose()?;
            }
            Ok(Frame {
                elapsed_ms: milliseconds(row[elapsed])?,
                frame_ms: milliseconds(row[duration])?,
                present: present.filter(|&column| !row[column].is_empty()).map(|column| PresentOutcome::parse(row[column])).transpose()?,
                draws: draws.map(|column| row[column].parse()).transpose()?,
                skipped_work,
                urgent_sweeps: urgent
                    .map(|column| row[column].parse::<u64>())
                    .transpose()?,
                shared_texture_retired_bytes: retired
                    .map(|column| row[column].parse::<u64>())
                    .transpose()?,
                sweep_us: sweep.map(|column| row[column].parse()).transpose()?,
                sweep_settle_us: sweep_settle.map(|column| row[column].parse()).transpose()?,
                allocation_reclaim_us: allocation_reclaim.map(|column| row[column].parse()).transpose()?,
                fence_wait_us: fence_wait.map(|column| row[column].parse()).transpose()?,
                fence_wait_by_operation,
                allocation_oom,
                reclaimed_bytes,
                texture_activity,
            })
        };
        let next =
            parse().with_context(|| format!("parsing {} line {}", path.display(), index + 2))?;
        ensure!(
            frames
                .last()
                .is_none_or(|frame: &Frame| frame.elapsed_ms <= next.elapsed_ms),
            "capture timestamps go backwards in {}",
            path.display()
        );
        frames.push(next);
    }
    ensure!(!frames.is_empty(), "no frames in {}", path.display());
    Ok(frames)
}

#[derive(Default)]
struct Memory {
    samples: u64,
    pressured: u64,
    has_pressure: bool,
    critical: u64,
    has_critical: bool,
    local_budget: BudgetSamples,
    shared_budget: BudgetSamples,
    min_ram: Option<u64>,
    min_commit: Option<u64>,
    peak_system_commit: Option<u64>,
    min_system_commit_limit: Option<u64>,
    min_system_commit_headroom: Option<u64>,
    peak_working_set: Option<u64>,
    cpu: CpuSamples,
    peak_private: Option<u64>,
    min_dxgi_local_budget: Option<u64>,
    min_effective_local_budget: Option<u64>,
    min_dxgi_shared_budget: Option<u64>,
    peak_local: Option<u64>,
    peak_shared: Option<u64>,
    private_change: MemoryChange,
    local_change: MemoryChange,
    shared_change: MemoryChange,
    peak_pools: [Option<u64>; 6],
    peak_tile_heap: Option<u64>,
    peak_mapped_tiles: Option<u64>,
    peak_cached_alias_buffers: Option<u64>,
    peak_attached_snapshots: Option<u64>,
    peak_texture_backing: Option<u64>,
    peak_texture_resting: Option<u64>,
    peak_texture_free: Option<(u64, u64)>,
    streaming_peaks: [Option<u64>; STREAMING_PEAKS.len()],
    command_list_creations: [MemoryChange; LIST_CREATIONS.len()],
}

const STREAMING_PEAKS: [(&str, &str, bool); 9] = [
    ("shared_texture_pool_backing_bytes", "Peak shared texture heap backing (MiB)", true),
    ("shared_texture_live_payload_bytes", "Peak live shared texture payload (MiB)", true),
    ("live_list_scratch_bytes", "Peak live list scratch (MiB)", true),
    ("live_list_upload_bytes", "Peak live list uploads (MiB)", true),
    ("live_host_command_lists", "Peak live host lists", false),
    ("in_flight_host_list_references", "Peak in-flight host list references", false),
    ("landed_host_lists", "Peak completed host lists awaiting recycling", false),
    ("idle_host_lists", "Peak idle host lists", false),
    ("texture_slots_due", "Peak texture slots due", false),
];

const LIST_CREATIONS: [(&str, &str); 2] = [
    ("host_list_creations_total", "Host list creation attempts"),
    ("prelude_creations_total", "Prelude creation attempts"),
];

#[derive(Default)]
struct CpuSamples {
    weighted: f64,
    covered_ms: f64,
    peak: Option<f64>,
}

impl CpuSamples {
    fn record(&mut self, percent: f64, interval_ms: f64) {
        self.weighted += percent * interval_ms;
        self.covered_ms += interval_ms;
        self.peak = Some(self.peak.map_or(percent, |peak| peak.max(percent)));
    }

    fn mean(&self) -> Option<f64> {
        (self.covered_ms > 0.0).then(|| self.weighted / self.covered_ms)
    }
}

#[derive(Default)]
struct MemoryChange {
    first: Option<(f64, u64)>,
    last: Option<(f64, u64)>,
}

impl MemoryChange {
    fn sample(&mut self, time: f64, bytes: Option<u64>) {
        let Some(bytes) = bytes else { return };
        if self.first.is_none_or(|(first, _)| time < first) {
            self.first = Some((time, bytes));
        }
        if self.last.is_none_or(|(last, _)| time >= last) {
            self.last = Some((time, bytes));
        }
    }

    fn delta(&self) -> Option<i128> {
        let (start, first) = self.first?;
        let (end, last) = self.last?;
        (start < end).then_some(i128::from(last) - i128::from(first))
    }
}

#[derive(Default)]
struct BudgetSamples {
    above_budget: u64,
    count: u64,
}

impl BudgetSamples {
    fn record(&mut self, used: Option<u64>, limit: Option<u64>) {
        if let (Some(used), Some(limit)) = (used, limit) {
            self.count += 1;
            self.above_budget += u64::from(used > limit);
        }
    }
}

fn read_memory(path: &Path, start: f64, end: f64) -> Result<Option<Memory>> {
    let mut name = path
        .file_stem()
        .unwrap_or_else(|| OsStr::new(""))
        .to_os_string();
    name.push("-memory.csv");
    let path = path.with_file_name(name);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    parse_memory(&text, start, end)
        .map(Some)
        .with_context(|| format!("parsing {}", path.display()))
}

fn parse_memory(text: &str, start: f64, end: f64) -> Result<Memory> {
    let csv = Csv::parse(text)?;
    let elapsed = csv.column("elapsed_ms")?;
    let physical = csv.column("physical_available_bytes")?;
    let commit = csv.column("commit_available_bytes")?;
    let system_commit = csv.column("system_commit_used_bytes").ok();
    let system_commit_limit = csv.column("system_commit_limit_bytes").ok();
    let private = csv.column("process_private_commit_bytes")?;
    let working_set = csv.column("process_working_set_bytes").ok();
    let cpu = csv.column("process_cpu_pct").ok().zip(csv.column("process_cpu_interval_ms").ok());
    let local = csv.column("dxgi_local_used_bytes")?;
    let shared = csv.column("dxgi_shared_used_bytes")?;
    let local_budget = csv.column("effective_local_budget_bytes")?;
    let dxgi_local_budget = csv.column("dxgi_local_budget_bytes").ok();
    let shared_budget = csv.column("dxgi_shared_budget_bytes").ok();
    let tile_heap = csv.column("tile_heap_bytes").ok();
    let mapped_tiles = csv.column("mapped_tile_bytes").ok();
    let alias_buffers = csv.column("cached_alias_buffer_bytes").ok();
    let attached_snapshots = csv.column("attached_snapshot_bytes").ok();
    let texture_backing = csv.column("texture_pool_backing_bytes").ok();
    let texture_resting = csv.column("texture_pool_resting_bytes").ok();
    let texture_free = csv.column("texture_pool_free_bytes").ok();
    let texture_largest = csv.column("texture_pool_largest_free_bytes").ok();
    let streaming = STREAMING_PEAKS.map(|(name, _, _)| csv.column(name).ok());
    let list_creations = LIST_CREATIONS.map(|(name, _)| csv.column(name).ok());
    let pools = [
        "texture_staging_bytes",
        "idle_snapshots_bytes",
        "idle_list_uploads_bytes",
        "idle_scratch_bytes",
        "idle_ahead_shared_bytes",
        "idle_ahead_card_bytes",
    ]
    .map(|name| csv.column(name).ok());
    let pressure = csv.column("pressure").ok();
    let critical = csv.column("critical").ok();
    let mut out = Memory { has_pressure: pressure.is_some(), has_critical: critical.is_some(), ..Memory::default() };
    for row in csv.rows {
        let time = milliseconds(row[elapsed])?;
        if !(start..=end).contains(&time) {
            continue;
        }
        if let Some((percent, interval)) = cpu
            && !row[percent].is_empty()
            && !row[interval].is_empty()
        {
            let percent: f64 = row[percent].parse().context("invalid process CPU percentage")?;
            ensure!((0.0..=100.0).contains(&percent), "invalid process CPU percentage {percent}");
            let interval_ms = milliseconds(row[interval])?;
            if interval_ms > 0.0 && time - interval_ms + START_ROUNDING_MS >= start {
                out.cpu.record(percent, interval_ms);
            }
        }
        let bytes = |column: usize| -> Result<Option<u64>> {
            let value = row[column];
            if value.is_empty() {
                Ok(None)
            } else {
                Ok(Some(value.parse()?))
            }
        };
        let flag = |column: usize| -> Result<u64> {
            match row[column] {
                "0" => Ok(0),
                "1" => Ok(1),
                other => anyhow::bail!("invalid pressure flag {other:?}"),
            }
        };
        let min = |old: Option<u64>, next| old.into_iter().chain(next).min();
        let max = |old: Option<u64>, next| old.into_iter().chain(next).max();
        let local_used = bytes(local)?;
        let shared_used = bytes(shared)?;
        let effective_local_limit = bytes(local_budget)?;
        out.samples += 1;
        out.pressured += pressure.map(flag).transpose()?.unwrap_or_default();
        out.critical += critical.map(flag).transpose()?.unwrap_or_default();
        out.min_ram = min(out.min_ram, bytes(physical)?);
        out.min_commit = min(out.min_commit, bytes(commit)?);
        let system_used = system_commit.map(bytes).transpose()?.flatten();
        let system_limit = system_commit_limit.map(bytes).transpose()?.flatten();
        out.peak_system_commit = max(out.peak_system_commit, system_used);
        out.min_system_commit_limit = min(out.min_system_commit_limit, system_limit);
        if let (Some(used), Some(limit)) = (system_used, system_limit) {
            out.min_system_commit_headroom =
                min(out.min_system_commit_headroom, Some(limit.saturating_sub(used)));
        }
        if let Some(column) = working_set {
            out.peak_working_set = max(out.peak_working_set, bytes(column)?);
        }
        if let Some(column) = dxgi_local_budget {
            out.min_dxgi_local_budget = min(out.min_dxgi_local_budget, bytes(column)?);
        }
        out.min_effective_local_budget = min(out.min_effective_local_budget, effective_local_limit);
        let private = bytes(private)?;
        out.peak_private = max(out.peak_private, private);
        out.peak_local = max(out.peak_local, local_used);
        out.peak_shared = max(out.peak_shared, shared_used);
        out.private_change.sample(time, private);
        out.local_change.sample(time, local_used);
        out.shared_change.sample(time, shared_used);
        out.peak_tile_heap = max(out.peak_tile_heap, tile_heap.map(bytes).transpose()?.flatten());
        out.peak_mapped_tiles = max(out.peak_mapped_tiles, mapped_tiles.map(bytes).transpose()?.flatten());
        out.peak_cached_alias_buffers =
            max(out.peak_cached_alias_buffers, alias_buffers.map(bytes).transpose()?.flatten());
        out.peak_attached_snapshots = max(
            out.peak_attached_snapshots,
            attached_snapshots.map(bytes).transpose()?.flatten(),
        );
        out.peak_texture_backing = max(out.peak_texture_backing, texture_backing.map(bytes).transpose()?.flatten());
        out.peak_texture_resting = max(out.peak_texture_resting, texture_resting.map(bytes).transpose()?.flatten());
        let free = texture_free.map(bytes).transpose()?.flatten();
        let largest = texture_largest.map(bytes).transpose()?.flatten();
        if let Some((free, largest)) = free.zip(largest)
            && out.peak_texture_free.is_none_or(|(peak, previous)| free > peak || (free == peak && largest < previous))
        {
            out.peak_texture_free = Some((free, largest));
        }
        for (peak, column) in out.peak_pools.iter_mut().zip(pools) {
            if let Some(column) = column {
                *peak = max(*peak, bytes(column)?);
            }
        }
        for (peak, column) in out.streaming_peaks.iter_mut().zip(streaming) {
            if let Some(column) = column {
                *peak = max(*peak, bytes(column)?);
            }
        }
        for (creations, column) in out.command_list_creations.iter_mut().zip(list_creations) {
            if let Some(column) = column {
                creations.sample(time, bytes(column)?);
            }
        }
        out.local_budget.record(local_used, effective_local_limit);
        if let Some(column) = shared_budget {
            let limit = bytes(column)?;
            // A zero budget and usage on a UMA adapter indicate no non-local segment.
            if (shared_used, limit) != (Some(0), Some(0)) {
                out.min_dxgi_shared_budget = min(out.min_dxgi_shared_budget, limit);
                out.shared_budget.record(shared_used, limit);
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TimeSamples {
    total_us: u64,
    peak_us: u64,
}

impl TimeSamples {
    fn record(samples: &mut Option<Self>, duration: Option<u64>) {
        if let Some(us) = duration {
            let samples = samples.get_or_insert_with(Self::default);
            samples.total_us = samples.total_us.saturating_add(us);
            samples.peak_us = samples.peak_us.max(us);
        }
    }
}

struct Timing {
    count: usize,
    present: Option<PresentTiming>,
    draws: Option<u64>,
    skipped_work: [Option<u64>; SKIPPED_WORK_COLUMNS.len()],
    average_fps: Option<f64>,
    low_1: FpsLow,
    low_point_1: FpsLow,
    p50: f64,
    p95: f64,
    p99: f64,
    p999: f64,
    slow_50_pct: f64,
    slow_100_pct: f64,
    urgent_sweeps: Option<u64>,
    max_frame_with_sweep_ms: Option<f64>,
    shared_texture_retired_bytes: Option<u64>,
    sweep: Option<TimeSamples>,
    sweep_settle: Option<TimeSamples>,
    allocation_reclaim: Option<TimeSamples>,
    fence_wait: Option<TimeSamples>,
    fence_wait_by_operation: [Option<u64>; FENCE_WAIT_COLUMNS.len()],
    allocation_oom: [Option<u64>; ALLOCATION_OOM_COLUMNS.len()],
    reclaimed_bytes: [Option<u64>; RECLAIM_BYTES_COLUMNS.len()],
    texture_activity: [Option<u64>; TEXTURE_ACTIVITY_COLUMNS.len()],
}

#[derive(Default)]
struct PresentTiming {
    counts: [u64; PRESENT_OUTCOME_LABELS.len()],
    accepted_per_second: Option<f64>,
    longest_gap_ms: Option<f64>,
    observed_frame_ms: f64,
    occluded_frame_ms: f64,
    occluded_frame_time_pct: Option<f64>,
    last_frame_end_ms: Option<f64>,
    run_without_accept_ms: f64,
    longest_run_without_accept_ms: f64,
}

impl PresentTiming {
    fn occluded_pct(&self) -> Option<f64> {
        let attempts = self.counts.iter().sum::<u64>() - self.counts[PresentOutcome::Held as usize];
        (attempts != 0).then(|| self.counts[PresentOutcome::Occluded as usize] as f64 * 100.0 / attempts as f64)
    }

    fn record(&mut self, frame: &Frame, outcome: PresentOutcome) -> bool {
        self.observed_frame_ms += frame.frame_ms;
        self.counts[outcome as usize] += 1;
        if matches!(outcome, PresentOutcome::Occluded) {
            self.occluded_frame_ms += frame.frame_ms;
        }
        let gap = self.last_frame_end_ms.is_some_and(|end| frame.start_ms() - end > START_ROUNDING_MS);
        self.last_frame_end_ms = Some(frame.elapsed_ms);
        let accepted = matches!(outcome, PresentOutcome::Accepted);
        if gap || accepted {
            self.run_without_accept_ms = 0.0;
        }
        if !accepted {
            self.run_without_accept_ms += frame.frame_ms;
            self.longest_run_without_accept_ms = self.longest_run_without_accept_ms.max(self.run_without_accept_ms);
        }
        gap
    }
}

struct FpsLow {
    fps: Option<f64>,
    frames: usize,
}

fn average_fps(times: &[f64]) -> Option<f64> {
    let fps = 1000.0 * times.len() as f64 / times.iter().sum::<f64>();
    (fps.is_finite() && fps > 0.0).then_some(fps)
}

fn fps_low(sorted_times: &[f64], denominator: usize) -> FpsLow {
    let frames = sorted_times.len().div_ceil(denominator);
    let tail = &sorted_times[sorted_times.len() - frames..];
    FpsLow {
        fps: average_fps(tail),
        frames,
    }
}

fn timing(frames: &[Frame], start: f64, end: f64) -> Result<Timing> {
    let mut times = Vec::new();
    let mut presents = None;
    let mut last_accepted = None;
    let mut draws: Option<u64> = None;
    let mut skipped_work = [None::<u64>; SKIPPED_WORK_COLUMNS.len()];
    let mut urgent_sweeps: Option<u64> = None;
    let mut max_frame_with_sweep_ms = None;
    let mut shared_texture_retired_bytes: Option<u64> = None;
    let (mut sweep, mut sweep_settle, mut allocation_reclaim, mut fence_wait) = (None, None, None, None);
    let mut fence_wait_by_operation = [None::<u64>; FENCE_WAIT_COLUMNS.len()];
    let mut allocation_oom = [None::<u64>; ALLOCATION_OOM_COLUMNS.len()];
    let mut reclaimed_bytes = [None::<u64>; RECLAIM_BYTES_COLUMNS.len()];
    let mut texture_activity = [None::<u64>; TEXTURE_ACTIVITY_COLUMNS.len()];
    for frame in frames.iter().filter(|frame| {
        frame.elapsed_ms > start
            && frame.elapsed_ms <= end
            && frame.start_ms() + START_ROUNDING_MS >= start
    }) {
        times.push(frame.frame_ms);
        if let Some(outcome) = frame.present {
            let presents = presents.get_or_insert_with(PresentTiming::default);
            if presents.record(frame, outcome) {
                last_accepted = None;
            }
            if matches!(outcome, PresentOutcome::Accepted)
                && let Some(previous) = last_accepted.replace(frame.elapsed_ms)
            {
                let gap = frame.elapsed_ms - previous;
                presents.longest_gap_ms = Some(presents.longest_gap_ms.map_or(gap, |old| old.max(gap)));
            }
        } else {
            last_accepted = None;
        }
        if let Some(recorded) = frame.draws {
            draws = Some(draws.unwrap_or(0).saturating_add(recorded));
        }
        TimeSamples::record(&mut sweep, frame.sweep_us);
        TimeSamples::record(&mut sweep_settle, frame.sweep_settle_us);
        TimeSamples::record(&mut allocation_reclaim, frame.allocation_reclaim_us);
        TimeSamples::record(&mut fence_wait, frame.fence_wait_us);
        let totals = allocation_oom
            .iter_mut()
            .chain(&mut reclaimed_bytes)
            .chain(&mut texture_activity)
            .chain(&mut fence_wait_by_operation)
            .chain(&mut skipped_work);
        let values = frame
            .allocation_oom
            .into_iter()
            .chain(frame.reclaimed_bytes)
            .chain(frame.texture_activity)
            .chain(frame.fence_wait_by_operation)
            .chain(frame.skipped_work);
        for (total, value) in totals.zip(values) {
            if let Some(value) = value {
                *total = Some(total.unwrap_or(0).saturating_add(value));
            }
        }
        if let Some(bytes) = frame.shared_texture_retired_bytes {
            shared_texture_retired_bytes = Some(
                shared_texture_retired_bytes
                    .unwrap_or(0)
                    .saturating_add(bytes),
            );
        }
        if let Some(sweeps) = frame.urgent_sweeps {
            urgent_sweeps = Some(urgent_sweeps.unwrap_or(0).saturating_add(sweeps));
            if sweeps > 0 {
                max_frame_with_sweep_ms = Some(
                    max_frame_with_sweep_ms.map_or(frame.frame_ms, |old| frame.frame_ms.max(old)),
                );
            }
        }
    }
    let count = times.len();
    ensure!(count > 0, "no frames in the selected interval");
    if let Some(presents) = &mut presents {
        let elapsed = presents.observed_frame_ms;
        if elapsed > 0.0 {
            presents.accepted_per_second = Some(presents.counts[PresentOutcome::Accepted as usize] as f64 * 1000.0 / elapsed);
            presents.occluded_frame_time_pct = Some(presents.occluded_frame_ms * 100.0 / elapsed);
        }
    }
    times.sort_unstable_by(f64::total_cmp);
    let percentile = |p: usize| times[(count * p).div_ceil(1000) - 1];
    let above =
        |ms| 100.0 * (count - times.partition_point(|time| *time <= ms)) as f64 / count as f64;
    Ok(Timing {
        count,
        present: presents,
        draws,
        skipped_work,
        average_fps: average_fps(&times),
        low_1: fps_low(&times, 100),
        low_point_1: fps_low(&times, 1000),
        p50: percentile(500),
        p95: percentile(950),
        p99: percentile(990),
        p999: percentile(999),
        slow_50_pct: above(50.0),
        slow_100_pct: above(100.0),
        urgent_sweeps,
        max_frame_with_sweep_ms,
        shared_texture_retired_bytes,
        sweep,
        sweep_settle,
        allocation_reclaim,
        fence_wait,
        fence_wait_by_operation,
        allocation_oom,
        reclaimed_bytes,
        texture_activity,
    })
}

fn comparison_windows(
    a: &[Frame],
    b: &[Frame],
    from: f64,
    to: Option<f64>,
    candidate_offset: f64,
) -> Result<[[f64; 2]; 2]> {
    ensure!(
        from.is_finite() && from >= 0.0,
        "--from must be a nonnegative number of seconds"
    );
    ensure!(
        to.is_none_or(|seconds| seconds.is_finite() && seconds > from),
        "--to must be greater than --from"
    );
    let offset_ms = candidate_offset * 1000.0;
    ensure!(offset_ms.is_finite(), "--candidate-offset must be a finite number of seconds");
    let start = (from * 1000.0).max(a[0].start_ms()).max(b[0].start_ms() - offset_ms);
    let shared_end = a
        .last()
        .unwrap()
        .elapsed_ms
        .min(b.last().unwrap().elapsed_ms - offset_ms);
    let end = to.map_or(shared_end, |seconds| (seconds * 1000.0).min(shared_end));
    ensure!(
        start < end,
        "captures do not overlap in the selected interval after applying the candidate offset"
    );
    Ok([[start, end], [start + offset_ms, end + offset_ms]])
}

pub(crate) fn run(
    baseline: &Path,
    candidate: &Path,
    from: f64,
    to: Option<f64>,
    candidate_offset: f64,
) -> Result<()> {
    let a = read_frames(baseline)?;
    let b = read_frames(candidate)?;
    let [[start, end], [candidate_start, candidate_end]] =
        comparison_windows(&a, &b, from, to, candidate_offset)?;
    let a_timing = timing(&a, start, end).context("baseline timing")?;
    let b_timing = timing(&b, candidate_start, candidate_end).context("candidate timing")?;
    let a_memory = read_memory(baseline, start, end)?;
    let b_memory = read_memory(candidate, candidate_start, candidate_end)?;
    println!("Baseline   {}", baseline.display());
    println!("Candidate  {}", candidate.display());
    if candidate_offset == 0.0 {
        println!("Shared interval {:.3}–{:.3} s\n", start / 1000.0, end / 1000.0);
    } else {
        println!("Baseline interval {:.3}–{:.3} s", start / 1000.0, end / 1000.0);
        println!(
            "Candidate interval {:.3}–{:.3} s\n",
            candidate_start / 1000.0,
            candidate_end / 1000.0
        );
    }
    println!("{:<32} {:>12} {:>12}", "Metric", "Baseline", "Candidate");
    row("Runtime frame samples", a_timing.count, b_timing.count);
    let optional_count = |value: Option<u64>| value.map_or_else(|| "—".into(), |n| n.to_string());
    let draws_per_frame = |timing: &Timing| {
        timing
            .draws
            .map_or_else(|| "—".into(), |n| format!("{:.2}", n as f64 / timing.count as f64))
    };
    row(
        "Recorded draws",
        optional_count(a_timing.draws),
        optional_count(b_timing.draws),
    );
    row(
        "Recorded draws/frame",
        draws_per_frame(&a_timing),
        draws_per_frame(&b_timing),
    );
    for (i, (_, label)) in SKIPPED_WORK_COLUMNS.iter().enumerate() {
        row(
            label,
            optional_count(a_timing.skipped_work[i]),
            optional_count(b_timing.skipped_work[i]),
        );
    }
    let fps = |value: Option<f64>| value.map_or_else(|| "—".into(), |n| format!("{n:.2}"));
    let a_present = a_timing.present.as_ref();
    let b_present = b_timing.present.as_ref();
    if a_present.is_some() || b_present.is_some() {
        for (i, label) in PRESENT_OUTCOME_LABELS.into_iter().enumerate() {
            row(label, optional_count(a_present.map(|p| p.counts[i])), optional_count(b_present.map(|p| p.counts[i])));
        }
        let percent = |value: Option<f64>| value.map_or_else(|| "—".into(), |pct| format!("{pct:.1}%"));
        row("Occluded share of DXGI presents", percent(a_present.and_then(PresentTiming::occluded_pct)), percent(b_present.and_then(PresentTiming::occluded_pct)));
        row("Observed frame time occluded (%)", percent(a_present.and_then(|p| p.occluded_frame_time_pct)), percent(b_present.and_then(|p| p.occluded_frame_time_pct)));
        row(
            "Accepted DXGI presents/s",
            fps(a_present.and_then(|p| p.accepted_per_second)),
            fps(b_present.and_then(|p| p.accepted_per_second)),
        );
        let gap = |present: Option<&PresentTiming>| {
            present.and_then(|p| p.longest_gap_ms).map_or_else(|| "—".into(), |ms| format!("{ms:.3}"))
        };
        row("Longest accepted gap (ms)", gap(a_present), gap(b_present));
        let no_accept = |present: Option<&PresentTiming>| {
            present.map_or_else(|| "—".into(), |p| format!("{:.3}", p.longest_run_without_accept_ms))
        };
        row("Longest run of non-accepted frames (ms)", no_accept(a_present), no_accept(b_present));
    }
    row(
        "Average FPS (runtime)",
        fps(a_timing.average_fps),
        fps(b_timing.average_fps),
    );
    let low = |value: &FpsLow| format!("{} ({})", fps(value.fps), value.frames);
    row(
        "1% low FPS (runtime samples)",
        low(&a_timing.low_1),
        low(&b_timing.low_1),
    );
    row(
        "0.1% low FPS (runtime samples)",
        low(&a_timing.low_point_1),
        low(&b_timing.low_point_1),
    );
    row(
        "Frame time p50 (ms)",
        format!("{:.3}", a_timing.p50),
        format!("{:.3}", b_timing.p50),
    );
    row(
        "Frame time p95 (ms)",
        format!("{:.3}", a_timing.p95),
        format!("{:.3}", b_timing.p95),
    );
    row(
        "Frame time p99 (ms)",
        format!("{:.3}", a_timing.p99),
        format!("{:.3}", b_timing.p99),
    );
    row(
        "Frame time p99.9 (ms)",
        format!("{:.3}", a_timing.p999),
        format!("{:.3}", b_timing.p999),
    );
    row(
        "Frames over 50 ms (%)",
        format!("{:.2}", a_timing.slow_50_pct),
        format!("{:.2}", b_timing.slow_50_pct),
    );
    row(
        "Frames over 100 ms (%)",
        format!("{:.2}", a_timing.slow_100_pct),
        format!("{:.2}", b_timing.slow_100_pct),
    );
    row(
        "Urgent memory sweeps",
        optional_count(a_timing.urgent_sweeps),
        optional_count(b_timing.urgent_sweeps),
    );
    for (i, (_, label)) in ALLOCATION_OOM_COLUMNS.iter().enumerate() {
        row(
            label,
            optional_count(a_timing.allocation_oom[i]),
            optional_count(b_timing.allocation_oom[i]),
        );
    }
    for (i, (column, label)) in TEXTURE_ACTIVITY_COLUMNS.iter().enumerate() {
        if column.starts_with("texture_staging_")
            && a_timing.texture_activity[i].is_none()
            && b_timing.texture_activity[i].is_none()
        {
            continue;
        }
        let display = |timing: &Timing| {
            let value = timing.texture_activity[i];
            if column.ends_with("_ns") {
                value.map_or_else(|| "—".into(), |ns| format!("{:.3}", ns as f64 / 1_000_000.0))
            } else {
                optional_count(value)
            }
        };
        row(label, display(&a_timing), display(&b_timing));
    }
    let mib = |value: Option<u64>| {
        value.map_or_else(|| "—".into(), |bytes| format!("{:.1}", bytes as f64 / MIB))
    };
    for (i, (_, label)) in RECLAIM_BYTES_COLUMNS.iter().enumerate() {
        row(label, mib(a_timing.reclaimed_bytes[i]), mib(b_timing.reclaimed_bytes[i]));
    }
    row(
        "Shared textures retired (MiB)",
        mib(a_timing.shared_texture_retired_bytes),
        mib(b_timing.shared_texture_retired_bytes),
    );
    let slowest_sweep = |timing: &Timing| {
        timing
            .max_frame_with_sweep_ms
            .map_or_else(|| "—".into(), |ms| format!("{ms:.3}"))
    };
    row(
        "Max frame with a sweep (ms)",
        slowest_sweep(&a_timing),
        slowest_sweep(&b_timing),
    );
    let time = |value: Option<TimeSamples>, get: fn(TimeSamples) -> u64| {
        value.map_or_else(
            || "—".into(),
            |sample| format!("{:.3}", get(sample) as f64 / 1000.0),
        )
    };
    for (total_label, peak_label, a, b) in [
        (
            "Memory sweep total (ms)",
            "Memory sweep max/frame (ms)",
            a_timing.sweep,
            b_timing.sweep,
        ),
        (
            "Pre-sweep settle total (ms)",
            "Pre-sweep settle max/frame (ms)",
            a_timing.sweep_settle,
            b_timing.sweep_settle,
        ),
        (
            "Allocation reclaim total (ms)",
            "Allocation reclaim max/frame (ms)",
            a_timing.allocation_reclaim,
            b_timing.allocation_reclaim,
        ),
        (
            "Checked fence wait total (ms)",
            "Checked fence wait max/frame (ms)",
            a_timing.fence_wait,
            b_timing.fence_wait,
        ),
    ] {
        row(
            total_label,
            time(a, |s| s.total_us),
            time(b, |s| s.total_us),
        );
        row(peak_label, time(a, |s| s.peak_us), time(b, |s| s.peak_us));
    }
    for (i, (_, label)) in FENCE_WAIT_COLUMNS.iter().enumerate() {
        let [a, b] = [&a_timing, &b_timing].map(|timing| timing.fence_wait_by_operation[i]);
        if a.is_some() || b.is_some() {
            let ms = |value: Option<u64>| value.map_or_else(|| "—".into(), |us| format!("{:.3}", us as f64 / 1000.0));
            row(label, ms(a), ms(b));
        }
    }
    let a = a_memory.as_ref();
    let b = b_memory.as_ref();
    let count = |m: Option<&Memory>, get: fn(&Memory) -> u64| {
        m.map_or_else(|| "—".into(), |m| get(m).to_string())
    };
    let mib = |m: Option<&Memory>, get: fn(&Memory) -> Option<u64>| {
        m.and_then(get)
            .map_or_else(|| "—".into(), |bytes| format!("{:.1}", bytes as f64 / MIB))
    };
    let cpu_metric = |m: Option<&Memory>, get: fn(&CpuSamples) -> Option<f64>| {
        m.and_then(|m| get(&m.cpu)).map_or_else(|| "—".into(), |value| format!("{value:.2}"))
    };
    let pressure = |m: Option<&Memory>, get: fn(&Memory) -> &BudgetSamples| {
        m.map(get)
            .filter(|m| m.count > 0)
            .map_or_else(|| "—".into(), |m| format!("{}/{}", m.above_budget, m.count))
    };
    row(
        "Memory samples",
        count(a, |m| m.samples),
        count(b, |m| m.samples),
    );
    row(
        "Host pressure samples",
        count(a.filter(|m| m.has_pressure), |m| m.pressured),
        count(b.filter(|m| m.has_pressure), |m| m.pressured),
    );
    row(
        "Critical memory samples",
        count(a.filter(|m| m.has_critical), |m| m.critical),
        count(b.filter(|m| m.has_critical), |m| m.critical),
    );
    row(
        "Min. available RAM (MiB)",
        mib(a, |m| m.min_ram),
        mib(b, |m| m.min_ram),
    );
    row(
        "Min. process commit headroom (MiB)",
        mib(a, |m| m.min_commit),
        mib(b, |m| m.min_commit),
    );
    row(
        "Peak system commit charge (MiB)",
        mib(a, |m| m.peak_system_commit),
        mib(b, |m| m.peak_system_commit),
    );
    row(
        "Min. system commit limit (MiB)",
        mib(a, |m| m.min_system_commit_limit),
        mib(b, |m| m.min_system_commit_limit),
    );
    row(
        "Min. system commit headroom (MiB)",
        mib(a, |m| m.min_system_commit_headroom),
        mib(b, |m| m.min_system_commit_headroom),
    );
    row(
        "Peak process working set (MiB)",
        mib(a, |m| m.peak_working_set),
        mib(b, |m| m.peak_working_set),
    );
    row("Mean process CPU (%)", cpu_metric(a, CpuSamples::mean), cpu_metric(b, CpuSamples::mean));
    row("Peak sampled process CPU (%)", cpu_metric(a, |cpu| cpu.peak), cpu_metric(b, |cpu| cpu.peak));
    let cpu_seconds = |cpu: &CpuSamples| cpu.peak.map(|_| cpu.covered_ms / 1000.0);
    row("Process CPU coverage (s)", cpu_metric(a, cpu_seconds), cpu_metric(b, cpu_seconds));
    row(
        "Peak private commit (MiB)",
        mib(a, |m| m.peak_private),
        mib(b, |m| m.peak_private),
    );
    row(
        "Peak DXGI local usage (MiB)",
        mib(a, |m| m.peak_local),
        mib(b, |m| m.peak_local),
    );
    row(
        "Peak DXGI shared usage (MiB)",
        mib(a, |m| m.peak_shared),
        mib(b, |m| m.peak_shared),
    );
    let change = |memory: Option<&Memory>, select: fn(&Memory) -> &MemoryChange| {
        memory.and_then(|m| select(m).delta())
            .map_or_else(|| "—".into(), |bytes| format!("{:+.1}", bytes as f64 / MIB))
    };
    row("Private commit change (MiB)", change(a, |m| &m.private_change), change(b, |m| &m.private_change));
    row("DXGI local change (MiB)", change(a, |m| &m.local_change), change(b, |m| &m.local_change));
    row("DXGI shared change (MiB)", change(a, |m| &m.shared_change), change(b, |m| &m.shared_change));
    row(
        "Min. DXGI local budget (MiB)",
        mib(a, |m| m.min_dxgi_local_budget),
        mib(b, |m| m.min_dxgi_local_budget),
    );
    row(
        "Min. effective local budget (MiB)",
        mib(a, |m| m.min_effective_local_budget),
        mib(b, |m| m.min_effective_local_budget),
    );
    row(
        "Min. DXGI shared budget (MiB)",
        mib(a, |m| m.min_dxgi_shared_budget),
        mib(b, |m| m.min_dxgi_shared_budget),
    );
    row(
        "Local over effective budget / sampled",
        pressure(a, |m| &m.local_budget),
        pressure(b, |m| &m.local_budget),
    );
    row(
        "DXGI shared over budget / sampled",
        pressure(a, |m| &m.shared_budget),
        pressure(b, |m| &m.shared_budget),
    );
    row(
        "Peak texture staging (MiB)",
        mib(a, |m| m.peak_pools[0]),
        mib(b, |m| m.peak_pools[0]),
    );
    row(
        "Peak texture pool backing (MiB)",
        mib(a, |m| m.peak_texture_backing),
        mib(b, |m| m.peak_texture_backing),
    );
    row(
        "Peak texture quarantine (MiB)",
        mib(a, |m| m.peak_texture_resting),
        mib(b, |m| m.peak_texture_resting),
    );
    row(
        "Peak sampled pool free (MiB)",
        mib(a, |m| m.peak_texture_free.map(|(free, _)| free)),
        mib(b, |m| m.peak_texture_free.map(|(free, _)| free)),
    );
    row(
        "Largest range at that peak (MiB)",
        mib(a, |m| m.peak_texture_free.map(|(_, largest)| largest)),
        mib(b, |m| m.peak_texture_free.map(|(_, largest)| largest)),
    );
    for (index, (_, label, bytes)) in STREAMING_PEAKS.iter().enumerate() {
        let [a, b] = [a, b].map(|memory| memory.and_then(|memory| memory.streaming_peaks[index]));
        if a.is_some() || b.is_some() {
            let format = |value: Option<u64>| match value {
                Some(value) if *bytes => format!("{:.1}", value as f64 / MIB),
                Some(value) => value.to_string(),
                None => "—".into(),
            };
            row(label, format(a), format(b));
        }
    }
    for (index, (_, label)) in LIST_CREATIONS.iter().enumerate() {
        let [a, b] = [a, b].map(|memory| {
            memory.and_then(|memory| memory.command_list_creations[index].delta())
                .and_then(|value| u64::try_from(value).ok())
        });
        if a.is_some() || b.is_some() {
            let format = |value: Option<u64>| value.map_or_else(|| "—".into(), |value| value.to_string());
            row(label, format(a), format(b));
        }
    }
    row(
        "Peak tile heap backing (MiB)",
        mib(a, |m| m.peak_tile_heap),
        mib(b, |m| m.peak_tile_heap),
    );
    row(
        "Peak mapped tiles (MiB)",
        mib(a, |m| m.peak_mapped_tiles),
        mib(b, |m| m.peak_mapped_tiles),
    );
    if a.is_some_and(|m| m.peak_cached_alias_buffers.is_some())
        || b.is_some_and(|m| m.peak_cached_alias_buffers.is_some())
    {
        row(
            "Peak cached alias buffers (MiB)",
            mib(a, |m| m.peak_cached_alias_buffers),
            mib(b, |m| m.peak_cached_alias_buffers),
        );
    }
    row(
        "Peak idle snapshots (MiB)",
        mib(a, |m| m.peak_pools[1]),
        mib(b, |m| m.peak_pools[1]),
    );
    row(
        "Peak attached CPU snapshots (MiB)",
        mib(a, |m| m.peak_attached_snapshots),
        mib(b, |m| m.peak_attached_snapshots),
    );
    row(
        "Peak idle list uploads (MiB)",
        mib(a, |m| m.peak_pools[2]),
        mib(b, |m| m.peak_pools[2]),
    );
    row(
        "Peak idle scratch (MiB)",
        mib(a, |m| m.peak_pools[3]),
        mib(b, |m| m.peak_pools[3]),
    );
    row(
        "Peak preallocated shared (MiB)",
        mib(a, |m| m.peak_pools[4]),
        mib(b, |m| m.peak_pools[4]),
    );
    row(
        "Peak preallocated card (MiB)",
        mib(a, |m| m.peak_pools[5]),
        mib(b, |m| m.peak_pools[5]),
    );
    Ok(())
}

fn row(name: &str, baseline: impl fmt::Display, candidate: impl fmt::Display) {
    println!("{name:<32} {baseline:>12} {candidate:>12}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_change_uses_timed_endpoints_for_each_counter() {
        let csv = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical\n",
            "0,,,200,300,400,,0,0\n",
            "300,,,45,,0,,0,0\n",
            "100,,,10,90,0,,0,0\n",
            "200,,,,40,,,0,0\n",
        );
        let report = parse_memory(csv, 100.0, 300.0).unwrap();
        assert_eq!(report.private_change.delta(), Some(35));
        assert_eq!(report.local_change.delta(), Some(-50));
        assert_eq!(report.shared_change.delta(), Some(0));
        assert_eq!(parse_memory(csv, 100.0, 100.0).unwrap().private_change.delta(), None);
    }

    #[test]
    fn alias_buffer_peak_uses_only_available_samples_in_the_window() {
        let headers = "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical";
        let current = format!("{headers},cached_alias_buffer_bytes\n0,,,,,,,0,0,800\n100,,,,,,,0,0,0\n200,,,,,,,0,0,400\n300,,,,,,,0,0,\n");
        let peak = |csv, start, end| parse_memory(csv, start, end).unwrap().peak_cached_alias_buffers;
        assert_eq!(peak(&current, 100.0, 300.0), Some(400));
        assert_eq!(peak(&current, 100.0, 100.0), Some(0));
        assert_eq!(peak(&current, 300.0, 300.0), None);
        let legacy = format!("{headers}\n100,,,,,,,0,0\n");
        assert_eq!(peak(&legacy, 100.0, 100.0), None);
    }

    #[test]
    fn texture_pool_report_keeps_the_largest_range_paired_with_the_free_sample() {
        let csv = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,texture_pool_backing_bytes,texture_pool_resting_bytes,texture_pool_free_bytes,texture_pool_largest_free_bytes\n",
            "0,,,,,,,0,0,1024,64,768,512\n",
            "100,,,,,,,0,0,512,32,320,256\n",
            "200,,,,,,,0,0,512,128,384,64\n",
            "300,,,,,,,0,0,512,0,384,128\n",
            "400,,,,,,,0,0,,,,\n",
        );
        let out = parse_memory(csv, 100.0, 400.0).unwrap();
        assert_eq!(out.peak_texture_backing, Some(512));
        assert_eq!(out.peak_texture_resting, Some(128));
        assert_eq!(out.peak_texture_free, Some((384, 64)));
        assert_eq!(parse_memory(csv, 400.0, 400.0).unwrap().peak_texture_free, None);
    }

    #[test]
    fn streaming_peaks_clip_to_the_comparison_window_and_accept_older_captures() {
        let headers = "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical";
        let csv = format!("{headers},landed_host_lists,live_list_scratch_bytes,texture_slots_due\n0,,,,,,,0,0,99,999,999\n100,,,,,,,0,0,4,32,0\n200,,,,,,,0,0,6,,3\n");
        let out = parse_memory(&csv, 100.0, 200.0).unwrap();
        assert_eq!(out.streaming_peaks, [None, None, Some(32), None, None, None, Some(6), None, Some(3)]);
        let old = format!("{headers}\n100,,,,,,,0,0\n");
        assert_eq!(parse_memory(&old, 0.0, 200.0).unwrap().streaming_peaks, [None; STREAMING_PEAKS.len()]);
    }

    #[test]
    fn command_list_counts_use_deltas_within_the_selected_window() {
        let headers = "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical";
        let csv = format!("{headers},host_list_creations_total,prelude_creations_total\n0,,,,,,,0,0,10,0\n100,,,,,,,0,0,30,8\n200,,,,,,,0,0,42,10\n300,,,,,,,0,0,99,20\n");
        let out = parse_memory(&csv, 100.0, 200.0).unwrap();
        assert_eq!(out.command_list_creations[0].delta(), Some(12));
        assert_eq!(out.command_list_creations[1].delta(), Some(2));
        let out = parse_memory(&csv, 100.0, 100.0).unwrap();
        assert_eq!(out.command_list_creations[0].delta(), None);
    }

    #[test]
    fn skipped_work_is_reported_per_counter_and_only_in_the_selected_intervals() {
        let path = Path::new("frames.csv");
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,dropped_commands,dropped_indirect,omitted_pipeline_requests\n",
                "100,100,90,80,70\n",
                "200,100,4,0,9\n",
                "300,100,3,0,8\n",
                "400,100,60,50,40\n",
            ),
            path,
        )
        .unwrap();
        let selected = timing(&frames, 100.0, 300.0).unwrap();
        assert_eq!(selected.skipped_work, [Some(7), Some(0), Some(17)]);
        let older = parse_frames("elapsed_ms,frame_ms,dropped_indirect\n200,100,3\n", path).unwrap();
        assert_eq!(timing(&older, 100.0, 300.0).unwrap().skipped_work, [None, Some(3), None]);
    }

    #[test]
    fn draw_counts_use_complete_frame_intervals_and_preserve_missing_columns() {
        let path = Path::new("frames.csv");
        let frames = parse_frames(
            "elapsed_ms,frame_ms,draws\n100,100,2000\n200,100,1200\n300,100,0\n400,100,2000\n",
            path,
        )
        .unwrap();
        let selected = timing(&frames, 100.0, 300.0).unwrap();
        assert_eq!((selected.count, selected.draws), (2, Some(1200)));
        assert_eq!(timing(&frames, 200.0, 300.0).unwrap().draws, Some(0));
        let legacy = parse_frames("elapsed_ms,frame_ms\n200,100\n", path).unwrap();
        assert_eq!(timing(&legacy, 100.0, 300.0).unwrap().draws, None);
    }

    #[test]
    fn texture_activity_counts_follow_complete_frame_intervals() {
        let capture = concat!(
            "elapsed_ms,frame_ms,texture_refresh_deferred,texture_refresh_short,local_texture_heaps_created,sampled_texture_commits\n",
            "100,100,90,70,90,70\n",
            "200,100,4,2,2,0\n",
            "300,100,3,0,0,4\n",
            "400,100,60,50,60,50\n",
        );
        let path = Path::new("frames.csv");
        let frames = parse_frames(capture, path).unwrap();
        assert_eq!(&timing(&frames, 100.0, 300.0).unwrap().texture_activity[..4], &[Some(7), Some(2), Some(2), Some(4)]);
        let legacy = parse_frames("elapsed_ms,frame_ms,texture_refresh_deferred\n200,100,3\n", path).unwrap();
        let selected = timing(&legacy, 100.0, 300.0).unwrap();
        assert_eq!(selected.texture_activity[0], Some(3));
        assert!(selected.texture_activity[1..].iter().all(Option::is_none));
    }

    #[test]
    fn texture_sweep_totals_follow_complete_frame_intervals() {
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,local_texture_sweep_candidates,local_texture_sweep_visited,shared_texture_sweep_visited,local_texture_sweep_target_bytes,local_texture_sweep_retired_bytes,shared_texture_sweep_target_bytes,shared_texture_sweep_retired_bytes\n",
                "100,100,99,99,99,99,99,99,99\n",
                "200,100,17,4,3,1024,700,512,0\n",
                "300,100,0,0,1,0,0,256,63\n",
                "400,100,99,99,99,99,99,99,99\n",
            ),
            Path::new("frames.csv"),
        )
        .unwrap();
        let selected = timing(&frames, 100.0, 300.0).unwrap();
        assert_eq!(&selected.texture_activity[4..7], &[Some(17), Some(4), Some(4)]);
        assert_eq!(&selected.reclaimed_bytes[4..], &[Some(1024), Some(700), Some(768), Some(63)]);
    }

    #[test]
    fn timing_uses_window_and_nearest_rank() {
        let frames = [1.0, 10.0, 30.0, 51.0, 101.0, 150.0].map(|frame_ms| Frame {
            elapsed_ms: frame_ms * 10.0,
            frame_ms,
            present: None,
            draws: None,
            skipped_work: [None; SKIPPED_WORK_COLUMNS.len()],
            urgent_sweeps: None,
            shared_texture_retired_bytes: None,
            sweep_us: None,
            sweep_settle_us: None,
            allocation_reclaim_us: None,
            fence_wait_us: None,
            fence_wait_by_operation: [None; FENCE_WAIT_COLUMNS.len()],
            allocation_oom: [None; ALLOCATION_OOM_COLUMNS.len()],
            reclaimed_bytes: [None; RECLAIM_BYTES_COLUMNS.len()],
            texture_activity: [None; TEXTURE_ACTIVITY_COLUMNS.len()],
        });
        let out = timing(&frames, 90.0, 1010.0).unwrap();
        assert_eq!(
            (out.count, out.p50, out.p95, out.p99),
            (4, 30.0, 101.0, 101.0)
        );
        assert_eq!((out.slow_50_pct, out.slow_100_pct), (50.0, 25.0));
        assert_eq!(out.urgent_sweeps, None);
        assert!(timing(&frames, 600.0, 900.0).is_err());
    }

    #[test]
    fn staging_lock_totals_include_only_complete_intervals() {
        let path = Path::new("capture.csv");
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,texture_staging_hits,texture_staging_misses,texture_staging_pooled,texture_staging_dedicated,texture_staging_wait_ns,texture_staging_hit_hold_ns,texture_staging_pooled_hold_ns,texture_staging_dedicated_hold_ns,texture_staging_unbacked_hold_ns\n",
                "100,100,100,90,85,4,900000,500,400,300,200\n",
                "200,100,10,8,4,2,600000,40,100,300,30\n",
                "300,100,0,3,0,2,400000,0,0,500,10\n",
                "400,100,20,8,6,1,130000,80,100,200,50\n",
            ),
            path,
        )
        .unwrap();
        let selected = timing(&frames, 100.0, 300.0).unwrap();
        assert_eq!(
            &selected.texture_activity[7..],
            &[Some(10), Some(11), Some(4), Some(4), Some(1_000_000), Some(40), Some(100), Some(800), Some(40)]
        );
        let older = parse_frames("elapsed_ms,frame_ms\n200,100\n", path).unwrap();
        assert!(timing(&older, 100.0, 300.0).unwrap().texture_activity[7..].iter().all(Option::is_none));
    }

    #[test]
    fn present_counts_and_gaps_capture_held_and_failed_runtime_frames() {
        let path = Path::new("frames.csv");
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,present_outcome\n",
                "10,10,accepted\n",
                "20,10,accepted\n",
                "30,10,held\n",
                "40,10,occluded\n",
                "50,10,failed\n",
                "60,10,other_status\n",
                "70,10,accepted\n",
                "80,10,held\n",
                "90,10,failed\n",
            ),
            path,
        )
        .unwrap();
        let measured = timing(&frames, 10.0, 80.0).unwrap();
        assert_eq!(measured.average_fps, Some(100.0));
        let present = measured.present.unwrap();
        assert_eq!(present.counts, [2, 2, 1, 1, 1]);
        assert_eq!(present.occluded_pct(), Some(20.0));
        assert_eq!(present.occluded_frame_time_pct, Some(1000.0 / 70.0));
        assert_eq!(present.accepted_per_second, Some(2000.0 / 70.0));
        assert_eq!(present.longest_gap_ms, Some(50.0));
        assert_eq!(present.longest_run_without_accept_ms, 40.0);

        let held = timing(&frames, 70.0, 80.0).unwrap().present.unwrap();
        assert_eq!(held.accepted_per_second, Some(0.0));
        assert_eq!(held.occluded_pct(), None);
        assert_eq!(held.occluded_frame_time_pct, Some(0.0));
        assert_eq!(held.longest_gap_ms, None);
        assert_eq!(held.longest_run_without_accept_ms, 10.0);

        let legacy = parse_frames("elapsed_ms,frame_ms\n10,10\n", path).unwrap();
        assert!(timing(&legacy, 0.0, 10.0).unwrap().present.is_none());
    }

    #[test]
    fn comparison_windows_align_scenes_and_clip_both_capture_ranges() {
        let path = Path::new("frames.csv");
        let baseline = parse_frames("elapsed_ms,frame_ms\n1100,100\n1200,100\n1300,100\n", path).unwrap();
        let candidate = parse_frames("elapsed_ms,frame_ms\n3100,100\n3200,100\n", path).unwrap();
        assert!(comparison_windows(&baseline, &candidate, 0.0, None, 0.0).is_err());
        assert!(comparison_windows(&baseline, &candidate, 0.0, None, f64::INFINITY).is_err());
        assert_eq!(
            comparison_windows(&baseline, &candidate, 0.0, None, 2.0).unwrap(),
            [[1000.0, 1200.0], [3000.0, 3200.0]]
        );
        let [[a_from, a_to], [b_from, b_to]] =
            comparison_windows(&candidate, &baseline, 3.1, Some(3.2), -2.0).unwrap();
        assert_eq!([[a_from, a_to], [b_from, b_to]], [[3100.0, 3200.0], [1100.0, 1200.0]]);
        assert_eq!(timing(&candidate, a_from, a_to).unwrap().count, 1);
        assert_eq!(timing(&baseline, b_from, b_to).unwrap().count, 1);
    }

    #[test]
    fn occluded_frame_time_and_runs_do_not_count_unsampled_gaps() {
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,present_outcome\n",
                "10,10,accepted\n",
                "20,10,occluded\n",
                "120,100,occluded\n",
                "210,10,occluded\n",
                "230,20,occluded\n",
                "240,10,accepted\n",
                "250,10,held\n",
            ),
            Path::new("frames.csv"),
        ).unwrap();
        let full = timing(&frames, 0.0, 250.0).unwrap().present.unwrap();
        assert_eq!(full.occluded_pct(), Some(400.0 / 6.0));
        assert_eq!(full.occluded_frame_time_pct, Some(14000.0 / 170.0));
        assert_eq!(full.longest_run_without_accept_ms, 110.0);
        let no_accept = timing(&frames, 10.0, 120.0).unwrap().present.unwrap();
        assert_eq!(no_accept.accepted_per_second, Some(0.0));
        assert_eq!(no_accept.longest_gap_ms, None);
        assert_eq!(no_accept.longest_run_without_accept_ms, 110.0);
    }

    #[test]
    fn frame_generation_rows_without_dxgi_results_do_not_skew_present_metrics() {
        let frames = parse_frames(
            "elapsed_ms,frame_ms,present_outcome\n10,10,accepted\n20,10,\n30,10,occluded\n40,10,accepted\n",
            Path::new("frames.csv"),
        ).unwrap();
        let timing = timing(&frames, 0.0, 40.0).unwrap();
        assert_eq!(timing.average_fps, Some(100.0));
        let present = timing.present.unwrap();
        assert_eq!(present.accepted_per_second, Some(2000.0 / 30.0));
        assert_eq!(present.occluded_frame_time_pct, Some(1000.0 / 30.0));
        assert_eq!(present.longest_gap_ms, None);
    }

    #[test]
    fn fps_uses_elapsed_time_and_the_slowest_frame_intervals() {
        let mut elapsed_ms = 0.0;
        let frames: Vec<_> = std::iter::repeat_n(10.0, 1980)
            .chain(std::iter::repeat_n(20.0, 18))
            .chain([40.0, 80.0])
            .map(|frame_ms| {
                elapsed_ms += frame_ms;
                Frame {
                    elapsed_ms,
                    frame_ms,
                    present: None,
                    draws: None,
                    skipped_work: [None; SKIPPED_WORK_COLUMNS.len()],
                    urgent_sweeps: None,
                    shared_texture_retired_bytes: None,
                    sweep_us: None,
                    sweep_settle_us: None,
                    allocation_reclaim_us: None,
                    fence_wait_us: None,
                    fence_wait_by_operation: [None; FENCE_WAIT_COLUMNS.len()],
                    allocation_oom: [None; ALLOCATION_OOM_COLUMNS.len()],
                    reclaimed_bytes: [None; RECLAIM_BYTES_COLUMNS.len()],
                    texture_activity: [None; TEXTURE_ACTIVITY_COLUMNS.len()],
                }
            })
            .collect();
        let out = timing(&frames, 0.0, elapsed_ms).unwrap();
        assert_eq!((out.count, out.p99, out.p999), (2000, 10.0, 20.0));
        assert_eq!(out.average_fps, Some(2_000_000.0 / 20_280.0));
        assert_eq!(
            (out.low_1.frames, out.low_1.fps),
            (20, Some(20_000.0 / 480.0))
        );
        assert_eq!(
            (out.low_point_1.frames, out.low_point_1.fps),
            (2, Some(2_000.0 / 120.0))
        );

        let first = timing(&frames, 0.0, 10.0).unwrap();
        assert_eq!(
            (first.low_point_1.frames, first.low_point_1.fps),
            (1, Some(100.0))
        );
        assert_eq!(average_fps(&[0.0]), None);
    }

    #[test]
    fn urgent_sweep_report_uses_frame_times_in_the_selected_window() {
        let path = Path::new("frames.csv");
        let capture = concat!(
            "elapsed_ms,frame_ms,urgent_memory_sweeps,shared_texture_retired_bytes\n",
            "100,15,0,0\n200,28,1,100\n300,90,0,200\n400,32,2,10\n500,100,3,500\n",
        );
        let frames = parse_frames(capture, path).unwrap();
        let out = timing(&frames, 100.0, 400.0).unwrap();
        assert_eq!(out.urgent_sweeps, Some(3));
        assert_eq!(out.max_frame_with_sweep_ms, Some(32.0));
        assert_eq!(out.shared_texture_retired_bytes, Some(310));
        let out = timing(&frames, 85.0, 100.0).unwrap();
        assert_eq!(out.urgent_sweeps, Some(0));
        assert_eq!(out.max_frame_with_sweep_ms, None);
        assert_eq!(out.shared_texture_retired_bytes, Some(0));

        let legacy = parse_frames("elapsed_ms,frame_ms\n100,15\n", path).unwrap();
        assert_eq!(timing(&legacy, 85.0, 100.0).unwrap().urgent_sweeps, None);
        assert_eq!(
            timing(&legacy, 85.0, 100.0)
                .unwrap()
                .shared_texture_retired_bytes,
            None
        );
    }

    #[test]
    fn timing_excludes_warmup_intervals_that_cross_the_window_start() {
        let path = Path::new("frames.csv");
        let frames = parse_frames(
            "elapsed_ms,frame_ms\n100,100\n1000,900\n1040,40.001\n1100,60\n1200,100\n",
            path,
        )
        .unwrap();
        let out = timing(&frames, 1000.0, 1200.0).unwrap();
        assert_eq!(
            (out.count, out.p50, out.p95, out.p99),
            (3, 60.0, 100.0, 100.0)
        );
        let out = timing(&frames, 1001.0, 1200.0).unwrap();
        assert_eq!((out.count, out.p50), (2, 60.0));
    }

    #[test]
    fn timing_sums_sweep_and_fence_costs_only_in_the_selected_window() {
        let path = Path::new("frames.csv");
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,memory_sweep_us,checked_fence_wait_us,memory_sweep_settle_us,allocation_reclaim_us,fence_mapping_us,fence_relay_landing_us\n",
                "100,100,9999,9999,9999,9999,9999,0\n200,100,0,1200,300,400,100,1100\n300,100,700,800,500,900,800,0\n400,100,9999,9999,9999,9999,0,9999\n"
            ),
            path,
        )
        .unwrap();
        let out = timing(&frames, 100.0, 300.0).unwrap();
        assert_eq!(out.fence_wait_by_operation[..3], [Some(900), Some(1100), None]);
        assert_eq!(
            out.sweep,
            Some(TimeSamples {
                total_us: 700,
                peak_us: 700
            })
        );
        assert_eq!(
            out.sweep_settle,
            Some(TimeSamples { total_us: 800, peak_us: 500 })
        );
        assert_eq!(
            out.allocation_reclaim,
            Some(TimeSamples { total_us: 1300, peak_us: 900 })
        );
        assert_eq!(
            out.fence_wait,
            Some(TimeSamples {
                total_us: 2000,
                peak_us: 1200
            })
        );
        let legacy = parse_frames("elapsed_ms,frame_ms\n100,100\n", path).unwrap();
        let out = timing(&legacy, 0.0, 100.0).unwrap();
        assert_eq!((out.sweep, out.sweep_settle, out.fence_wait), (None, None, None));
        let previous = parse_frames("elapsed_ms,frame_ms,memory_sweep_us\n100,100,700\n", path).unwrap();
        let out = timing(&previous, 0.0, 100.0).unwrap();
        assert_eq!(out.sweep.unwrap().total_us, 700);
        assert_eq!(out.sweep_settle, None);
        assert_eq!(out.allocation_reclaim, None);
    }

    #[test]
    fn timing_totals_reclaim_activity_in_the_selected_window() {
        let path = Path::new("frames.csv");
        let frames = parse_frames(
            concat!(
                "elapsed_ms,frame_ms,allocation_oom_no_retry,allocation_oom_recovered,allocation_oom_retry_failed,sweep_idle_pool_bytes,oom_idle_pool_bytes,sweep_copy_pool_bytes,oom_copy_pool_bytes,allocation_oom_concurrent_recovered,allocation_oom_concurrent_failed\n",
                "100,100,5,5,5,9999,9999,9999,9999,4,4\n200,100,0,2,1,100,0,1,4,1,0\n300,100,0,1,4,200,0,3,5,0,2\n400,100,5,5,5,9999,9999,9999,9999,4,4\n"
            ),
            path,
        ).unwrap();
        let out = timing(&frames, 100.0, 300.0).unwrap();
        assert_eq!(out.allocation_oom, [Some(0), Some(3), Some(5), Some(1), Some(2)]);
        assert_eq!(out.reclaimed_bytes, [Some(300), Some(0), Some(4), Some(9), None, None, None, None]);

        let legacy = parse_frames("elapsed_ms,frame_ms\n100,100\n", path).unwrap();
        let out = timing(&legacy, 0.0, 100.0).unwrap();
        assert_eq!(out.allocation_oom, [None; ALLOCATION_OOM_COLUMNS.len()]);
        assert_eq!(out.reclaimed_bytes, [None; RECLAIM_BYTES_COLUMNS.len()]);

        let legacy = parse_frames(
            "elapsed_ms,frame_ms,allocation_oom_no_retry,allocation_oom_recovered,allocation_oom_retry_failed,sweep_idle_pool_bytes,oom_idle_pool_bytes\n100,100,1,2,3,7,11\n",
            path,
        ).unwrap();
        let out = timing(&legacy, 0.0, 100.0).unwrap();
        assert_eq!(out.reclaimed_bytes, [Some(7), Some(11), None, None, None, None, None, None]);
        assert_eq!(out.allocation_oom, [Some(1), Some(2), Some(3), None, None]);
    }

    #[test]
    fn memory_uses_available_samples_and_preserves_real_zeroes() {
        let text = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,idle_snapshots_bytes\n",
            "0,300,400,90,7,0,9,0,0,2\n",
            "1000,200,300,,10,0,9,1,0,4\n",
            "2000,,99,,12,2,,1,1,3\n",
            "3000,20,40,999,99,3,5,1,1,99\n",
        );
        let out = parse_memory(text, 1000.0, 2000.0).unwrap();
        assert_eq!((out.samples, out.pressured, out.critical), (2, 2, 1));
        assert_eq!(
            (out.local_budget.above_budget, out.local_budget.count),
            (1, 1)
        );
        assert_eq!(out.shared_budget.count, 0);
        assert_eq!(
            (out.min_ram, out.min_commit, out.peak_private),
            (Some(200), Some(99), None)
        );
        assert_eq!(out.peak_shared, Some(2));
        assert_eq!(out.peak_working_set, None);
        assert_eq!(out.cpu.mean(), None);
        assert_eq!(out.peak_system_commit, None);
        assert_eq!(out.min_system_commit_limit, None);
        assert_eq!(out.min_system_commit_headroom, None);
        assert_eq!(out.min_dxgi_local_budget, None);
        assert_eq!(out.min_effective_local_budget, Some(9));
        assert_eq!(out.min_dxgi_shared_budget, None);
        assert_eq!(out.peak_pools, [None, Some(4), None, None, None, None]);
        assert_eq!(out.peak_tile_heap, None);
        assert_eq!(out.peak_mapped_tiles, None);
        assert_eq!(
            parse_memory(text, 1000.0, 1000.0).unwrap().peak_shared,
            Some(0)
        );
    }

    #[test]
    fn process_cpu_uses_complete_intervals_and_weights_by_duration() {
        let capture = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,process_cpu_pct,process_cpu_interval_ms\n",
            "0,,,,,,,0,0,,\n",
            "1000,,,,,,,0,0,80,1000\n",
            "2000,,,,,,,0,0,20,1000\n",
            "3000,,,,,,,0,0,,\n",
            "5000,,,,,,,0,0,40,3000\n",
            "6000,,,,,,,0,0,0,1000\n",
        );
        let cpu = parse_memory(capture, 1000.0, 5000.0).unwrap().cpu;
        assert_eq!((cpu.mean(), cpu.peak, cpu.covered_ms), (Some(35.0), Some(40.0), 4000.0));
        let cpu = parse_memory(capture, 2001.0, 5000.0).unwrap().cpu;
        assert_eq!((cpu.mean(), cpu.peak), (None, None));
        let cpu = parse_memory(capture, 5000.0, 6000.0).unwrap().cpu;
        assert_eq!((cpu.mean(), cpu.peak), (Some(0.0), Some(0.0)));
    }

    #[test]
    fn system_commit_headroom_uses_paired_samples_in_the_window() {
        let capture = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,system_commit_used_bytes,system_commit_limit_bytes\n",
            "0,,1,,,,,0,0,900,900\n",
            "1000,,20,,,,,0,0,300,600\n",
            "1500,,50,,,,,0,0,350,500\n",
            "1750,,50,,,,,0,0,400,\n",
            "2000,,30,,,,,0,0,,450\n",
            "3000,,1,,,,,0,0,850,850\n",
        );
        let out = parse_memory(capture, 1000.0, 2000.0).unwrap();
        assert_eq!(out.min_commit, Some(20));
        assert_eq!(out.peak_system_commit, Some(400));
        assert_eq!(out.min_system_commit_limit, Some(450));
        assert_eq!(out.min_system_commit_headroom, Some(150));
    }

    #[test]
    fn working_set_and_reported_budgets_use_the_selected_memory_samples() {
        let capture = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,process_working_set_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,dxgi_local_budget_bytes,effective_local_budget_bytes,dxgi_shared_budget_bytes,pressure,critical\n",
            "0,,,,9000,3,3,100,90,20,0,0\n",
            "1000,,,,500,3,0,400,350,0,0,0\n",
            "1500,,,,600,3,3,300,250,200,0,0\n",
            "2000,,,,,3,3,350,250,150,0,0\n",
            "2500,,,,9000,3,3,100,90,20,0,0\n",
        );
        let out = parse_memory(capture, 1000.0, 2000.0).unwrap();
        assert_eq!(out.peak_working_set, Some(600));
        assert_eq!(out.min_dxgi_local_budget, Some(300));
        assert_eq!(out.min_effective_local_budget, Some(250));
        assert_eq!(out.min_dxgi_shared_budget, Some(150));
        assert_eq!(out.shared_budget.count, 2);
    }

    #[test]
    fn tile_heap_and_mapping_peaks_are_reported_separately() {
        let capture = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,tile_heap_bytes,mapped_tile_bytes\n",
            "0,,,,,,,0,0,300,150\n",
            "1000,,,,,,,0,0,0,0\n",
            "1500,,,,,,,0,0,128,16\n",
            "2000,,,,,,,0,0,64,32\n",
        );
        let out = parse_memory(capture, 1000.0, 2000.0).unwrap();
        assert_eq!(out.peak_tile_heap, Some(128));
        assert_eq!(out.peak_mapped_tiles, Some(32));
        let empty = parse_memory(capture, 1000.0, 1000.0).unwrap();
        assert_eq!(empty.peak_tile_heap, Some(0));
        assert_eq!(empty.peak_mapped_tiles, Some(0));
    }

    #[test]
    fn attached_snapshot_peak_is_independent_of_idle_and_optional() {
        let legacy = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,idle_snapshots_bytes\n",
            "1000,,,,,,,0,0,64\n",
        );
        let current = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,idle_snapshots_bytes,attached_snapshot_bytes\n",
            "0,,,,,,,0,0,900,999\n",
            "1000,,,,,,,0,0,64,0\n",
            "1500,,,,,,,0,0,32,128\n",
            "2000,,,,,,,0,0,96,\n",
        );
        let old = parse_memory(legacy, 1000.0, 2000.0).unwrap();
        assert_eq!(old.peak_pools[1], Some(64));
        assert_eq!(old.peak_attached_snapshots, None);
        let new = parse_memory(current, 1000.0, 2000.0).unwrap();
        assert_eq!(new.peak_pools[1], Some(96));
        assert_eq!(new.peak_attached_snapshots, Some(128));
        assert_eq!(
            parse_memory(current, 1000.0, 1000.0).unwrap().peak_attached_snapshots,
            Some(0)
        );
    }

    #[test]
    fn preallocated_buffer_peaks_only_use_samples_in_the_window() {
        let capture = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,pressure,critical,idle_ahead_shared_bytes,idle_ahead_card_bytes\n",
            "0,,,,,,,0,0,1048576,1048576\n",
            "1000,,,,,,,1,0,65536,0\n",
            "2000,,,,,,,1,0,131072,0\n",
        );
        let stats = parse_memory(capture, 1000.0, 2000.0).unwrap();
        assert_eq!(stats.peak_pools[4..], [Some(131072), Some(0)]);
    }

    #[test]
    fn shared_budget_uses_only_paired_samples_in_the_interval() {
        let capture = concat!(
            "elapsed_ms,physical_available_bytes,commit_available_bytes,process_private_commit_bytes,dxgi_local_used_bytes,dxgi_shared_used_bytes,dxgi_shared_budget_bytes,effective_local_budget_bytes,pressure,critical\n",
            "0,,,,1,12,10,2,0,0\n",
            "1000,,,,1,12,10,2,0,0\n",
            "2000,,,,3,8,8,2,0,0\n",
            "3000,,,,1,0,0,2,0,0\n",
            "4000,,,,1,8,,2,0,0\n",
            "5000,,,,1,,8,2,0,0\n",
            "6000,,,,1,9,8,2,0,0\n",
        );
        let out = parse_memory(capture, 1000.0, 5000.0).unwrap();
        assert_eq!(
            (out.shared_budget.above_budget, out.shared_budget.count),
            (1, 2)
        );
        assert_eq!(
            (out.local_budget.above_budget, out.local_budget.count),
            (1, 5)
        );
    }

    #[test]
    fn malformed_values_fail_instead_of_skewing_percentiles() {
        assert!(Csv::parse("a,b\n1\n").is_err());
        assert_eq!(
            Csv::parse("a,b\n1,2\n3").unwrap().rows,
            vec![vec!["1", "2"]]
        );
        assert_eq!(Csv::parse("a,b\n1,2").unwrap().rows, vec![vec!["1", "2"]]);
        assert!(milliseconds("NaN").is_err());
        assert!(milliseconds("-1").is_err());
    }
}
