//! Buffers of 64 KiB made ahead of the title's need for them.
//!
//! Every title buffer gets a copy of the host's, rounded up to 64 KiB, and with
//! `VICTORY_CARD_BUFFERS` a second one in the card's memory. Making one pair takes about
//! 0.8 ms (two committed resources, each waited for until its memory is there), and the title
//! asks for thousands in the frame a scene starts in: the first frame with a 3D scene of a new
//! game made 3,450 of them and stood for 2.8 s of its 4 s over them alone (run full1,
//! 2026-11-27, RTX 4070 SUPER + Ryzen 7 7800X3D), and while a scene streams in about a
//! thousand a second are made by the threads a frame waits for.
//!
//! A thread of low priority makes them while the title shows its logos and keeps some in
//! store afterwards (`VICTORY_BUFFERS_AHEAD=<n>`: that many at first, at most 1024 kept
//! afterwards; default 4096; `0`: none, every buffer is made when it is asked for, as before).
//! A buffer taken from here is what [`crate::host::Host::shared_buffer`] or
//! [`crate::host::Host::uav_buffer`] would have made then: new, zeroed, its memory there.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// The size of the buffers made ahead: what a title buffer of up to 64 KiB is rounded to.
pub(crate) const SIZE: u64 = 1 << 16;

/// Kept in store once the first lot is made.
const KEPT: usize = 1024;
const SAMPLE_INTERVAL: Duration = Duration::from_millis(50);
const RETRY_DELAY: Duration = Duration::from_millis(500);

/// A buffer the CPU maps, and where.
struct Shared(ID3D12Resource, usize);

// SAFETY: D3D12 objects are free-threaded; the address is of the buffer's own mapping, which
// lives as long as it does.
unsafe impl Send for Shared {}

struct Card(ID3D12Resource);

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Card {}

struct IdleBuffers<T> {
    buffers: Vec<T>,
    generation: u64,
}

impl<T> IdleBuffers<T> {
    const fn new() -> Self {
        Self { buffers: Vec::new(), generation: 0 }
    }
}

static SHARED: Mutex<IdleBuffers<Shared>> = Mutex::new(IdleBuffers::new());
static CARD: Mutex<IdleBuffers<Card>> = Mutex::new(IdleBuffers::new());
/// Whether the title's buffers get a side in the card's memory (seen by `crate::shadow`).
static CARD_WANTED: AtomicBool = AtomicBool::new(false);
/// Taken from the store: buffers the CPU maps, buffers on the card.
static TAKEN: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

fn first() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_BUFFERS_AHEAD").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(4096).min(16384)
    })
}

/// Starts the thread that makes the buffers, once. Called when the first title buffer of any
/// size gets a copy in the card's memory ([`want_card`]), which is in a run's first second:
/// the store is full long before the first frame with a scene (started at the first buffer of
/// [`SIZE`], as until run v1q of 2026-11-27, it was 46 s into the run and 2 s before that
/// frame: 1,806 of its 3,674 buffers were still made when asked for).
///
/// Not at the first buffer of ours of any kind: the tools make such buffers too, and `victory
/// warm` starts a process for every 40 pipelines. With 4,096 buffers made in each of them it
/// compiled 18 pipelines a second in place of 350 (2026-11-27, 88,604 pipelines).
pub(crate) fn start() {
    if first() == 0 {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if std::thread::Builder::new().name("victory-ahead".into()).spawn(fill).is_err() {
            tracing::warn!("no thread for the buffers made ahead: each is made when it is asked for");
        }
    });
}

/// Says that the title's buffers get a side in the card's memory, so such buffers are made
/// ahead from now on.
pub(crate) fn want_card() {
    CARD_WANTED.store(true, Ordering::Relaxed);
    start();
}

/// A buffer of [`SIZE`] the CPU maps, if one is in store.
pub(crate) fn shared() -> Option<(ID3D12Resource, *mut u8)> {
    if first() == 0 {
        return None;
    }
    let made = SHARED.lock().unwrap_or_else(|e| e.into_inner()).buffers.pop()?;
    TAKEN[0].fetch_add(1, Ordering::Relaxed);
    Some((made.0, made.1 as *mut u8))
}

