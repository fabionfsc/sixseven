//! Host-memory admission for speculative texture work and reusable upload storage.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
pub(crate) const HOST_CACHE_PRESSURE_IDLE_MS: u64 = 2_000;
static PRESSURED: AtomicBool = AtomicBool::new(false);
static HOST_BUFFER_PRESSURED: AtomicBool = AtomicBool::new(false);
static HEADROOM: AtomicU64 = AtomicU64::new(u64::MAX);

fn memory_status() -> Option<MEMORYSTATUSEX> {
    // SAFETY: the API initializes the fields of a correctly sized structure.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status)
}

pub(crate) fn available_memory() -> Option<[u64; 2]> {
    memory_status().map(|status| [status.ullAvailPhys, status.ullAvailPageFile])
}

/// A zero budget with nonzero usage is over budget at every threshold.
pub(crate) fn segment_at_or_above(memory: Option<[u64; 2]>, percent: u8) -> Option<bool> {
    let [budget, used] = memory.filter(|&reading| reading != [0, 0])?;
    Some(u128::from(used) * 100 >= u128::from(budget) * u128::from(percent))
}

pub(crate) fn host_buffer_budget(
    memory_is_uma: Option<bool>,
    shared: impl FnOnce() -> Option<[u64; 2]>,
    local: impl FnOnce() -> Option<[u64; 2]>,
) -> Option<[u64; 2]> {
    match memory_is_uma {
        Some(true) => local(),
        Some(false) => shared(),
        None => match shared() {
            // Retain the DXGI heuristic when the architecture query failed.
            Some([0, 0]) => local(),
            reading => reading,
        },
    }
}

fn next_host_buffer_pressure(was: bool, memory: Option<[u64; 2]>) -> bool {
    segment_at_or_above(memory, if was { 75 } else { 85 }).unwrap_or(was)
}

pub(crate) fn refresh_host_buffer_pressure(memory: Option<[u64; 2]>) {
    HOST_BUFFER_PRESSURED.store(next_host_buffer_pressure(host_buffer_pressured(), memory), Ordering::Relaxed);
}

pub(crate) fn host_buffer_pressured() -> bool {
    HOST_BUFFER_PRESSURED.load(Ordering::Relaxed)
}

pub(crate) fn host_cache_idle_ms(memory: Option<[u64; 2]>) -> Option<u64> {
    if segment_at_or_above(memory, 85)? {
        Some(HOST_CACHE_PRESSURE_IDLE_MS)
    } else {
        segment_at_or_above(memory, 75)?.then_some(5_000)
    }
}

// The texture sweep may run for seconds inside a single submitted frame.
static NEXT_COMMIT_SAMPLE: AtomicU64 = AtomicU64::new(0);
static AVAILABLE_COMMIT: AtomicU64 = AtomicU64::new(u64::MAX);
static AVAILABLE_PHYSICAL: AtomicU64 = AtomicU64::new(u64::MAX);
static RETRY_UPLOAD_AT: AtomicU64 = AtomicU64::new(0);
static RECLAIM: ReclaimRequests = ReclaimRequests::new();

struct ReclaimRequests {
    pending: AtomicBool,
    next: AtomicU64,
}

impl ReclaimRequests {
    const fn new() -> Self {
        Self { pending: AtomicBool::new(false), next: AtomicU64::new(0) }
    }

    fn request(&self) {
        self.pending.store(true, Ordering::Release);
    }

    fn due(&self, now: u64) -> bool {
        self.pending.load(Ordering::Acquire) && now >= self.next.load(Ordering::Relaxed)
    }

    /// Only the submission thread, under its lock, consumes requests.
    fn take(&self, now: u64) -> bool {
        if !self.due(now) || !self.pending.swap(false, Ordering::AcqRel) {
            return false;
        }
        self.next.store(now.saturating_add(1000), Ordering::Relaxed);
        true
    }
}

pub(crate) fn allocation_error(error: &windows::core::Error) {
    if error.code() == windows::Win32::Foundation::E_OUTOFMEMORY {
        allocation_oom();
    }
}

pub(crate) fn allocation_oom() {
    let now = crate::host::coarse_ms();
    RETRY_UPLOAD_AT.fetch_max(now.saturating_add(500), Ordering::Relaxed);
    RECLAIM.request();
}

