use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::PresentResult;
use super::fence::WAIT_COLUMNS;

const FRAME_EVIDENCE_COLUMNS: &str = "runtime_frame,utc_unix_ms,texture_card_deferrals,texture_staging_deferrals,texture_fingerprint_changes,texture_uploads_queued,fsr_prepare_failures,fsr_callback_successes,fsr_callback_failures,fsr_active";
#[derive(Default)]
pub(super) struct MemorySample {
    pub(super) ram_and_commit: Option<[u64; 2]>,
    pub(super) process_memory: [Option<u64>; 2],
    pub(super) process_cpu: Option<(u64, u32)>,
    pub(super) system_commit: Option<[u64; 2]>,
    pub(super) video_memory: [Option<u64>; 5],
    pub(super) staging: u64,
    pub(super) idle_snapshots: u64,
    pub(super) attached_snapshots: u64,
    pub(super) list_uploads: u64,
    pub(super) scratch: u64,
    pub(super) ahead_bytes: [u64; 2],
    pub(super) tile_heap_bytes: u64,
    pub(super) mapped_tile_bytes: u64,
    pub(super) texture_pool: Option<[u64; 4]>,
    /// Due slots, age of the oldest upload, and cumulative DXGI denials and pool reuse hits/misses.
    pub(super) texture_admission: [u64; 5],
    pub(super) shared_texture_pool: Option<[u64; 4]>,
    pub(super) shared_texture_payload: [u64; 2],
    pub(super) list_memory: [u64; 3],
    pub(super) flight_lists: Option<[usize; 2]>,
    pub(super) idle_lists: Option<usize>,
    pub(super) list_creations: [u64; 2],
    pub(super) cached_alias_buffer_bytes: Option<u64>,
    pub(super) pressured: bool,
    pub(super) critical: bool,
}

struct MemoryLog {
    file: BufWriter<File>,
    next_sample: Instant,
    previous_cpu: Option<(f64, u64)>,
}

impl MemoryLog {
    fn create(frame_path: &Path, start: Instant) -> io::Result<Self> {
        let mut name = frame_path.file_stem().unwrap_or_default().to_os_string();
        name.push("-memory.csv");
        let path = frame_path.with_file_name(name);
        let mut file = BufWriter::new(File::create_new(path)?);
        writeln!(
            file,
            concat!(
                "frame,elapsed_ms,physical_available_bytes,commit_available_bytes,process_working_set_bytes,process_private_commit_bytes,dxgi_local_budget_bytes,dxgi_local_used_bytes,dxgi_shared_budget_bytes,dxgi_shared_used_bytes,effective_local_budget_bytes,texture_staging_bytes,idle_snapshots_bytes,idle_list_uploads_bytes,idle_scratch_bytes,pressure,critical,idle_ahead_shared_bytes,idle_ahead_card_bytes,system_commit_used_bytes,system_commit_limit_bytes,tile_heap_bytes,mapped_tile_bytes,attached_snapshot_bytes,texture_pool_backing_bytes,texture_pool_resting_bytes,texture_pool_free_bytes,texture_pool_largest_free_bytes,cached_alias_buffer_bytes,process_cpu_pct,process_cpu_interval_ms,",
                "texture_slots_due,texture_oldest_unuploaded_frames,texture_dxgi_denials_total,texture_pool_reuse_hits_total,texture_pool_reuse_misses_total,",
                "shared_texture_pool_backing_bytes,shared_texture_pool_resting_bytes,shared_texture_pool_free_bytes,shared_texture_pool_largest_free_bytes,",
                "shared_texture_live_payload_bytes,shared_texture_created_payload_bytes_total,",
                "live_host_command_lists,live_list_scratch_bytes,live_list_upload_bytes,",
                "in_flight_host_list_references,landed_host_lists,idle_host_lists,host_list_creations_total,prelude_creations_total,runtime_frame,utc_unix_ms"
            )
        )?;
        Ok(Self {
            file,
            next_sample: start,
            previous_cpu: None,
        })
    }

