//! Host pipelines are made by workers, not by the title thread that first
//! records a draw with them. Translating a shader and the host driver's
//! compile take from milliseconds to seconds each (structurisation of the
//! biggest compute programs ~0.4 s, some driver compiles 3.4 s), and
//! the title's first world frame wants over 1,200 new pipelines: made
//! on its recording threads, that frame took more than 30 s and the
//! title's GPU watchdog ended the run (decision 0007, "Pipelines made off
//! the title's threads").
//!
//! A first use queues the pipeline and waits for it within a budget per
//! frame, so the cheap ones (menus, one-off passes such as a colour-grading
//! bake) are there at once as before; past the budget a draw or dispatch
//! whose pipeline is not ready is dropped, as an untranslated one is.
//!
//! The default budget is half a second per title frame. A pass the title
//! runs only once and whose pipeline takes longer is lost. Passes over the
//! screen (no vertex input, no depth) have workers and a longer budget of
//! their own ([`screen_budget`]): the title fills its lighting tables with
//! such draws once, at the world's first frame, and behind a world's worth of
//! pipelines they were dropped; that run had no lamps and no diffuse light to
//! its end (run textures-d2, the first after a new translation; Belobug
//! 18e57db8 found the same).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::Shader;
use super::host::{BuildError, GraphicsState, HostPipeline};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queue_state: AtomicU8,
    /// Enqueue timestamp plus one, or zero when performance capture is off.
    queued_at_us: AtomicU64,
    was_early: AtomicBool,
    /// Taken by a worker from [`Queue::slow`].
    was_slow: AtomicBool,
    made: OnceLock<Option<HostPipeline>>,
    build_lock: Mutex<()>,
    /// The next eligible time after the first out-of-memory failure, or zero.
    retry_at: AtomicU64,
    /// What identifies it across runs (shader containers and state), and
    /// whether a draw or dispatch has requested it yet.
    key: String,
    used: AtomicBool,
    /// A pass over the screen ([`GraphicsState::screen_pass`]) or a confirmed
    /// opening-scene / bake producer that must never sit behind cold RT shaders.
    screen: bool,
    /// Confirmed first-scene / bake producer prepared early even on a cold cache.
    scene_input: bool,
    /// The head blend-shape pipeline's first dispatch has yet to be traced.
    watch_head_dispatch: AtomicBool,
    /// Why this pipeline is intentionally skipped (e.g. RT resolve without BVH).
    left_out: Option<&'static str>,
}

fn named(shaders: &[Arc<Shader>], name: &[u8]) -> bool {
    shaders
        .iter()
        .any(|s| s.stage == "compute" && s.container.windows(name.len()).any(|w| w == name))
}

/// Shader hashes whose pipelines are left out in every build
/// (`SIXSEVEN_LEAVE_OUT=<16 hex digits>[,..]`; `SIXSEVEN_SKIP_PIPELINES` does
/// the same in diagnostics builds only). The decal heap's
/// `CS_DefragHeap_ComputeRelocations` (02384a60fda6f2d0), translatable for
/// 32-lane hosts through host waves that meet by spinning, took 11.85 ms of
/// the card a frame in the first gameplay area (timing run, 2026-11-26).
fn leave_out() -> &'static [String] {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    HASHES.get_or_init(|| {
        std::env::var("SIXSEVEN_LEAVE_OUT")
            .unwrap_or_default()
            .split(',')
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect()
    })
}

fn left_out(shaders: &[Arc<Shader>]) -> Option<&'static str> {
    if !leave_out().is_empty() && shaders.iter().any(|s| leave_out().contains(&s.hash)) {
        return Some("named in SIXSEVEN_LEAVE_OUT, left out");
    }
    static SKIP_RT_RESOLVE: OnceLock<bool> = OnceLock::new();
    let skip_rt = *SKIP_RT_RESOLVE.get_or_init(|| {
        let builder = std::env::var_os("SIXSEVEN_BVH_BUILDER").is_some_and(|v| v == "1");
        if builder {
            return false;
        }
        // Without BVH, ~1,000 CS_RaytracingResolve shaders shade no hits while
        // clogging the cold compiler queue; skip unless SIXSEVEN_RT_RESOLVE=1.
        std::env::var_os("SIXSEVEN_RT_RESOLVE").is_none_or(|v| v == "0")
    });
    if skip_rt && named(shaders, b"CS_RaytracingResolve") {
        return Some("shades ray-tracing hits without BVH, left out");
    }
    // The screen probes' ray activation runs without the structure builder
    // too: left out, the probes kept stale values and surfaces lit mostly by
    // them took a magenta or violet cast (papers on a wall, irises), at no
    // frame-rate gain (bisected and measured by a tester, issue #2 of the
    // public repository, 2026-11-27). `SIXSEVEN_ACTIVATE_RAYS=0`: left out,
    // as before.
    static SKIP_ACTIVATE_RAYS: OnceLock<bool> = OnceLock::new();
    let skip_activate =
        *SKIP_ACTIVATE_RAYS.get_or_init(|| std::env::var_os("SIXSEVEN_ACTIVATE_RAYS").is_some_and(|v| v == "0"));
    if skip_activate && named(shaders, b"CS_ScreenProbes_ActivateRays") {
        return Some("ray activation shader without BVH, left out");
    }
    None
}