pub(crate) fn take_reclaim_request(now: u64) -> bool {
    RECLAIM.take(now)
}

pub(crate) fn reclaim_requested(now: u64) -> bool {
    RECLAIM.due(now)
}

thread_local! {
    static STAGING_DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn note_staging_deferred() {
    STAGING_DEFERRED.set(true);
}

pub(crate) fn take_staging_deferred() -> bool {
    STAGING_DEFERRED.replace(false)
}

pub(crate) fn upload_refused() -> bool {
    crate::host::coarse_ms() < RETRY_UPLOAD_AT.load(Ordering::Relaxed)
}

fn sample_commit(now: u64) -> u64 {
    let next = NEXT_COMMIT_SAMPLE.load(Ordering::Relaxed);
    if now >= next
        && NEXT_COMMIT_SAMPLE
            .compare_exchange(next, now.saturating_add(32), Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        && let Some(status) = memory_status()
    {
        AVAILABLE_PHYSICAL.store(status.ullAvailPhys, Ordering::Relaxed);
        AVAILABLE_COMMIT.store(status.ullAvailPageFile, Ordering::Relaxed);
    }
    AVAILABLE_COMMIT.load(Ordering::Relaxed)
}

fn has_upload_reserve(commit: u64, bake: bool) -> bool {
    // Keep a protective floor against Rust/game OOM aborts without starving
    // bindless world textures or one-shot ped decoration bakes when steady-state
    // commit headroom sits in the 1-4 GiB range on 32 GiB hosts.
    commit >= if bake { 256 * MIB } else { 512 * MIB }
}

fn has_growth_reserve(total: u64, physical: u64, commit: u64, bytes: u64) -> bool {
    // Charge at least the next 64 KiB for D3D12 buffers and heaps.
    let Some(charge) = bytes.checked_next_multiple_of(64 << 10) else {
        return false;
    };
    // Leave room for the OS working set and for new allocations by the game.
    let physical_reserve = (total / 16).clamp(256 * MIB, 2 * GIB);
    let commit_reserve = (total / 32).clamp(256 * MIB, GIB);
    charge <= physical.saturating_sub(physical_reserve).min(commit.saturating_sub(commit_reserve))
}

/// Keep room for required uploads when speculative staging needs new backing.
/// An unavailable or all-zero sample leaves the RAM and commit checks in charge.
pub(crate) fn staging_fits_segment_budget(memory: Option<[u64; 2]>, bytes: u64) -> bool {
    let Some([budget, used]) = memory.filter(|&reading| reading != [0, 0]) else {
        return true;
    };
    let Some(charge) = bytes.checked_next_multiple_of(64 << 10) else {
        return false;
    };
    let ceiling = u128::from(budget) * 85 / 100;
    u128::from(used) + u128::from(charge) <= ceiling
}

/// Leave commit for game allocations and submissions already in flight while
/// still letting bindless textures and one-shot material bakes upload.
pub(crate) fn admit_texture_pass(bake: bool) -> bool {
    let now = crate::host::coarse_ms();
    if now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) {
        return false;
    }
    has_upload_reserve(sample_commit(now), bake)
}

fn host_growth_memory() -> [u64; 3] {
    memory_status().map_or_else(
        || [16 * GIB, headroom().unwrap_or(u64::MAX), AVAILABLE_COMMIT.load(Ordering::Relaxed)],
        |status| [status.ullTotalPhys, status.ullAvailPhys, status.ullAvailPageFile],
    )
}

/// Checks whether an optional CPU buffer leaves room for the OS and title.
pub(crate) fn host_ram_growth_fits(bytes: u64) -> bool {
    let [total, physical, commit] = host_growth_memory();
    has_growth_reserve(total, physical, commit, bytes)
}

/// Admit growth for speculative uploads and speculative textures backed by host RAM.
/// Reusing a pool slice does not enter here.
pub(crate) fn with_host_growth_budget<T>(bytes: u64, allocate: impl FnOnce() -> Option<T>) -> Option<T> {
    // Serialize the sample and creation across both kinds of texture storage.
    // An old shared sample would let several allocations spend the same room.
    static GROWTH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if upload_refused() {
        return None;
    }
    let _growth = GROWTH.lock().unwrap_or_else(|e| e.into_inner());
    if upload_refused() {
        return None;
    }
    let [total, physical, commit] = host_growth_memory();
    if !has_growth_reserve(total, physical, commit, bytes) {
        static DEFERRED: AtomicU64 = AtomicU64::new(0);
        let count = DEFERRED.fetch_add(1, Ordering::Relaxed) + 1;
        if count.is_power_of_two() {
            tracing::info!(count, bytes, physical, commit, "texture memory growth deferred by host memory pressure");
        }
        return None;
    }
    allocate()
}

/// The budgets of a smaller PC: with 32 GiB of RAM or less, or forced with
/// `SIXSEVEN_RESIDENCY_LIMITED=1` (`=0` forces them off). On a 48 GiB PC with
/// a 12 GB RDNA2 card the driver still lost the device as the world streamed
/// in until these were forced on (Belobug fix loop, iterations 17-18).
pub(crate) fn limited_host_ram() -> bool {
    static LIMITED: OnceLock<bool> = OnceLock::new();
    *LIMITED.get_or_init(|| {
        let forced = std::env::var("SIXSEVEN_RESIDENCY_LIMITED").ok();
        let limited = match forced.as_deref() {
            Some("1") => true,
            Some("0") => false,
            _ => memory_status().is_some_and(|s| s.ullTotalPhys <= 32 * GIB),
        };
        if forced.is_some() {
            tracing::info!(limited, "host-memory budgets of a smaller PC (SIXSEVEN_RESIDENCY_LIMITED)");
        }
        limited
    })
}

pub(crate) fn next_pressure(was: bool, physical: u64, commit: u64) -> bool {
    if was {
        physical < 5 * GIB || commit < 6 * GIB
    } else {
        physical <= 3 * GIB || commit <= 4 * GIB
    }
}

/// Called by the once-per-second submission sweep. A failed sample keeps the last good state.
pub(crate) fn refresh() {
    let Some(status) = memory_status() else { return };
    let (physical, commit) = (status.ullAvailPhys, status.ullAvailPageFile);
    HEADROOM.store(physical.min(commit), Ordering::Relaxed);
    let was = pressured();
    let pressure = next_pressure(was, physical, commit);
    if pressure != was {
        PRESSURED.store(pressure, Ordering::Relaxed);
        if pressure {
            let [idle_snapshots, attached_snapshots] = crate::shadow::snapshot_bytes();
            tracing::warn!(
                pid = std::process::id(),
                frame = crate::frame::current(),
                physical_free_mib = physical >> 20,
                available_commit_mib = commit >> 20,
                buffer_mirror_span_mib = crate::shadow::live_span_bytes() >> 20,
                texture_staging_mib = crate::texture::live_staging_bytes() >> 20,
                spare_scratch_mib = crate::host::ALIVE[4].load(Ordering::Relaxed) >> 20,
                idle_snapshots_mib = idle_snapshots >> 20,
                attached_snapshots_mib = attached_snapshots >> 20,
                idle_list_uploads_mib = crate::host::idle_list_upload_bytes() >> 20,
                game_filled_gpu_texture_mib = crate::resource::KINDS[1].load(Ordering::Relaxed) >> 20,
                "host memory pressure: limiting texture prefetch and idle upload storage"
            );
        } else {
            tracing::info!(physical_free_mib = physical >> 20, available_commit_mib = commit >> 20, "host memory pressure cleared");
        }
    }
}

pub(crate) fn headroom() -> Option<u64> {
    let bytes = HEADROOM.load(Ordering::Relaxed);
    (bytes != u64::MAX).then_some(bytes)
}

pub(crate) fn pressured() -> bool {
    PRESSURED.load(Ordering::Relaxed)
}

/// A hot-path view of critical memory pressure from the last sweep or an
/// immediate allocation failure. The headroom is the lower of RAM and commit.
pub(crate) fn critical_headroom() -> bool {
    upload_refused() || headroom().is_some_and(|bytes| bytes < 1536 * MIB)
}

/// Include a fresh commit sample when deciding whether to start a batch of work.
pub(crate) fn critical_memory() -> bool {
    critical_headroom() || sample_commit(crate::host::coarse_ms()) < 1536 * MIB
}

/// Pipeline workers may run before the first submission sweep.
pub(crate) fn pipeline_memory_pressure() -> (bool, bool) {
    let commit = sample_commit(crate::host::coarse_ms());
    let physical = AVAILABLE_PHYSICAL.load(Ordering::Relaxed);
    let pressure = next_pressure(pressured(), physical, commit);
    let critical = upload_refused() || physical.min(commit) < 1536 * MIB;
    (pressure, critical)
}

/// A soft per-frame admission limit. A single texture can cross it. The
/// queue retains unserved slots so they can be retried on later frames.
pub(crate) fn prefetch_limit(bytes: u64, pressure: bool, critical: bool, limited: bool, staging: u64) -> u64 {
    if critical {
        bytes.min(16 << 20)
    } else if pressure || (limited && staging >= GIB) {
        bytes.min(64 << 20)
    } else {
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_buffer_pressure_uses_the_relevant_segment_and_has_hysteresis() {
        let local = Some([1_000, 950]);
        let sample = |shared| host_buffer_budget(None, || shared, || local);
        assert!(next_host_buffer_pressure(false, sample(Some([0, 0]))));
        assert!(!next_host_buffer_pressure(false, sample(None)));
        assert!(!next_host_buffer_pressure(false, sample(Some([1_000, 849]))));
        assert!(next_host_buffer_pressure(false, sample(Some([1_000, 850]))));
        assert!(next_host_buffer_pressure(true, sample(None)));
        assert!(next_host_buffer_pressure(true, sample(Some([1_000, 750]))));
        assert!(!next_host_buffer_pressure(true, sample(Some([1_000, 749]))));
    }

    #[test]
    fn known_memory_architecture_queries_only_the_backing_segment() {
        let local = || Some([1_000, 950]);
        let skip = || panic!("the other segment must not be queried");
        assert_eq!(host_buffer_budget(Some(true), skip, local), local());
        assert_eq!(host_buffer_budget(Some(true), skip, || None), None);
        assert_eq!(host_buffer_budget(Some(false), || Some([0, 0]), skip), Some([0, 0]));
        assert_eq!(host_buffer_budget(Some(false), || None, skip), None);
    }

    #[test]
    fn host_cache_idle_time_uses_the_budget_of_its_backing_segment() {
        let discrete = |shared| host_cache_idle_ms(host_buffer_budget(Some(false), || shared, || Some([1000, 1100])));
        assert_eq!(discrete(None), None);
        assert_eq!(discrete(Some([0, 0])), None);
        assert_eq!(discrete(Some([0, 10])), Some(HOST_CACHE_PRESSURE_IDLE_MS));
        assert_eq!(discrete(Some([1000, 749])), None);
        assert_eq!(discrete(Some([1000, 750])), Some(5_000));
        assert_eq!(discrete(Some([1000, 849])), Some(5_000));
        assert_eq!(discrete(Some([1000, 850])), Some(2_000));
        assert_eq!(discrete(Some([1000, 1100])), Some(2_000));

        let uma = |local| host_cache_idle_ms(host_buffer_budget(Some(true), || None, || local));
        assert_eq!(uma(None), None);
        assert_eq!(uma(Some([1000, 749])), None);
        assert_eq!(uma(Some([1000, 750])), Some(5_000));
        assert_eq!(uma(Some([1000, 849])), Some(5_000));
        assert_eq!(uma(Some([1000, 850])), Some(2_000));
    }

    #[test]
    fn exhausted_segment_defers_staging_growth_until_budget_returns() {
        let exhausted = Some([0, 10 * MIB]);
        assert!(next_host_buffer_pressure(false, exhausted));
        assert!(next_host_buffer_pressure(true, Some([0, 0])));
        assert!(!staging_fits_segment_budget(exhausted, MIB));
        assert!(staging_fits_segment_budget(Some([0, 0]), MIB));
        let recovered = Some([128 * MIB, 10 * MIB]);
        assert!(!next_host_buffer_pressure(true, recovered));
        assert!(staging_fits_segment_budget(recovered, MIB));
    }

    #[test]
    fn allocation_failures_keep_a_reclaim_pending_during_the_cooldown() {
        let requests = ReclaimRequests::new();
        assert!(!requests.take(100));
        requests.request();
        assert!(requests.take(100));
        for now in [200, 500, 1000, 1099] {
            requests.request();
            assert!(!requests.due(now));
            assert!(!requests.take(now));
        }
        assert!(requests.due(1100));
        assert!(requests.take(1100));
        assert!(!requests.take(5000));
    }

    #[test]
    fn bake_and_lookahead_leave_room_for_live_game_allocations() {
        for (commit, bake, lookahead) in [
            (128 * MIB, false, false),
            (256 * MIB, true, false),
            (512 * MIB, true, true),
            (768 * MIB, true, true),
            (1024 * MIB, true, true),
        ] {
            assert_eq!(has_upload_reserve(commit, true), bake);
            assert_eq!(has_upload_reserve(commit, false), lookahead);
        }
    }

    #[test]
    fn staging_growth_reserves_ram_and_commit_for_the_aligned_allocation() {
        let ram = 16 * GIB;
        assert!(has_growth_reserve(ram, GIB + 64 * MIB, 4 * GIB, 64 * MIB));
        assert!(!has_growth_reserve(ram, GIB + 64 * MIB, 4 * GIB, 64 * MIB + 1));
        assert!(!has_growth_reserve(ram, 4 * GIB, 544 * MIB, 64 * MIB));
        assert!(has_growth_reserve(ram, 4 * GIB, 544 * MIB, 32 * MIB));
        assert!(!has_growth_reserve(ram, 106 * MIB, 14 * GIB, MIB));
        assert!(!has_growth_reserve(ram, u64::MAX, u64::MAX, u64::MAX));
    }

    #[test]
    fn staging_growth_leaves_room_in_the_shared_segment() {
        let budget = 8_000 * MIB;
        let used = 6_736 * MIB;
        let fits = staging_fits_segment_budget;
        assert!(fits(Some([budget, used]), 64 * MIB));
        assert!(!fits(Some([budget, used]), 64 * MIB + 1));
        assert!(!fits(Some([budget, used + MIB]), 64 * MIB));
        assert!(!fits(Some([budget, budget]), MIB));
        assert!(!fits(Some([budget, 0]), u64::MAX));
        assert!(fits(None, 64 * MIB));
    }

    #[test]
    fn staging_growth_uses_the_local_budget_on_uma() {
        let budget = 4_000 * MIB;
        let staging = 64 * MIB;
        let fits = |used| {
            let memory = host_buffer_budget(Some(true), || None, || Some([budget, used]));
            staging_fits_segment_budget(memory, staging)
        };
        assert!(!fits(3_337 * MIB));
        assert!(fits(3_336 * MIB));
        assert!(!fits(budget));
        assert!(staging_fits_segment_budget(None, staging));
    }

    #[test]
    fn growth_reserve_scales_with_host_ram() {
        assert!(has_growth_reserve(8 * GIB, 768 * MIB, 2 * GIB, 64 * MIB));
        assert!(!has_growth_reserve(16 * GIB, 768 * MIB, 2 * GIB, 64 * MIB));
        assert!(has_growth_reserve(64 * GIB, 3 * GIB, 2 * GIB, 64 * MIB));
    }

    #[test]
    fn either_constraint_enters_pressure_and_both_must_recover() {
        assert!(next_pressure(false, 12 * GIB, 4 * GIB));
        assert!(next_pressure(false, 3 * GIB, 16 * GIB));
        assert!(next_pressure(true, 4 * GIB, 7 * GIB));
        assert!(next_pressure(true, 6 * GIB, 5 * GIB));
        assert!(!next_pressure(true, 5 * GIB, 6 * GIB));
        assert!(!next_pressure(false, 4 * GIB, 5 * GIB));
    }

    #[test]
    fn prefetch_respects_existing_budgets_and_resumes_after_recovery() {
        assert_eq!(prefetch_limit(512 << 20, false, false, true, GIB), 64 << 20);
        assert_eq!(prefetch_limit(512 << 20, false, false, true, GIB - 1), 512 << 20);
        assert_eq!(prefetch_limit(512 << 20, false, false, false, 2 * GIB), 512 << 20);
        assert_eq!(prefetch_limit(0, true, true, false, 0), 0);
        assert_eq!(prefetch_limit(8 << 20, true, true, false, 0), 8 << 20);
        assert_eq!(prefetch_limit(512 << 20, true, false, false, 0), 64 << 20);
        assert_eq!(prefetch_limit(512 << 20, true, true, false, 0), 16 << 20);
        assert_eq!(prefetch_limit(192 << 20, false, false, false, 0), 192 << 20);
    }
}