    fn sample(&mut self, frame: u64, elapsed: f64, memory: MemorySample, timeline: [u64; 2]) -> io::Result<()> {
        write!(self.file, "{frame},{elapsed:.3}")?;
        let values = [
            memory.ram_and_commit.map_or([None; 2], |v| v.map(Some)),
            memory.process_memory,
        ];
        for value in values.into_iter().flatten().chain(memory.video_memory) {
            write!(self.file, ",")?;
            if let Some(value) = value {
                write!(self.file, "{value}")?;
            }
        }
        write!(
            self.file,
            ",{},{},{},{},{},{},{},{}",
            memory.staging,
            memory.idle_snapshots,
            memory.list_uploads,
            memory.scratch,
            u8::from(memory.pressured),
            u8::from(memory.critical),
            memory.ahead_bytes[0],
            memory.ahead_bytes[1]
        )?;
        if let Some([used, limit]) = memory.system_commit {
            write!(self.file, ",{used},{limit}")?;
        } else {
            write!(self.file, ",,")?;
        }
        write!(self.file, ",{},{},{}", memory.tile_heap_bytes, memory.mapped_tile_bytes, memory.attached_snapshots)?;
        if let Some([backing, resting, free, largest]) = memory.texture_pool {
            write!(self.file, ",{backing},{resting},{free},{largest}")?;
        } else {
            write!(self.file, ",,,,")?;
        }
        write!(self.file, ",")?;
        if let Some(bytes) = memory.cached_alias_buffer_bytes {
            write!(self.file, "{bytes}")?;
        }
        write!(self.file, ",")?;
        if let Some((ticks, processors)) = memory.process_cpu
            && let Some((before_ms, before_ticks)) = self.previous_cpu.replace((elapsed, ticks))
            && let Some(delta) = ticks.checked_sub(before_ticks)
            && elapsed > before_ms
        {
            let interval = elapsed - before_ms;
            let percent = (delta as f64 / (interval * 100.0 * f64::from(processors))).min(100.0);
            write!(self.file, "{percent:.2},{interval:.3}")?;
        } else {
            write!(self.file, ",")?;
        }
        let [due, oldest, denials, hits, misses] = memory.texture_admission;
        write!(self.file, ",{due},{oldest},{denials},{hits},{misses}")?;
        if let Some([backing, resting, free, largest]) = memory.shared_texture_pool {
            write!(self.file, ",{backing},{resting},{free},{largest}")?;
        } else {
            write!(self.file, ",,,,")?;
        }
        let [live, created] = memory.shared_texture_payload;
        write!(self.file, ",{live},{created}")?;
        let [lists, scratch, uploads] = memory.list_memory;
        write!(self.file, ",{lists},{scratch},{uploads}")?;
        let [flying, landed] = memory.flight_lists.map_or([None; 2], |values| values.map(Some));
        for value in [flying, landed, memory.idle_lists] {
            write!(self.file, ",")?;
            if let Some(value) = value {
                write!(self.file, "{value}")?;
            }
        }
        let [lists, preludes] = memory.list_creations;
        let [runtime_frame, utc_unix_ms] = timeline;
        writeln!(self.file, ",{lists},{preludes},{runtime_frame},{utc_unix_ms}")?;
        self.file.flush()
    }
}

pub(super) struct FrameLog {
    file: BufWriter<File>,
    start: Instant,
    last: Instant,
    drawn: u64,
    reclaim: ReclaimSample,
    hardware: [String; 5],
    frame: u64,
    last_present_error: Option<windows::core::HRESULT>,
    memory: Option<MemoryLog>,
}

#[derive(Default)]
pub(super) struct ReclaimSample {
    pub(super) urgent_sweeps: u64,
    pub(super) shared_texture_bytes: u64,
    pub(super) sweep_us: u64,
    pub(super) sweep_settle_us: u64,
    pub(super) allocation_reclaim_us: u64,
    pub(super) fence_wait_us: [u64; WAIT_COLUMNS.len()],
    // No retry, local success/failure, then concurrent success/failure.
    pub(super) allocation_oom: [u64; 5],
    pub(super) sweep_idle_pool_bytes: u64,
    pub(super) oom_idle_pool_bytes: u64,
    pub(super) sweep_copy_pool_bytes: u64,
    pub(super) oom_copy_pool_bytes: u64,
    pub(super) texture_refresh_deferred: u64,
    pub(super) texture_refresh_short: u64,
    pub(super) local_texture_heaps_created: u64,
    pub(super) sampled_texture_commits: u64,
    pub(super) texture_sweep_activity: [u64; 3],
    pub(super) texture_sweep_bytes: [u64; 4],
    pub(super) staging_lock: [u64; 9],
    pub(super) dropped_commands: u64,
    pub(super) dropped_indirect: u64,
    pub(super) omitted_pipeline_requests: u64,
    pub(super) pipeline_activity: [u64; 4],
    pub(super) runtime_frame: u64,
    pub(super) utc_unix_ms: u64,
    pub(super) texture_events: [u64; 4],
    pub(super) fsr: [u64; 4],
}

