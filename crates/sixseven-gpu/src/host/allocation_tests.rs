use super::{AllocationOom, retry_allocation};
use std::cell::Cell;
use std::sync::{atomic::AtomicU64, mpsc::channel};
use std::time::Duration;
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};

#[test]
fn only_memory_failures_with_reclaim_get_one_retry() {
    for (error, freed, expected_calls, outcome) in [
        (E_OUTOFMEMORY, true, 2, Some(AllocationOom::RetryFailed)),
        (E_OUTOFMEMORY, false, 1, Some(AllocationOom::NoRetry)),
        (E_INVALIDARG, true, 1, None),
    ] {
        let calls = Cell::new(0);
        let reclaim_calls = Cell::new(0);
        let signals = Cell::new(0);
        let (made, got) = retry_allocation::<()>(
            &AtomicU64::new(10),
            || { calls.set(calls.get() + 1); Err(error.into()) },
            || {
                assert_eq!(signals.get(), 1, "pressure must be signaled before reclaim");
                reclaim_calls.set(reclaim_calls.get() + 1);
                freed
            },
            || signals.set(signals.get() + 1),
        );
        assert_eq!(calls.get(), expected_calls);
        assert_eq!(reclaim_calls.get(), u32::from(error == E_OUTOFMEMORY));
        assert_eq!(signals.get(), expected_calls * u32::from(error == E_OUTOFMEMORY));
        assert_eq!(made.unwrap_err().code(), error);
        assert_eq!(got, outcome);
    }
}

#[test]
fn creation_can_succeed_after_reclaim() {
    let reclaimed = Cell::new(false);
    let signals = Cell::new(0);
    let (made, outcome) = retry_allocation(
        &AtomicU64::new(0),
        || reclaimed.get().then_some(42).ok_or_else(|| E_OUTOFMEMORY.into()),
        || { reclaimed.set(true); true },
        || signals.set(signals.get() + 1),
    );
    assert_eq!(made.unwrap(), 42);
    assert_eq!(outcome, Some(AllocationOom::Recovered));
    assert_eq!(signals.get(), 1);
}

#[test]
fn allocation_can_retry_after_another_thread_drains_the_pools() {
    let generation = AtomicU64::new(0);
    let (started, first_attempt) = channel();
    let (finished, reclaim_finished) = channel();
    let timeout = Duration::from_secs(5);
    std::thread::scope(|scope| {
        let generation = &generation;
        let other = scope.spawn(move || {
            let calls = Cell::new(0);
            let result = retry_allocation(
                generation,
                || {
                    let call = calls.get();
                    calls.set(call + 1);
                    if call == 0 {
                        started.send(()).unwrap();
                        reclaim_finished.recv_timeout(timeout).unwrap();
                        Err(E_OUTOFMEMORY.into())
                    } else {
                        Ok(42)
                    }
                },
                || false,
                || {},
            );
            assert_eq!(calls.get(), 2);
            result
        });
        first_attempt.recv_timeout(timeout).unwrap();
        let (_, outcome) = retry_allocation::<()>(generation, || Err(E_OUTOFMEMORY.into()), || true, || {});
        assert_eq!(outcome, Some(AllocationOom::RetryFailed));
        finished.send(()).unwrap();

        let (result, outcome) = other.join().unwrap();
        assert_eq!(result.unwrap(), 42);
        assert_eq!(outcome, Some(AllocationOom::ConcurrentRecovered));
    });
}

#[test]
fn concurrent_reclaim_retry_failure_keeps_the_final_error() {
    use std::sync::atomic::Ordering;

    let generation = AtomicU64::new(0);
    let signals = Cell::new(0);
    let (result, outcome) = retry_allocation::<()>(
        &generation,
        || {
            if generation.load(Ordering::Relaxed) == 0 {
                // Model a second caller completing reclaim during the initial allocation.
                generation.fetch_add(1, Ordering::Release);
                Err(E_OUTOFMEMORY.into())
            } else {
                Err(E_INVALIDARG.into())
            }
        },
        || false,
        || signals.set(signals.get() + 1),
    );
    assert_eq!(result.unwrap_err().code(), E_INVALIDARG);
    assert_eq!(outcome, Some(AllocationOom::ConcurrentRetryFailed));
    assert_eq!(signals.get(), 1);
}