/// The head blend-shape map is dispatched once during scene setup. A cold
/// build may miss that dispatch if its pipeline waits in the ordinary queue.
/// See Darner's first-scene producer classification.
const HEAD_BLEND_SHAPE_MAP: &str = "61e54e90adccaf6a";

/// Confirmed first-scene producers. Prepare these when the title creates them.
fn scene_input(shaders: &[Arc<Shader>]) -> bool {
    shaders.iter().any(|s| {
        matches!(
            s.hash.as_str(),
            "970c4fbb3b017c0e"
                | "068c90badc86f1fd"
                | "e4a7e088c7780ce8"
                | "ebe4e53f031f5249"
                | "2cc4c197ee29e291"
                | "369cbe906ea72764"
                // One-shot lighting and hair lookup tables identified in larp c048b3a.
                | "a467d848ace5810d"
                | "8992ac65c3b6b5eb"
                | "f9b6e2728e0628b0"
                | "1b86ffadd1d70850"
                | "8919e24c5ce2816a"
                | "2a0d503ba0532798"
        ) || crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str())
    })
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Box<GraphicsState>>) -> Pending {
        let mut key = blake3::Hasher::new();
        for s in &shaders {
            key.update(s.stage.as_bytes());
            key.update(s.hash.as_bytes());
        }
        key.update(graphics.as_ref().map(|g| g.describe()).unwrap_or_default().as_bytes());
        let head_blend_shape = shaders.iter().any(|s| s.stage == "compute" && s.hash == HEAD_BLEND_SHAPE_MAP);
        let scene_input = head_blend_shape || scene_input(&shaders);
        let screen = (graphics.as_ref().is_some_and(|g| g.screen_pass())
            && shaders.iter().all(|s| s.stage != "mesh"))
            || scene_input;
        let left_out = left_out(&shaders);
        Pending {
            screen,
            scene_input,
            watch_head_dispatch: AtomicBool::new(head_blend_shape),
            left_out,
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            queued_at_us: AtomicU64::new(0),
            was_early: AtomicBool::new(false),
            was_slow: AtomicBool::new(false),
            made: OnceLock::new(),
            build_lock: Mutex::new(()),
            retry_at: AtomicU64::new(0),
            key: key.finalize().to_hex()[..32].to_owned(),
            used: AtomicBool::new(false),
        }
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    pub(super) fn watch_dispatch(
        &self,
        indirect: bool,
        capture_start: impl FnOnce() -> Option<Instant>,
    ) -> Option<HeadDispatch<'_>> {
        if !self.watch_head_dispatch.load(Ordering::Relaxed) {
            return None;
        }
        let began = capture_start()?;
        if !self.watch_head_dispatch.swap(false, Ordering::Relaxed) {
            return None;
        }
        Some(HeadDispatch {
            title_pipeline: self.key(),
            began,
            frame: crate::frame::current(),
            indirect,
            ready_at_entry: self.made.get().is_some_and(Option::is_some),
            host_pipeline_available: None,
            accepted: false,
        })
    }

    fn retry_delayed(&self) -> bool {
        let retry = self.retry_at.load(Ordering::Acquire);
        retry != 0 && (crate::host::coarse_ms() < retry || crate::residency::upload_refused())
    }

    fn make(&self) {
        let _build = self.build_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.made.get().is_none() && !self.retry_delayed() {
            let capture = crate::host::frame_csv_timing_start().is_some();
            let queue_us = if capture {
                self.queued_at_us.swap(0, Ordering::Relaxed)
                    .checked_sub(1)
                    .map(|queued| crate::host::now_us().saturating_sub(queued))
            } else {
                None
            };
            let began = Instant::now();
            let made = HostPipeline::build(&self.shaders, self.graphics.as_deref(), capture.then_some(self.key()));
            let elapsed = began.elapsed();
            super::library::note_time(&self.key, elapsed.as_millis() as u64);
            let build_us = elapsed.as_micros() as u64;
            if capture && build_us.saturating_add(queue_us.unwrap_or(0)) >= 250_000 {
                let result = match &made {
                    Ok(_) => "ready",
                    Err(BuildError::OutOfMemory) => "out of memory",
                    Err(BuildError::Refused) => "refused",
                };
                tracing::info!(
                    frame = crate::frame::current(),
                    title_pipeline = self.key(),
                    queue_us,
                    build_us,
                    result,
                    "pipeline build timing"
                );
            }
            self.complete_attempt(made, crate::host::coarse_ms());
        }
        let (lock, done) = &DONE;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }

    fn complete_attempt(&self, made: Result<HostPipeline, BuildError>, now: u64) {
        if matches!(made, Err(BuildError::OutOfMemory)) && self.retry_at.load(Ordering::Relaxed) == 0 {
            self.retry_at.store(now.saturating_add(500), Ordering::Release);
        } else {
            let _ = self.made.set(made.ok());
        }
    }

    fn reopen_retry(&self) {
        if self.retry_at.load(Ordering::Acquire) != 0 && self.made.get().is_none() {
            self.queue_state.store(NOT_QUEUED, Ordering::Release);
        }
    }
}

