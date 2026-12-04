/// The headroom kept for work outside the speculative texture queue.
const REAL_MARGIN: u64 = 256 << 20;

pub(super) fn real_line(budget: u64) -> u64 {
    budget.saturating_sub(REAL_MARGIN)
}

pub(super) fn headroom(budget: u64, used: u64, enabled: bool) -> u64 {
    if enabled {
        real_line(budget).saturating_sub(used)
    } else {
        u64::MAX
    }
}

pub(super) fn with_local_growth_budget<T>(
    bytes: u64,
    enabled: bool,
    can_allocate: impl Fn() -> bool,
    sample: impl FnOnce() -> Option<[u64; 2]>,
    allocate: impl FnOnce() -> T,
) -> Option<T> {
    if !can_allocate() {
        return None;
    }
    if !enabled {
        return Some(allocate());
    }
    // A heap and a committed texture must not both spend the same headroom.
    static GROWTH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _growth = GROWTH.lock().unwrap_or_else(|e| e.into_inner());
    (can_allocate()
        && sample().is_none_or(|[budget, used]| bytes <= headroom(budget, used, true))
        && can_allocate())
        .then(allocate)
}

fn shared_headroom(budget: u64, used: u64) -> u64 {
    (budget / 4 * 3).saturating_sub(used)
}

pub(super) fn shared_allocation_fits(memory: Option<[u64; 2]>, bytes: u64) -> bool {
    memory.is_some_and(|[budget, used]| budget != 0 && bytes <= shared_headroom(budget, used))
}

pub(super) fn non_local_texture_budget(
    memory_is_uma: Option<bool>,
    sample: impl FnOnce() -> Option<[u64; 2]>,
) -> Option<[u64; 2]> {
    // On UMA, both the default texture heap and custom L0 backing use the
    // local segment. The non-local budget cannot admit either allocation.
    (memory_is_uma != Some(true)).then(sample).flatten()
}