pub(super) fn timing_start() -> Option<Instant> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    ENABLED
        .get_or_init(|| std::env::var_os("SIXSEVEN_BENCH_CSV").is_some())
        .then(Instant::now)
}

fn sample_reclaim() -> ReclaimSample {
    ReclaimSample {
        texture_events: [
            crate::draw::TEXTURE_CARD_DEFERRALS.load(Relaxed),
            crate::draw::TEXTURE_STAGING_DEFERRALS.load(Relaxed),
            crate::draw::HEAP_TEXTURES_RECHECKED[1].load(Relaxed),
            crate::draw::HEAP_TEXTURES.load(Relaxed),
        ],
        fsr: crate::streamline::fsr::telemetry(),
        ..super::sample_frame_reclaim()
    }
}

impl FrameLog {
    pub(super) fn open(
        now: Instant,
        drawn: u64,
        adapter_info: Option<(&str, u64)>,
    ) -> Option<Self> {
        let path = std::env::var_os("SIXSEVEN_BENCH_CSV")?;
        let path = Path::new(&path);
        let cpu_model = std::env::var("SIXSEVEN_BENCH_CPU_MODEL").unwrap_or_default();
        let ram = std::env::var("SIXSEVEN_BENCH_RAM_GIB").unwrap_or_default();
        let windows_build = std::env::var("SIXSEVEN_BENCH_WINDOWS_BUILD").unwrap_or_default();
        let dedicated = adapter_info.map(|(_, mib)| mib.to_string()).unwrap_or_default();
        let gpu_model = adapter_info.map_or("", |(name, _)| name);
        Self::create(path, now, drawn, sample_reclaim(), [&cpu_model, gpu_model, &dedicated, &ram, &windows_build])
            .inspect_err(|error| {
                tracing::warn!(path = %path.display(), %error, "cannot create frame CSV");
            })
            .ok()
    }

    fn create(
        path: &Path,
        now: Instant,
        drawn: u64,
        reclaim: ReclaimSample,
        hardware: [&str; 5],
    ) -> io::Result<Self> {
        let mut file = BufWriter::new(File::create_new(path)?);
        write!(
            file,
            "frame,elapsed_ms,frame_ms,draws,urgent_memory_sweeps,shared_texture_retired_bytes,memory_sweep_us,checked_fence_wait_us,allocation_oom_no_retry,allocation_oom_recovered,allocation_oom_retry_failed,sweep_idle_pool_bytes,oom_idle_pool_bytes,sweep_copy_pool_bytes,oom_copy_pool_bytes,allocation_oom_concurrent_recovered,allocation_oom_concurrent_failed,memory_sweep_settle_us,texture_refresh_deferred,texture_refresh_short,dropped_commands,dropped_indirect,omitted_pipeline_requests,local_texture_heaps_created,sampled_texture_commits,local_texture_sweep_candidates,local_texture_sweep_visited,shared_texture_sweep_visited,local_texture_sweep_target_bytes,local_texture_sweep_retired_bytes,shared_texture_sweep_target_bytes,shared_texture_sweep_retired_bytes,present_outcome,present_hresult,present_retried,texture_staging_hits,texture_staging_misses,texture_staging_pooled,texture_staging_dedicated,texture_staging_wait_ns,texture_staging_hit_hold_ns,texture_staging_pooled_hold_ns,texture_staging_dedicated_hold_ns,texture_staging_unbacked_hold_ns,cpu_model,gpu_model,gpu_dedicated_mib,ram_gib,windows_build,allocation_reclaim_us"
        )?;
        for column in WAIT_COLUMNS {
            write!(file, ",{column}")?;
        }
        writeln!(file, ",gpu_queue_idle_us,gpu_queue_idle_during_submit_us,prelude_pool_hits,texture_commit_deferrals,{FRAME_EVIDENCE_COLUMNS}")?;
        let memory = MemoryLog::create(path, now)
            .inspect_err(
                |error| tracing::warn!(%error, "cannot create memory CSV next to frame CSV"),
            )
            .ok();
        Ok(Self {
            file,
            start: now,
            last: now,
            drawn,
            reclaim,
            // Keep labels on one row and compatible with the numeric CSV reader.
            hardware: hardware.map(|model| model.trim().replace([',', '\r', '\n', '"'], " ")),
            frame: 0,
            last_present_error: None,
            memory,
        })
    }