pub(crate) struct HeadDispatch<'a> {
    title_pipeline: &'a str,
    began: Instant,
    frame: u64,
    indirect: bool,
    ready_at_entry: bool,
    pub(crate) host_pipeline_available: Option<bool>,
    pub(crate) accepted: bool,
}

impl Drop for HeadDispatch<'_> {
    fn drop(&mut self) {
        tracing::info!(
            title_pipeline = self.title_pipeline,
            frame = self.frame,
            indirect = self.indirect,
            ready_at_entry = self.ready_at_entry,
            host_pipeline_available = self.host_pipeline_available,
            accepted = self.accepted,
            elapsed_us = self.began.elapsed().as_micros() as u64,
            "first facial blend-shape dispatch"
        );
    }
}

/// Why a pipeline has no host pipeline (diagnostics): left out on purpose
/// ([`left_out`]), its shaders that do not translate, else "refused" or
/// "being made"; `None` if it has one. (A pipeline left out is never made:
/// it was counted as "being made" in every frame, some 630 indirect
/// ray-tracing resolves a frame in gameplay, while no pipeline was queued.)
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    if let Some(why) = p.left_out {
        return Some(format!("left out on purpose: {why}"));
    }
    match p.made.get() {
        Some(Some(_)) => None,
        None if p.retry_at.load(Ordering::Acquire) != 0 => Some("retrying after an out-of-memory failure".into()),
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// The hashes of the shaders `p` is made of.
pub(crate) fn hashes(p: &Pending) -> String {
    let hashes: Vec<&str> = p.shaders.iter().map(|s| s.hash.as_str()).collect();
    hashes.join("+")
}

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads.
fn wait_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("SIXSEVEN_PIPELINE_WAIT_MS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(500);
        tracing::info!(millis, "host pipeline wait budget per frame");
        Duration::from_millis(millis)
    })
}

/// As [`wait_budget`], for passes over the screen (`SIXSEVEN_SCREEN_WAIT_MS`,
/// 10 s; 0: like the others). Below the title's 30 s watchdog.
fn screen_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("SIXSEVEN_SCREEN_WAIT_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(10_000);
        Duration::from_millis(millis)
    })
}

/// Whether passes over the screen go before the others.
fn screens_first() -> bool {
    !screen_budget().is_zero()
}

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Requests to pipelines left out on purpose ([`left_out`]) since startup.
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

pub(crate) fn left_out_total() -> u64 {
    LEFT_OUT.load(Ordering::Relaxed)
}

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    if p.left_out.is_some() {
        LEFT_OUT.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // A still-pending pipeline was requested by the title too. Prewarm it
    // on the next launch, even if this run never got to use it.
    if !p.used.load(Ordering::Relaxed) && !p.used.swap(true, Ordering::Relaxed) {
        super::library::note_used(&p.key);
    }
    if p.made.get().is_none() && !p.retry_delayed() {
        start(p, REQUESTED);
        wait(p, crate::frame::current());
    }
    p.made.get()?.as_ref()
}

/// Makes `p` on this thread if it is not made yet (waiting for a worker
/// that is making it); whether it has a host pipeline.
pub(crate) fn now(p: &Arc<Pending>) -> bool {
    if p.left_out.is_some() {
        return false;
    }
    p.make();
    p.made.get().is_some_and(|made| made.is_some())
}

/// At the title's creation of a pipeline: starts it at once if an earlier
/// run drew with it (during loading, so the world's first frames find it),
/// or if it is a confirmed opening-scene / bake producer.
pub(crate) fn early(p: &Arc<Pending>) {
    if p.left_out.is_some() {
        return;
    }
    if !p.shaders.is_empty() && (p.scene_input || super::library::wanted_early(&p.key)) {
        super::library::EARLY.fetch_add(1, Ordering::Relaxed);
        start(p, if p.scene_input { REQUESTED } else { EARLY });
    }
}