/// A buffer of [`SIZE`] in the card's memory, if one is in store. Asking says that the
/// title's buffers get such a side, so they are made ahead from now on.
pub(crate) fn card() -> Option<ID3D12Resource> {
    if first() == 0 {
        return None;
    }
    CARD_WANTED.store(true, Ordering::Relaxed);
    let made = CARD.lock().unwrap_or_else(|e| e.into_inner()).buffers.pop()?;
    TAKEN[1].fetch_add(1, Ordering::Relaxed);
    Some(made.0)
}

/// Trim at 85% of the segment budget and resume below 70%.
fn segment_pressure(was: bool, budget: u64, used: u64) -> bool {
    used >= budget / 100 * if was { 70 } else { 85 }
}

fn shared_buffer_budget(shared: Option<[u64; 2]>, local: impl FnOnce() -> Option<[u64; 2]>) -> Option<[u64; 2]> {
    match shared {
        // Unified-memory adapters report a zero non-local segment.
        Some([0, 0]) => local(),
        reading => reading,
    }
}

fn has_refill_room(memory: Option<[u64; 2]>) -> bool {
    memory.is_some_and(|[budget, used]| SIZE <= (budget / 100 * 70).saturating_sub(used))
}

fn discard_idle<T>(store: &Mutex<IdleBuffers<T>>) -> usize {
    let idle = {
        let mut store = store.lock().unwrap_or_else(|err| err.into_inner());
        store.generation = store.generation.wrapping_add(1);
        std::mem::take(&mut store.buffers)
    };
    idle.len()
}

pub(crate) fn discard_idle_buffers() -> usize {
    discard_idle(&SHARED) + discard_idle(&CARD)
}

/// Bytes held in the idle stores, excluding buffers taken by a caller.
pub(crate) fn idle_bytes() -> [u64; 2] {
    let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner()).buffers.len();
    let card = CARD.lock().unwrap_or_else(|e| e.into_inner()).buffers.len();
    [shared, card].map(|count| count as u64 * SIZE)
}

fn refill<T>(store: &Mutex<IdleBuffers<T>>, now: Instant, retry_at: &mut Instant, make: impl FnOnce() -> Option<T>) -> bool {
    if now < *retry_at {
        return false;
    }
    let generation = store.lock().unwrap_or_else(|err| err.into_inner()).generation;
    if let Some(buffer) = make() {
        let mut store = store.lock().unwrap_or_else(|err| err.into_inner());
        // A reclaim that began during creation invalidates this refill.
        if store.generation == generation {
            store.buffers.push(buffer);
        }
    } else {
        *retry_at = Instant::now() + RETRY_DELAY;
    }
    true
}