pub(super) fn shared_fallback(
    local_room: bool,
    enabled: bool,
    sample: impl FnOnce() -> Option<[u64; 2]>,
) -> bool {
    !local_room && enabled && shared_allocation_fits(sample(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIB: u64 = 1 << 20;

    #[test]
    fn dxgi_budget_drops_close_admission_until_headroom_returns() {
        let used = 7_000 * MIB;
        assert_eq!(headroom(8_000 * MIB, used, true), 744 * MIB);
        assert_eq!(headroom(7_256 * MIB, used, true), 0);
        assert_eq!(headroom(6_800 * MIB, used, true), 0);
        assert_eq!(headroom(7_320 * MIB, used, true), 64 * MIB);
    }

    #[test]
    fn growth_accounts_for_a_whole_block_and_shared_fallback() {
        let available = headroom(7_288 * MIB, 7_000 * MIB, true);
        assert!(4 * MIB <= available);
        assert!(64 * MIB > available);
        assert_eq!(shared_headroom(8_000 * MIB, 5_992 * MIB), 8 * MIB);
        assert_eq!(shared_headroom(8_000 * MIB, 6_010 * MIB), 0);
    }

    #[test]
    fn concurrent_growth_cannot_spend_the_same_headroom() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        use std::sync::mpsc::{RecvTimeoutError, channel};
        use std::time::Duration;

        let budget = 320 * MIB;
        let used = &AtomicU64::new(0);
        let sample = move || Some([budget, used.load(Relaxed)]);
        let timeout = Duration::from_secs(3);
        std::thread::scope(|scope| {
            let (allocating, first_allocating) = channel();
            let (finish, finish_first) = channel();
            let first = scope.spawn(move || {
                with_local_growth_budget(64 * MIB, true, || true, sample, move || {
                    allocating.send(()).unwrap();
                    finish_first.recv_timeout(timeout).unwrap();
                    used.store(64 * MIB, Relaxed);
                })
            });
            first_allocating.recv_timeout(timeout).unwrap();
            let (starting, second_started) = channel();
            let (sampling, second_sampled) = channel();
            let second = scope.spawn(move || {
                starting.send(()).unwrap();
                with_local_growth_budget(32 * MIB, true, || true, || {
                    sampling.send(()).unwrap();
                    sample()
                }, || panic!("the first allocation consumed the headroom"))
            });
            second_started.recv_timeout(timeout).unwrap();
            let premature = second_sampled.recv_timeout(Duration::from_millis(50));
            finish.send(()).unwrap();
            assert_eq!(first.join().unwrap(), Some(()));
            assert_eq!(second.join().unwrap(), None::<()>);
            assert_eq!(premature, Err(RecvTimeoutError::Timeout));
        });
    }

    #[test]
    fn oom_during_a_growth_wait_stops_the_next_speculative_allocation() {
        use std::cell::Cell;
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use std::sync::mpsc::channel;
        use std::time::Duration;

        let open = &AtomicBool::new(true);
        let timeout = Duration::from_secs(3);
        std::thread::scope(|scope| {
            let (allocating, first_allocating) = channel();
            let (finish, finish_first) = channel();
            let first = scope.spawn(move || {
                with_local_growth_budget(MIB, true, || true, || None, || {
                    allocating.send(()).unwrap();
                    finish_first.recv_timeout(timeout).unwrap();
                })
            });
            first_allocating.recv_timeout(timeout).unwrap();
            let (starting, second_started) = channel();
            let second = scope.spawn(move || {
                let entered = Cell::new(false);
                with_local_growth_budget(MIB, true, || {
                    let allowed = open.load(Relaxed);
                    if !entered.replace(true) {
                        starting.send(()).unwrap();
                    }
                    allowed
                }, || panic!("a paused attempt must not query DXGI"), || panic!("a paused attempt must not allocate"))
            });
            second_started.recv_timeout(timeout).unwrap();
            open.store(false, Relaxed);
            finish.send(()).unwrap();
            assert_eq!(first.join().unwrap(), Some(()));
            assert_eq!(second.join().unwrap(), None::<()>);
        });
        let open = Cell::new(true);
        assert_eq!(with_local_growth_budget(MIB, true, || open.get(), || {
            open.set(false);
            None
        }, || ()), None);
        assert_eq!(with_local_growth_budget(MIB, false, || false, || None, || ()), None);
        assert_eq!(with_local_growth_budget(MIB, true, || true, || None, || 42), Some(42));
    }

    #[test]
    fn shared_growth_requires_its_own_known_budget() {
        assert!(!shared_allocation_fits(None, MIB));
        assert!(!shared_allocation_fits(Some([0, 0]), MIB));
        assert!(shared_allocation_fits(Some([8_000 * MIB, 5_992 * MIB]), 8 * MIB));
        assert!(!shared_allocation_fits(Some([8_000 * MIB, 5_992 * MIB]), 8 * MIB + 1));
    }

    #[test]
    fn shared_fallback_uses_its_own_sample_only_when_needed() {
        let shared = || Some([8_000 * MIB, 5_992 * MIB]);
        assert!(shared_fallback(false, true, shared));
        assert!(!shared_fallback(false, true, || None));
        assert!(!shared_fallback(false, true, || Some([8_000 * MIB, 6_000 * MIB])));
        assert!(!shared_fallback(true, true, || panic!("local admission is open")));
        assert!(!shared_fallback(false, false, || panic!("shared fallback is disabled")));
    }

    #[test]
    fn unified_memory_has_no_non_local_texture_fallback() {
        let shared = || Some([8_000 * MIB, 5_992 * MIB]);
        let known_uma = non_local_texture_budget(Some(true), || panic!("UMA does not query non-local memory"));
        assert!(!shared_fallback(false, true, || known_uma));
        assert!(!shared_allocation_fits(known_uma, 8 * MIB));
        for architecture in [Some(false), None] {
            let budget = non_local_texture_budget(architecture, shared);
            assert!(shared_fallback(false, true, || budget));
            assert!(shared_allocation_fits(budget, 8 * MIB));
        }
        assert_eq!(non_local_texture_budget(None, || None), None);
    }

    #[test]
    fn tiny_budgets_saturate_and_the_override_disables_the_guard() {
        assert_eq!(headroom(128 * MIB, 0, true), 0);
        assert_eq!(headroom(0, u64::MAX, true), 0);
        assert_eq!(headroom(0, u64::MAX, false), u64::MAX);
    }
}