/// Whether threads share a budget before they start to wait. With
/// `SIXSEVEN_PIPELINE_WAIT_SHARED=0`, each thread charges its wait on return.
fn shared_budget() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIXSEVEN_PIPELINE_WAIT_SHARED").is_none_or(|v| v != "0"))
}

#[derive(Clone, Copy)]
enum WaitSharing {
    ChargeOnReturn,
    Reserve,
    ScreenWindow,
}

struct FrameWait {
    frame: Option<u64>,
    spent: Duration,
    opened: Option<Instant>,
    waiting: usize,
}

impl FrameWait {
    const fn new() -> Self {
        Self { frame: None, spent: Duration::ZERO, opened: None, waiting: 0 }
    }

    fn begin(&mut self, frame: u64, budget: Duration, sharing: WaitSharing, now: Instant) -> Duration {
        if self.frame.is_some_and(|current| frame < current) {
            return Duration::ZERO;
        }
        if self.frame != Some(frame) {
            *self = Self { frame: Some(frame), ..Self::new() };
        }
        let open = self.opened.map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        let left = budget.saturating_sub(self.spent.saturating_add(open));
        if !left.is_zero() {
            match sharing {
                WaitSharing::ScreenWindow => {
                    self.opened.get_or_insert(now);
                    self.waiting += 1;
                }
                WaitSharing::Reserve => self.spent += left,
                WaitSharing::ChargeOnReturn => {}
            }
        }
        left
    }

    fn end(&mut self, frame: u64, sharing: WaitSharing, left: Duration, waited: Duration, now: Instant) {
        if self.frame != Some(frame) {
            return;
        }
        match sharing {
            WaitSharing::ScreenWindow => {
                self.waiting -= 1;
                if self.waiting == 0 && let Some(opened) = self.opened.take() {
                    self.spent += now.saturating_duration_since(opened);
                }
            }
            WaitSharing::Reserve => self.spent = self.spent.saturating_sub(left - waited),
            WaitSharing::ChargeOnReturn => self.spent += waited,
        }
    }
}

/// Waits for `p` while frame `frame` has budget left.
fn wait(p: &Pending, frame: u64) {
    let screen = p.screen && screens_first();
    let budget = if screen { screen_budget() } else { wait_budget() };
    if budget.is_zero() {
        return;
    }
    // Overlapping screen waits spend the same wall-clock time. This keeps a
    // recording thread from consuming the entire allowance before another
    // opening-scene dispatch can wait.
    static SPENT: [Mutex<FrameWait>; 2] = [const { Mutex::new(FrameWait::new()) }; 2];
    let spent_of = &SPENT[usize::from(screen)];
    let sharing = if !shared_budget() {
        WaitSharing::ChargeOnReturn
    } else if screen {
        WaitSharing::ScreenWindow
    } else {
        WaitSharing::Reserve
    };
    let (started, left) = {
        let mut spent = spent_of.lock().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        (started, spent.begin(frame, budget, sharing, started))
    };
    if left.is_zero() {
        return;
    }
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() && !p.retry_delayed() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner()).0;
    }
    drop(held);
    let elapsed = started.elapsed();
    let waited = elapsed.min(left);
    {
        let mut spent = spent_of.lock().unwrap_or_else(|e| e.into_inner());
        spent.end(frame, sharing, left, waited, Instant::now());
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::PipelineWaitUs,
        elapsed.as_micros() as u64,
    );
    if elapsed >= Duration::from_millis(250) && crate::host::frame_csv_timing_start().is_some() {
        let state = match p.made.get() {
            Some(Some(_)) => "ready",
            Some(None) => "failed",
            None if p.retry_delayed() => "retry delayed",
            None => "pending",
        };
        tracing::warn!(
            frame,
            pipeline = p.key(),
            shaders = ?p.shaders,
            screen,
            elapsed_us = elapsed.as_micros() as u64,
            allowance_us = left.as_micros() as u64,
            state,
            "long pipeline wait"
        );
    } else if screen && waited > Duration::from_millis(500) {
        tracing::info!(
            ms = waited.as_millis() as u64,
            made = p.made.get().is_some(),
            shaders = ?p.shaders,
            "a pass over the screen was waited for (SIXSEVEN_SCREEN_WAIT_MS=0: dropped past half a second a frame)"
        );
    }
}

const NOT_QUEUED: u8 = 0;
const EARLY: u8 = 1;
const REQUESTED: u8 = 2;
const MAKING: u8 = 3;