fn fill() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        // SAFETY: this thread's own priority.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
    // (The first buffer may be asked for while the host is still being set up.)
    let mut waited = 0;
    let host = loop {
        if let Some(host) = crate::host::host() {
            break host;
        }
        waited += 1;
        if waited > 1200 {
            return;
        }
        std::thread::sleep(SAMPLE_INTERVAL);
    };
    let began = std::time::Instant::now();
    let mut want = first();
    let mut said = false;
    let mut next_sample = began;
    let mut retry_shared = began;
    let mut retry_card = began;
    let mut ram_pressure = false;
    let mut vram_pressure = false;
    let mut shared_pressure = false;
    loop {
        let now = Instant::now();
        let allocation_refused = crate::residency::upload_refused();
        if now >= next_sample {
            next_sample = now + SAMPLE_INTERVAL;
            if let Some([physical, commit]) = crate::residency::available_memory() {
                ram_pressure = crate::residency::next_pressure(ram_pressure, physical, commit);
            }
            let local = host.local_video_memory();
            if let Some([budget, used]) = local {
                vram_pressure = segment_pressure(vram_pressure, budget, used);
            }
            if let Some([budget, used]) = shared_buffer_budget(host.shared_video_memory(), || local) {
                shared_pressure = segment_pressure(shared_pressure, budget, used);
            }
            let host_pressure = ram_pressure || allocation_refused;
            let shared = if host_pressure || shared_pressure { discard_idle(&SHARED) } else { 0 };
            let card = if host_pressure || vram_pressure { discard_idle(&CARD) } else { 0 };
            if shared != 0 || card != 0 {
                tracing::info!(shared, card, "discarded idle buffers made ahead under memory pressure");
            }
        }
        if ram_pressure || allocation_refused {
            std::thread::sleep(SAMPLE_INTERVAL);
            continue;
        }
        let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner()).buffers.len();
        let card = CARD.lock().unwrap_or_else(|e| e.into_inner()).buffers.len();
        let card_wanted = CARD_WANTED.load(Ordering::Relaxed);
        // On the card only while it has room to spare: a store there must not take what
        // textures need (seven tenths of the budget; the title's own copies stop at eight).
        let shared_room = !shared_pressure && shared < want && now >= retry_shared
            && has_refill_room(shared_buffer_budget(host.shared_video_memory(), || host.local_video_memory()));
        let tried_shared = shared_room && refill(&SHARED, now, &mut retry_shared, || {
            if crate::residency::upload_refused() {
                return None;
            }
            host.shared_buffer_now(SIZE).map(|(buffer, data)| Shared(buffer, data as usize))
        });
        let card_room = card_wanted && !vram_pressure && card < want && now >= retry_card
            && has_refill_room(host.local_video_memory());
        let tried_card = card_room && refill(&CARD, now, &mut retry_card, || {
            if crate::residency::upload_refused() {
                return None;
            }
            host.uav_buffer(SIZE).map(Card)
        });
        if !tried_shared && !tried_card {
            if !said && shared >= want && (card >= want || now >= retry_card && !card_room) && card_wanted {
                said = true;
                tracing::info!(
                    "buffers of 64 KiB made ahead (VICTORY_BUFFERS_AHEAD={}): {} the CPU maps, {} on the card, in store {:.1} s after \
                     the first title buffer got its copy on the card; taken meanwhile {} and {}; from now on {} are kept",
                    first(),
                    shared,
                    card,
                    began.elapsed().as_secs_f64(),
                    TAKEN[0].load(Ordering::Relaxed),
                    TAKEN[1].load(Ordering::Relaxed),
                    first().min(KEPT)
                );
                want = first().min(KEPT);
            }
            std::thread::sleep(if said { Duration::from_millis(20) } else { SAMPLE_INTERVAL });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_pressure_recovers_before_refilling() {
        assert!(!segment_pressure(false, 1000, 849));
        assert!(segment_pressure(false, 1000, 850));
        assert!(segment_pressure(true, 1000, 700));
        assert!(!segment_pressure(true, 1000, 699));
        assert!(segment_pressure(false, 0, 0));
    }

    #[test]
    fn refill_uses_the_applicable_segment_and_requires_a_reading() {
        let local = [100 * SIZE, 69 * SIZE];
        let shared = [200 * SIZE, 140 * SIZE];
        assert_eq!(shared_buffer_budget(None, || Some(local)), None);
        assert_eq!(shared_buffer_budget(Some(shared), || None), Some(shared));
        assert_eq!(shared_buffer_budget(Some([0, 0]), || Some(local)), Some(local));
        assert_eq!(shared_buffer_budget(Some([0, 0]), || None), None);
        assert!(has_refill_room(Some(local)));
        assert!(!has_refill_room(Some(shared)));
        assert!(!has_refill_room(None));
    }

    #[test]
    fn failed_refill_backs_off_without_losing_idle_or_taken_buffers() {
        let idle = Mutex::new(IdleBuffers { buffers: vec![1, 2], generation: 0 });
        let taken = idle.lock().unwrap().buffers.pop();
        let now = Instant::now();
        let mut retry_at = now;
        let calls = std::cell::Cell::new(0);
        let fail = || { calls.set(calls.get() + 1); None };
        assert!(refill(&idle, now, &mut retry_at, fail));
        assert!(!refill(&idle, now, &mut retry_at, fail));
        assert_eq!(calls.get(), 1);
        assert_eq!(discard_idle(&idle), 1);
        assert_eq!(taken, Some(2));
        assert!(refill(&idle, retry_at, &mut retry_at, || Some(3)));
        assert_eq!(idle.lock().unwrap().buffers, vec![3]);
    }

    #[test]
    fn an_in_flight_refill_cannot_repopulate_a_reclaimed_store() {
        let idle = Mutex::new(IdleBuffers::new());
        let now = Instant::now();
        let mut retry_at = now;
        assert!(refill(&idle, now, &mut retry_at, || {
            assert_eq!(discard_idle(&idle), 0);
            Some(1)
        }));
        assert!(idle.lock().unwrap().buffers.is_empty());
        assert!(refill(&idle, now, &mut retry_at, || Some(2)));
        assert_eq!(idle.lock().unwrap().buffers, [2]);
    }
}