    pub(super) fn record(&mut self, now: Instant, present: PresentResult, runtime_frame: u64) -> io::Result<()> {
        let utc_unix_ms = SystemTime::now().duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        let sample = ReclaimSample { runtime_frame, utc_unix_ms, ..sample_reclaim() };
        self.present(now, crate::draw::drawn(), present, sample, super::sample_frame_memory)
    }

    fn present(
        &mut self,
        now: Instant,
        drawn: u64,
        present: PresentResult,
        reclaim: ReclaimSample,
        memory_sample: impl FnOnce() -> MemorySample,
    ) -> io::Result<()> {
        self.frame += 1;
        let elapsed = now.duration_since(self.start).as_secs_f64() * 1000.0;
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        let completed_sweeps = reclaim
            .urgent_sweeps
            .saturating_sub(self.reclaim.urgent_sweeps);
        let retired_bytes = reclaim
            .shared_texture_bytes
            .saturating_sub(self.reclaim.shared_texture_bytes);
        let sweep_us = reclaim.sweep_us.saturating_sub(self.reclaim.sweep_us);
        let sweep_settle_us = reclaim
            .sweep_settle_us
            .saturating_sub(self.reclaim.sweep_settle_us);
        let allocation_reclaim_us = reclaim
            .allocation_reclaim_us
            .saturating_sub(self.reclaim.allocation_reclaim_us);
        let fence_waits: [u64; WAIT_COLUMNS.len()] = std::array::from_fn(|i| {
            reclaim.fence_wait_us[i].saturating_sub(self.reclaim.fence_wait_us[i])
        });
        let fence_wait_us = fence_waits.iter().sum::<u64>();
        let [no_retry, local_recovered, local_failed, concurrent_recovered, concurrent_failed] = std::array::from_fn(|i| {
            reclaim.allocation_oom[i].saturating_sub(self.reclaim.allocation_oom[i])
        });
        let recovered = local_recovered.saturating_add(concurrent_recovered);
        let retry_failed = local_failed.saturating_add(concurrent_failed);
        let sweep_idle_bytes = reclaim
            .sweep_idle_pool_bytes
            .saturating_sub(self.reclaim.sweep_idle_pool_bytes);
        let oom_idle_bytes = reclaim
            .oom_idle_pool_bytes
            .saturating_sub(self.reclaim.oom_idle_pool_bytes);
        let sweep_copy_bytes = reclaim
            .sweep_copy_pool_bytes
            .saturating_sub(self.reclaim.sweep_copy_pool_bytes);
        let oom_copy_bytes = reclaim
            .oom_copy_pool_bytes
            .saturating_sub(self.reclaim.oom_copy_pool_bytes);
        let refresh_deferred = reclaim.texture_refresh_deferred.saturating_sub(self.reclaim.texture_refresh_deferred);
        let refresh_short = reclaim.texture_refresh_short.saturating_sub(self.reclaim.texture_refresh_short);
        let dropped = reclaim.dropped_commands.saturating_sub(self.reclaim.dropped_commands);
        let indirect = reclaim.dropped_indirect.saturating_sub(self.reclaim.dropped_indirect);
        let omitted = reclaim.omitted_pipeline_requests.saturating_sub(self.reclaim.omitted_pipeline_requests);
        let new_local_heaps = reclaim.local_texture_heaps_created.saturating_sub(self.reclaim.local_texture_heaps_created);
        let sampled_commits = reclaim.sampled_texture_commits.saturating_sub(self.reclaim.sampled_texture_commits);
        let [local_candidates, local_visited, shared_visited] = std::array::from_fn(|i| {
            reclaim.texture_sweep_activity[i].saturating_sub(self.reclaim.texture_sweep_activity[i])
        });
        let [local_target, local_retired, shared_target, shared_retired] = std::array::from_fn(|i| {
            reclaim.texture_sweep_bytes[i].saturating_sub(self.reclaim.texture_sweep_bytes[i])
        });
        write!(
            self.file,
            "{},{elapsed:.3},{ms:.3},{},{completed_sweeps},{retired_bytes},{sweep_us},{fence_wait_us},{no_retry},{recovered},{retry_failed},{sweep_idle_bytes},{oom_idle_bytes},{sweep_copy_bytes},{oom_copy_bytes},{concurrent_recovered},{concurrent_failed},{sweep_settle_us},{refresh_deferred},{refresh_short},{dropped},{indirect},{omitted},{new_local_heaps},{sampled_commits},{local_candidates},{local_visited},{shared_visited},{local_target},{local_retired},{shared_target},{shared_retired},{}",
            self.frame,
            drawn.saturating_sub(self.drawn),
            present.outcome()
        )?;
        if let Some(status) = present.status {
            write!(self.file, ",{:#010x},{}", status.0 as u32, u8::from(present.retried))?;
        } else {
            write!(self.file, ",,0")?;
        }
        let [hits, misses, pooled, dedicated, wait_ns, hit_hold_ns, pooled_hold_ns, dedicated_hold_ns, unbacked_hold_ns] = std::array::from_fn(|i| {
            reclaim.staging_lock[i].saturating_sub(self.reclaim.staging_lock[i])
        });
        let [cpu, gpu, dedicated_mib, ram, windows_build] = if self.frame == 1 {
            self.hardware.each_ref().map(String::as_str)
        } else {
            [""; 5]
        };
        write!(self.file, ",{hits},{misses},{pooled},{dedicated},{wait_ns},{hit_hold_ns},{pooled_hold_ns},{dedicated_hold_ns},{unbacked_hold_ns},{cpu},{gpu},{dedicated_mib},{ram},{windows_build},{allocation_reclaim_us}")?;
        for waited in fence_waits {
            write!(self.file, ",{waited}")?;
        }
        for (total, previous) in reclaim.pipeline_activity.iter().zip(self.reclaim.pipeline_activity) {
            write!(self.file, ",{}", total.saturating_sub(previous))?;
        }
        write!(self.file, ",{},{}", reclaim.runtime_frame, reclaim.utc_unix_ms)?;
        for (total, previous) in reclaim.texture_events.iter().zip(self.reclaim.texture_events) {
            write!(self.file, ",{}", total.saturating_sub(previous))?;
        }
        for (total, previous) in reclaim.fsr[..3].iter().zip(self.reclaim.fsr) {
            write!(self.file, ",{}", total.saturating_sub(previous))?;
        }
        writeln!(self.file, ",{}", reclaim.fsr[3])?;
        let sample_due = self
            .memory
            .as_ref()
            .is_some_and(|memory| now >= memory.next_sample);
        let present_error = present.status.filter(|status| status.is_err());
        let new_present_error = present_error.is_some() && present_error != self.last_present_error;
        self.last_present_error = present_error;
        if sample_due
            || self.frame == 1
            || completed_sweeps != 0
            || retired_bytes != 0
            || no_retry != 0
            || recovered != 0
            || retry_failed != 0
            || new_present_error
            || self.frame.is_multiple_of(16)
        {
            self.file.flush()?;
        }
        if let Some(memory) = &mut self.memory
            && sample_due
        {
            memory.next_sample = now + Duration::from_secs(1);
            if let Err(error) = memory.sample(self.frame, elapsed, memory_sample(), [reclaim.runtime_frame, reclaim.utc_unix_ms]) {
                tracing::warn!(%error, "stopped writing memory CSV");
                self.memory = None;
            }
        }
        self.last = now;
        self.drawn = drawn;
        self.reclaim = reclaim;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn csv_records_intervals_and_draw_deltas_without_replacing_a_capture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frames.csv");
        let start = Instant::now();
        let mut log = FrameLog::create(
            &path,
            start,
            10,
            ReclaimSample {
                urgent_sweeps: 4,
                shared_texture_bytes: 10,
                sweep_us: 1000,
                fence_wait_us: [1000, 0, 0, 0, 0, 0, 0, 0, 0],
                sweep_settle_us: 100,
                allocation_reclaim_us: 50,
                allocation_oom: [1, 1, 1, 5, 7],
                sweep_idle_pool_bytes: 200,
                oom_idle_pool_bytes: 100,
                sweep_copy_pool_bytes: 300,
                oom_copy_pool_bytes: 400,
                texture_refresh_deferred: 30,
                texture_refresh_short: 20,
                dropped_commands: 100,
                dropped_indirect: 50,
                omitted_pipeline_requests: 10,
                local_texture_heaps_created: 9,
                sampled_texture_commits: 20,
                texture_sweep_activity: [2, 1, 0],
                texture_sweep_bytes: [80, 60, 0, 0],
                staging_lock: [0; 9],
                pipeline_activity: [0; 4],
                ..ReclaimSample::default()
            },
            ["Core i7-9700K", "RTX 3070 Ti, Example", "8192", "31.92", "26100"],
        )
        .unwrap();
        log.present(
            start + Duration::from_millis(12),
            14,
            PresentResult { status: Some(windows::Win32::Foundation::S_OK), retried: true },
            ReclaimSample {
                urgent_sweeps: 4,
                shared_texture_bytes: 10,
                sweep_us: 1000,
                fence_wait_us: [1060, 40, 0, 0, 0, 0, 0, 0, 0],
                sweep_settle_us: 100,
                allocation_reclaim_us: 50,
                allocation_oom: [1, 1, 1, 5, 7],
                sweep_idle_pool_bytes: 200,
                oom_idle_pool_bytes: 100,
                sweep_copy_pool_bytes: 300,
                oom_copy_pool_bytes: 400,
                texture_refresh_deferred: 30,
                texture_refresh_short: 20,
                dropped_commands: 100,
                dropped_indirect: 51,
                omitted_pipeline_requests: 10,
                local_texture_heaps_created: 9,
                sampled_texture_commits: 20,
                texture_sweep_activity: [2, 1, 0],
                texture_sweep_bytes: [80, 60, 0, 0],
                staging_lock: [0; 9],
                pipeline_activity: [0; 4],
                runtime_frame: 600,
                utc_unix_ms: 1_797_000_000_001,
                texture_events: [1, 2, 3, 4],
                fsr: [5, 6, 7, 1],
            },
            MemorySample::default,
        )
        .unwrap();
        log.present(
            start + Duration::from_millis(27),
            19,
            PresentResult::default(),
            ReclaimSample {
                urgent_sweeps: 6,
                shared_texture_bytes: 10,
                sweep_us: 1320,
                fence_wait_us: [1060, 540, 0, 0, 0, 0, 0, 0, 0],
                sweep_settle_us: 180,
                allocation_reclaim_us: 175,
                allocation_oom: [1, 2, 1, 6, 7],
                sweep_idle_pool_bytes: 1200,
                oom_idle_pool_bytes: 110,
                sweep_copy_pool_bytes: 350,
                oom_copy_pool_bytes: 400,
                texture_refresh_deferred: 33,
                texture_refresh_short: 20,
                dropped_commands: 103,
                dropped_indirect: 53,
                omitted_pipeline_requests: 14,
                local_texture_heaps_created: 11,
                sampled_texture_commits: 20,
                texture_sweep_activity: [19, 5, 3],
                texture_sweep_bytes: [1104, 760, 512, 0],
                staging_lock: [8, 5, 2, 1, 600, 400, 700, 200, 100],
                pipeline_activity: [0; 4],
                ..ReclaimSample::default()
            },
            || panic!("sampled before the interval"),
        )
        .unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("2,27.000,15.000,5,2,0")
        );
        log.present(
            start + Duration::from_millis(30),
            19,
            PresentResult { status: Some(windows::Win32::Foundation::DXGI_STATUS_OCCLUDED), retried: false },
            ReclaimSample {
                urgent_sweeps: 6,
                shared_texture_bytes: 73,
                sweep_us: 1320,
                fence_wait_us: [1060, 540, 0, 0, 0, 0, 0, 0, 0],
                sweep_settle_us: 180,
                allocation_reclaim_us: 175,
                allocation_oom: [3, 2, 2, 6, 8],
                sweep_idle_pool_bytes: 1200,
                oom_idle_pool_bytes: 610,
                sweep_copy_pool_bytes: 350,
                oom_copy_pool_bytes: 610,
                texture_refresh_deferred: 33,
                texture_refresh_short: 22,
                dropped_commands: 107,
                dropped_indirect: 53,
                omitted_pipeline_requests: 15,
                local_texture_heaps_created: 11,
                sampled_texture_commits: 24,
                texture_sweep_activity: [19, 5, 4],
                texture_sweep_bytes: [1104, 760, 768, 63],
                staging_lock: [9, 7, 2, 2, 1400, 480, 700, 2800, 500],
                pipeline_activity: [0; 4],
                ..ReclaimSample::default()
            },
            || panic!("sampled before the interval"),
        )
        .unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("3,30.000,3.000,0,0,63")
        );
        drop(log);
        assert!(FrameLog::create(&path, start, 10, ReclaimSample::default(), [""; 5]).is_err());
        let csv = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            csv,
            concat!(
                "frame,elapsed_ms,frame_ms,draws,urgent_memory_sweeps,shared_texture_retired_bytes,memory_sweep_us,checked_fence_wait_us,allocation_oom_no_retry,allocation_oom_recovered,allocation_oom_retry_failed,sweep_idle_pool_bytes,oom_idle_pool_bytes,sweep_copy_pool_bytes,oom_copy_pool_bytes,allocation_oom_concurrent_recovered,allocation_oom_concurrent_failed,memory_sweep_settle_us,texture_refresh_deferred,texture_refresh_short,dropped_commands,dropped_indirect,omitted_pipeline_requests,local_texture_heaps_created,sampled_texture_commits,local_texture_sweep_candidates,local_texture_sweep_visited,shared_texture_sweep_visited,local_texture_sweep_target_bytes,local_texture_sweep_retired_bytes,shared_texture_sweep_target_bytes,shared_texture_sweep_retired_bytes,present_outcome,present_hresult,present_retried,texture_staging_hits,texture_staging_misses,texture_staging_pooled,texture_staging_dedicated,texture_staging_wait_ns,texture_staging_hit_hold_ns,texture_staging_pooled_hold_ns,texture_staging_dedicated_hold_ns,texture_staging_unbacked_hold_ns,cpu_model,gpu_model,gpu_dedicated_mib,ram_gib,windows_build,allocation_reclaim_us,fence_mapping_us,fence_relay_landing_us,fence_relay_copy_readback_us,fence_relay_direct_readback_us,fence_shader_readback_us,fence_settle_submissions_us,fence_synchronous_submission_us,fence_texture_upload_us,fence_replay_us,gpu_queue_idle_us,gpu_queue_idle_during_submit_us,prelude_pool_hits,texture_commit_deferrals,runtime_frame,utc_unix_ms,texture_card_deferrals,texture_staging_deferrals,texture_fingerprint_changes,texture_uploads_queued,fsr_prepare_failures,fsr_callback_successes,fsr_callback_failures,fsr_active\n",
                "1,12.000,12.000,4,0,0,0,100,0,0,0,0,0,0,0,0,0,0,0,0,0,1,0,0,0,0,0,0,0,0,0,0,accepted,0x00000000,1,0,0,0,0,0,0,0,0,0,Core i7-9700K,RTX 3070 Ti  Example,8192,31.92,26100,0,60,40,0,0,0,0,0,0,0,0,0,0,0,600,1797000000001,1,2,3,4,5,6,7,1\n",
                "2,27.000,15.000,5,2,0,320,500,0,2,0,1000,10,50,0,1,0,80,3,0,3,2,4,2,0,17,4,3,1024,700,512,0,held,,0,8,5,2,1,600,400,700,200,100,,,,,,125,0,500,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0\n",
                "3,30.000,3.000,0,0,63,0,0,2,0,2,0,500,0,210,0,1,0,0,2,4,0,1,0,4,0,0,1,0,0,256,63,occluded,0x087a0001,0,1,2,0,1,800,80,0,2600,400,,,,,,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0\n"
            )
        );
    }

    #[test]
    fn memory_samples_share_frame_clock_and_distinguish_missing_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frames.csv");
        let start = Instant::now();
        let mut log = FrameLog::create(&path, start, 0, ReclaimSample::default(), [""; 5]).unwrap();
        log.present(start, 0, PresentResult::default(), ReclaimSample {
            runtime_frame: 617,
            utc_unix_ms: 1_797_000_000_011,
            ..ReclaimSample::default()
        }, || MemorySample {
            ram_and_commit: Some([10, 20]),
            process_memory: [Some(5), None],
            process_cpu: Some((2_000_000, 4)),
            system_commit: Some([50, 200]),
            tile_heap_bytes: 67_108_864,
            mapped_tile_bytes: 65_536,
            texture_pool: Some([1024, 0, 512, 256]),
            texture_admission: [21, 42, 9, 4, 3],
            shared_texture_pool: Some([2048, 64, 512, 128]),
            shared_texture_payload: [1024, 4096],
            list_memory: [32, 2048, 4096],
            flight_lists: Some([15, 8]),
            idle_lists: Some(4),
            list_creations: [91, 17],
            cached_alias_buffer_bytes: Some(4096),
            idle_snapshots: 128,
            attached_snapshots: 256,
            video_memory: [Some(100), Some(0), None, None, Some(90)],
            ahead_bytes: [131_072, 65_536],
            pressured: true,
            ..MemorySample::default()
        })
        .unwrap();
        // A crash after the memory row is written must leave its frame on disk.
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("1,0.000,0.000,0")
        );
        log.present(
            start + Duration::from_millis(999),
            0,
            PresentResult::default(),
            ReclaimSample::default(),
            || panic!("sampled early"),
        )
        .unwrap();
        log.present(
            start + Duration::from_secs(1),
            0,
            PresentResult::default(),
            ReclaimSample::default(),
            || MemorySample { process_cpu: Some((22_000_000, 4)), ..MemorySample::default() },
        )
        .unwrap();
        drop(log);
        let text = std::fs::read_to_string(dir.path().join("frames-memory.csv")).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].split(',').count(), 52);
        assert!(lines[0].ends_with(",in_flight_host_list_references,landed_host_lists,idle_host_lists,host_list_creations_total,prelude_creations_total,runtime_frame,utc_unix_ms"));
        assert_eq!(
            lines[1],
            "1,0.000,10,20,5,,100,0,,,90,0,128,0,0,1,0,131072,65536,50,200,67108864,65536,256,1024,0,512,256,4096,,,21,42,9,4,3,2048,64,512,128,1024,4096,32,2048,4096,15,8,4,91,17,617,1797000000011"
        );
        assert_eq!(lines[2].split(',').count(), 52);
        assert!(lines[2].starts_with("3,1000.000,"));
        assert!(lines[2].ends_with(",,,0,0,0,,,,,,50.00,1000.000,0,0,0,0,0,,,,,0,0,0,0,0,,,,0,0,0,0"));
    }

    #[test]
    fn existing_memory_csv_is_preserved_while_frame_log_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frames.csv");
        let memory = dir.path().join("frames-memory.csv");
        std::fs::write(&memory, "prior").unwrap();
        let start = Instant::now();
        let mut log = FrameLog::create(&path, start, 0, ReclaimSample::default(), [""; 5]).unwrap();
        log.present(start, 0, PresentResult::default(), ReclaimSample::default(), || {
            panic!("memory output was unavailable")
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(memory).unwrap(), "prior");
        assert!(
            std::fs::read_to_string(path)
                .unwrap()
                .contains("1,0.000,0.000,0")
        );
    }

    #[test]
    fn records_recovered_allocations_and_new_present_errors_before_drop() {
        use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frames.csv");
        let start = Instant::now();
        let mut log = FrameLog::create(&path, start, 0, ReclaimSample::default(), [""; 5]).unwrap();
        for (index, status) in [None, None, Some(E_FAIL), Some(E_FAIL), Some(E_INVALIDARG)].into_iter().enumerate() {
            log.present(
                start + Duration::from_millis(index as u64),
                0,
                PresentResult { status, retried: false },
                ReclaimSample { allocation_oom: [0, u64::from(index != 0), 0, 0, 0], ..ReclaimSample::default() },
                MemorySample::default,
            )
            .unwrap();
            let captured = std::fs::read_to_string(&path).unwrap();
            let rows = captured.lines().count() - 1;
            assert_eq!(rows, [1, 2, 3, 3, 5][index]);
        }
    }
}