/// How many workers may make pipelines at once that are known to take long
/// and that no draw has asked for: a quarter of them. On a fresh cache (a
/// change of the translator or the driver) the early list begins with
/// programs that take tens of seconds each: all 16 workers were in them
/// through the whole of the title's loading, 97 pipelines made in 20 s, and
/// the first minute and a half of the world ran at 0.5 to 1.6 s a frame,
/// dropping up to 2,900 draws a frame (run shaders-1).
/// `SIXSEVEN_PIPELINE_SLOW=0`: in the order the title creates them, as before.
fn slow_limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        if std::env::var_os("SIXSEVEN_PIPELINE_SLOW").is_some_and(|v| v == "0") {
            usize::MAX
        } else {
            (worker_count(None, std::thread::available_parallelism().map_or(2, |n| n.get())) / 4).max(1)
        }
    })
}

struct Queue {
    /// Requested passes over the screen: before all others, and the only ones
    /// [`SCREEN_WORKERS`] take.
    screen: VecDeque<Arc<Pending>>,
    early: VecDeque<Arc<Pending>>,
    early_now: usize,
    /// Those of the early ones known to take long, and how many of them are
    /// being made ([`slow_limit`]).
    slow: VecDeque<Arc<Pending>>,
    slow_now: usize,
    requested: VecDeque<Arc<Pending>>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            screen: VecDeque::new(),
            early: VecDeque::new(),
            early_now: 0,
            slow: VecDeque::new(),
            slow_now: 0,
            requested: VecDeque::new(),
        }
    }

    /// Queues an unrequested pipeline or promotes one queued at creation.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        let slow = priority == EARLY && slow_limit() != usize::MAX && super::library::slow(&p.key);
        self.push_as(p, priority, slow)
    }

    fn push_as(&mut self, p: &Arc<Pending>, priority: u8, slow: bool) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        // Move the original entry. A paused early queue could otherwise keep
        // the finished pipeline and its shaders alive after the title drops it.
        let entry = if prev == EARLY {
            [&mut self.early, &mut self.slow].into_iter().find_map(|list| {
                let index = list.iter().position(|entry| Arc::ptr_eq(entry, p))?;
                list.remove(index)
            }).expect("a queued early pipeline belongs to one list")
        } else {
            if crate::host::frame_csv_timing_start().is_some() {
                p.queued_at_us.store(crate::host::now_us().saturating_add(1), Ordering::Relaxed);
            }
            p.clone()
        };
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED && p.screen && screens_first() {
            self.screen.push_back(entry);
        } else if priority == REQUESTED {
            self.requested.push_back(entry);
        } else if slow {
            self.slow.push_back(entry);
        } else {
            self.early.push_back(entry);
        }
        Some(prev == NOT_QUEUED)
    }

    fn has_early(&self) -> bool {
        !self.early.is_empty() || !self.slow.is_empty()
    }

    fn pop(&mut self, screens_only: bool, slow_limit: usize, early_limit: usize) -> Option<Arc<Pending>> {
        let mut p = self.screen.pop_front();
        if p.is_none() && !screens_only {
            p = self.requested.pop_front();
            if p.is_none() && self.early_now < early_limit {
                p = self.early.pop_front();
                if p.is_none() && self.slow_now < slow_limit {
                    p = self.slow.pop_front();
                    if let Some(p) = &p {
                        p.was_slow.store(true, Ordering::Relaxed);
                        self.slow_now += 1;
                    }
                }
                if let Some(p) = &p {
                    p.was_early.store(true, Ordering::Relaxed);
                    self.early_now += 1;
                }
            }
        }
        let p = p?;
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some(p)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();

/// Start or promote work for a draw without waiting behind the entire early
/// list. Queue changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    if p.queue_state.load(Ordering::Acquire) >= priority
        || (priority != REQUESTED && p.retry_at.load(Ordering::Acquire) != 0)
    {
        return;
    }
    if !workers() {
        if p.queue_state.compare_exchange(NOT_QUEUED, MAKING, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            p.make();
            p.reopen_retry();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        // (One woken could be a worker that takes passes over the screen
        // alone: it would leave the pipeline to nobody.)
        AVAILABLE.notify_all();
    }
}

/// Workers that make passes over the screen alone, besides the others.
const SCREEN_WORKERS: usize = 2;

fn early_worker_limit(workers: usize, pressure: bool, critical: bool) -> usize {
    if critical {
        0
    } else if pressure {
        (workers / 4).max(1)
    } else {
        workers
    }
}

fn next(screens_only: bool, workers: usize) -> Arc<Pending> {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let early_limit = if !screens_only && queue.has_early() {
            let (pressure, critical) = crate::residency::pipeline_memory_pressure();
            early_worker_limit(workers, pressure, critical)
        } else {
            workers
        };
        if let Some(p) = queue.pop(screens_only, slow_limit(), early_limit) {
            return p;
        }
        queue = if early_limit < workers && queue.has_early() {
            // Recovery need not coincide with a draw or a finished compilation.
            AVAILABLE.wait_timeout(queue, Duration::from_millis(250)).unwrap_or_else(|e| e.into_inner()).0
        } else {
            AVAILABLE.wait(queue).unwrap_or_else(|e| e.into_inner())
        };
    }
}

/// How many workers make pipelines: `asked` (`SIXSEVEN_PIPELINE_WORKERS`, 1 to
/// 64), else two thirds of the logical processors, 2 to 16. They run below the
/// title's own threads, and a cold cache queues hundreds at once.
fn worker_count(asked: Option<usize>, processors: usize) -> usize {
    worker_count_for(asked, processors, false)
}

fn worker_count_for(asked: Option<usize>, processors: usize, limited_ram: bool) -> usize {
    match asked {
        Some(n) => n.clamp(1, 64),
        None if limited_ram => (processors * 3 / 4).clamp(2, 8),
        None => (processors * 2 / 3).clamp(2, 16),
    }
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let workers = worker_count_for(
            std::env::var("SIXSEVEN_PIPELINE_WORKERS")
                .ok()
                .and_then(|v| v.trim().parse().ok()),
            std::thread::available_parallelism().map_or(2, |n| n.get()),
            crate::residency::limited_host_ram(),
        );
        tracing::info!(workers, "pipeline workers");
        let screens = if screens_first() { SCREEN_WORKERS } else { 0 };
        for i in 0..workers + screens {
            let screens_only = i >= workers;
            let spawned = std::thread::Builder::new()
                .name(format!("sixseven-pipelines-{i}"))
                .spawn(move || {
                    // Below the title's own threads (loading, recording),
                    // and the streaming one, which is below normal itself
                    // (`SIXSEVEN_PIPELINE_LOWEST=0`: level with it, as before).
                    let lowest = !screens_only && std::env::var_os("SIXSEVEN_PIPELINE_LOWEST").is_none_or(|v| v != "0");
                    // SAFETY: a plain call on our own thread.
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        let priority = if lowest { THREAD_PRIORITY_LOWEST } else { THREAD_PRIORITY_BELOW_NORMAL };
                        let _ = SetThreadPriority(GetCurrentThread(), priority);
                    }
                    loop {
                        let p = next(screens_only, workers);
                        let was_early = p.was_early.swap(false, Ordering::Relaxed);
                        let was_slow = p.was_slow.swap(false, Ordering::Relaxed);
                        p.make();
                        if was_early {
                            let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                            queue.early_now -= 1;
                            queue.slow_now -= usize::from(was_slow);
                            AVAILABLE.notify_all();
                        }
                        p.reopen_retry();
                        if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
                            drained();
                        } else {
                            super::library::save_while_busy();
                        }
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "no pipeline worker");
            } else {
                running = true;
            }
        }
        running
    })
}

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: logged after a batch of 10 or more, and
/// the cache saved (at most every 20 s).
fn drained() {
    use super::library::{EARLY, LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        tracing::info!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            started_early = EARLY.load(Ordering::Relaxed),
            "host pipelines all made"
        );
    }
    super::library::save(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_dispatches_can_share_the_same_wait_window() {
        let mut window = FrameWait::new();
        let start = Instant::now();
        let ms = Duration::from_millis;
        let sharing = WaitSharing::ScreenWindow;

        let first = window.begin(1, ms(10), sharing, start);
        let second = window.begin(1, ms(10), sharing, start + ms(2));
        assert_eq!((first, second), (ms(10), ms(8)));
        window.end(1, sharing, first, ms(4), start + ms(4));
        window.end(1, sharing, second, ms(4), start + ms(6));
        assert_eq!(window.spent, ms(6));

        let third = window.begin(1, ms(10), sharing, start + ms(9));
        assert_eq!(third, ms(4), "idle time between waits leaves the budget alone");
        assert_eq!(window.begin(1, ms(10), sharing, start + ms(13)), Duration::ZERO);
        let next_frame = window.begin(2, ms(10), sharing, start + ms(13));
        assert_eq!(next_frame, ms(10));
        assert_eq!(window.begin(1, ms(10), sharing, start + ms(13)), Duration::ZERO);
        window.end(1, sharing, third, ms(4), start + ms(13));
        window.end(2, sharing, next_frame, ms(1), start + ms(14));
        assert_eq!(window.spent, ms(1), "an earlier frame's completion cannot charge the new frame");
    }

    #[test]
    fn ordinary_waits_keep_the_reservation_and_return_unused_budget() {
        let mut window = FrameWait::new();
        let start = Instant::now();
        let ms = Duration::from_millis;
        let sharing = WaitSharing::Reserve;

        let first = window.begin(1, ms(10), sharing, start);
        assert_eq!(first, ms(10));
        assert_eq!(window.begin(1, ms(10), sharing, start + ms(1)), Duration::ZERO);
        window.end(1, sharing, first, ms(4), start + ms(4));
        assert_eq!(window.begin(1, ms(10), sharing, start + ms(5)), ms(6));
    }

    #[test]
    fn head_blend_shape_pipeline_gets_first_scene_priority() {
        let shader = |stage, hash: &str| Arc::new(Shader {
            stage,
            hash: hash.to_owned(),
            container: Vec::new(),
            ambient: None,
            translated: OnceLock::new(),
        });
        let head = Pending::new(vec![shader("compute", HEAD_BLEND_SHAPE_MAP)], None);
        assert!(head.scene_input);
        assert!(head.screen);
        let unrelated = Pending::new(vec![shader("compute", "1234567890abcdef")], None);
        assert!(!unrelated.scene_input);
        assert!(!unrelated.screen);
        assert!(unrelated.watch_dispatch(false, || panic!("unrelated pipeline")).is_none());
        assert!(head.watch_dispatch(false, || None).is_none());
        let first = head.watch_dispatch(true, || Some(Instant::now())).unwrap();
        assert!(first.indirect);
        assert!(!first.ready_at_entry);
        assert_eq!(first.host_pipeline_available, None);
        assert!(!first.accepted);
        assert!(head.watch_dispatch(false, || panic!("already observed")).is_none());
    }

    #[test]
    fn out_of_memory_reopens_the_pipeline_for_one_demand_retry() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        let mut queue = Queue::new();
        assert_eq!(queue.push_as(&p, EARLY, true), Some(true));
        if crate::host::frame_csv_timing_start().is_some() {
            assert_ne!(p.queued_at_us.load(Ordering::Relaxed), 0);
        }
        p.queued_at_us.store(123, Ordering::Relaxed);
        assert_eq!(queue.push_as(&p, REQUESTED, true), Some(false));
        assert_eq!(p.queued_at_us.load(Ordering::Relaxed), 123);
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &p));

        p.complete_attempt(Err(BuildError::OutOfMemory), 100);
        assert_eq!(p.retry_at.load(Ordering::Relaxed), 600);
        assert!(p.made.get().is_none());
        p.reopen_retry();
        assert_eq!(queue.push_as(&p, REQUESTED, false), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &p));
        assert!(queue.pop(false, 1, usize::MAX).is_none());

        p.complete_attempt(Err(BuildError::OutOfMemory), 600);
        p.reopen_retry();
        assert!(matches!(p.made.get(), Some(None)));
        assert_eq!(queue.push_as(&p, REQUESTED, false), None);
    }

    #[test]
    fn worker_count_follows_the_processors_and_the_switch() {
        assert_eq!(worker_count(None, 1), 2);
        assert_eq!(worker_count(None, 24), 16);
        assert_eq!(worker_count(None, 64), 16);
        assert_eq!(worker_count(Some(0), 24), 1);
        assert_eq!(worker_count(Some(20), 24), 20);
        assert_eq!(worker_count_for(None, 8, true), 6);
        assert_eq!(worker_count_for(None, 16, true), 8);
        assert_eq!(worker_count_for(None, 24, true), 8);
        assert_eq!(worker_count_for(Some(12), 8, true), 12);
    }

    /// A first use queues the pipeline and, within the budget, gets the
    /// worker's answer (here: no host pipeline for no shaders).
    #[test]
    fn first_use_is_made_by_a_worker() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert!(ready(&p).is_none());
        assert_ne!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        let started = Instant::now();
        while p.made.get().is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// A pipeline left out on purpose (a ray-tracing resolve without the structure builder)
    /// is never queued, so never made: it is counted as left out, and named so, not as
    /// "being made" (some 630 indirect dispatches a frame were, in every gameplay frame).
    #[test]
    fn pipelines_left_out_are_counted_and_never_queued() {
        let mut p = Pending::new(Vec::new(), None);
        p.left_out = Some("shades ray-tracing hits without BVH, left out");
        let p = Arc::new(p);
        let before = LEFT_OUT.load(Ordering::Relaxed);
        assert!(ready(&p).is_none());
        assert!(ready(&p).is_none());
        assert!(!now(&p));
        assert_eq!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        assert!(p.made.get().is_none());
        assert!(LEFT_OUT.load(Ordering::Relaxed) >= before + 2);
        #[cfg(feature = "diagnostics")]
        assert_eq!(
            missing(&p).as_deref(),
            Some("left out on purpose: shades ray-tracing hits without BVH, left out")
        );
    }

    #[test]
    fn pending_pipeline_is_recorded_for_the_next_launch() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "pending-pipeline-test".to_owned();
        // Simulate a worker that has taken the job but cannot finish it yet.
        p.queue_state.store(MAKING, Ordering::Relaxed);
        let p = Arc::new(p);

        assert!(!super::super::library::wanted_early(&p.key));
        assert!(ready(&p).is_none());
        assert!(p.made.get().is_none());
        assert!(super::super::library::wanted_early(&p.key));
    }

    #[test]
    fn pressure_restricts_early_pipelines_but_preserves_requests_and_recovery() {
        let normal = early_worker_limit(8, false, false);
        let pressured = early_worker_limit(8, true, false);
        let critical = early_worker_limit(8, true, true);
        assert_eq!((normal, pressured, critical), (8, 2, 0));

        let mut queue = Queue::new();
        let early = [(); 4].map(|_| Arc::new(Pending::new(Vec::new(), None)));
        for p in &early {
            assert_eq!(queue.push_as(p, EARLY, false), Some(true));
        }
        assert!(queue.pop(false, 1, critical).is_none());
        assert_eq!(queue.push_as(&early[3], REQUESTED, false), Some(false));
        assert!(Arc::ptr_eq(&queue.pop(false, 1, critical).unwrap(), &early[3]));
        assert_eq!(queue.early_now, 0);
        for p in &early[..2] {
            assert!(Arc::ptr_eq(&queue.pop(false, 1, pressured).unwrap(), p));
        }
        assert!(queue.pop(false, 1, pressured).is_none());
        assert!(Arc::ptr_eq(&queue.pop(false, 1, normal).unwrap(), &early[2]));
        assert!(queue.pop(false, 1, normal).is_none());
    }

    #[test]
    fn a_paused_early_queue_releases_promoted_pipelines() {
        let mut queue = Queue::new();
        for slow in [false, true] {
            let p = Arc::new(Pending::new(Vec::new(), None));
            let weak = Arc::downgrade(&p);
            assert_eq!(queue.push_as(&p, EARLY, slow), Some(true));
            assert!(queue.pop(false, 1, 0).is_none());
            assert_eq!(queue.push_as(&p, REQUESTED, false), Some(false));
            assert!(Arc::ptr_eq(&queue.pop(false, 1, 0).unwrap(), &p));
            drop(p);
            assert!(weak.upgrade().is_none());
            assert!(!queue.has_early());
        }
    }

    #[test]
    fn draws_promote_early_pipelines_without_claiming_them_twice() {
        let earlier = Arc::new(Pending::new(Vec::new(), None));
        let promoted = Arc::new(Pending::new(Vec::new(), None));
        let requested = Arc::new(Pending::new(Vec::new(), None));
        let mut queue = Queue::new();

        assert_eq!(queue.push(&earlier, EARLY), Some(true));
        assert_eq!(queue.push(&promoted, EARLY), Some(true));
        assert_eq!(queue.push(&requested, REQUESTED), Some(true));
        assert_eq!(queue.push(&promoted, REQUESTED), Some(false));
        assert_eq!(queue.push(&promoted, REQUESTED), None);

        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &requested));
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &promoted));
        assert_eq!(queue.push(&promoted, REQUESTED), None);
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &earlier));
        assert!(queue.pop(false, 1, usize::MAX).is_none());
    }

    #[test]
    fn pipelines_known_to_take_long_leave_workers_for_the_others() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (long, longer, asked, quick) = (new(), new(), new(), new());
        let mut queue = Queue::new();
        for p in [&long, &longer, &asked] {
            assert_eq!(queue.push_as(p, EARLY, true), Some(true));
        }
        assert_eq!(queue.push_as(&quick, EARLY, false), Some(true));
        // The quick one first, then one long one at a time; one a draw asks
        // for waits for nobody.
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &quick));
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &long));
        assert!(queue.pop(false, 1, usize::MAX).is_none());
        assert_eq!(queue.push_as(&asked, REQUESTED, true), Some(false));
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &asked));
        assert!(!asked.was_slow.load(Ordering::Relaxed));
        assert!(queue.pop(false, 1, usize::MAX).is_none());
        queue.slow_now -= 1;
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &longer));
        assert!(queue.pop(false, 1, usize::MAX).is_none());
    }

    /// Passes over the screen go before all others, and workers of their own
    /// take nothing else.
    #[test]
    fn passes_over_the_screen_go_first() {
        let of = |screen| {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = screen;
            Arc::new(p)
        };
        let (world, screen) = (of(false), of(true));
        let mut queue = Queue::new();
        assert_eq!(queue.push(&world, REQUESTED), Some(true));
        assert_eq!(queue.push(&screen, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(true, 1, usize::MAX).unwrap(), &screen));
        assert!(queue.pop(true, 1, usize::MAX).is_none());
        assert!(Arc::ptr_eq(&queue.pop(false, 1, usize::MAX).unwrap(), &world));
    }
}
