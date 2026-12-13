//! Stream a single run directly when the input already proves its order and disjointness.

/// Destination and source identity, byte offsets, length and accounting class.
pub(super) type Info = (usize, usize, u64, u64, u64, usize);

pub(super) enum Runs {
    Direct(usize),
    Striped { n: usize, stride: usize, order: [u8; 8] },
    Indexed(Vec<Vec<usize>>),
}

// If already in emission order and disjoint, the input itself is the sole run.
// The destination offset must still increase across source changes.
#[inline(always)]
fn linear(n: usize, info: &impl Fn(usize) -> Info) -> bool {
    if n == 0 {
        return false;
    }
    let (mut d, mut s, at, _, len, _) = info(0);
    let Some(mut end) = at.checked_add(len) else { return false };
    if len == 0 {
        return false;
    }
    for i in 1..n {
        let (dst, src, at, _, len, _) = info(i);
        if len == 0 || dst < d || (dst == d && (src < s || at < end)) {
            return false;
        }
        let Some(next) = at.checked_add(len) else { return false };
        (d, s, end) = (dst, src, next);
    }
    true
}

// A repeating sequence of distinct destinations needs no per-copy sort.
// Prove the exact same (destination, source, offset) order as indexed
// emission. Keep the indexed planner for overlaps and source changes.
#[inline(never)]
fn striped(n: usize, info: &impl Fn(usize) -> Info) -> Option<Runs> {
    let mut lanes = [(0usize, 0usize, 0u64); 8];
    let mut order = [0u8; 8];
    let mut stride = 0;
    let mut slot = 0;
    for i in 0..n {
        let (dst, src, at, _, len, _) = info(i);
        if len == 0 {
            return None;
        }
        let end = at.checked_add(len)?;
        if stride == 0 {
            if i > 0 && dst == lanes[0].0 {
                if i == 1 {
                    return None;
                }
                stride = i;
            } else {
                if i == lanes.len() || lanes[..i].iter().any(|l| l.0 == dst) {
                    return None;
                }
                lanes[i] = (dst, src, end);
                order[i] = i as u8;
                continue;
            }
        }
        let lane = &mut lanes[slot];
        slot += 1;
        if slot == stride {
            slot = 0;
        }
        if (dst, src) != (lane.0, lane.1) || at < lane.2 {
            return None;
        }
        lane.2 = end;
    }
    if stride == 0 {
        return None;
    }
    order[..stride].sort_unstable_by_key(|&i| lanes[i as usize].0);
    Some(Runs::Striped { n, stride, order })
}

pub(super) fn prepare(
    n: usize,
    info: impl Fn(usize) -> Info,
    fallback: impl FnOnce() -> Vec<Vec<usize>>,
) -> Runs {
    if linear(n, &info) {
        Runs::Direct(n)
    } else if n >= 16 && info(0).0 != info(1).0 && let Some(plan) = striped(n, &info) {
        plan
    } else {
        Runs::Indexed(fallback())
    }
}

impl Runs {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Direct(_) | Self::Striped { .. } => 1,
            Self::Indexed(r) => r.len(),
        }
    }
    pub(super) fn emit(
        &mut self,
        k: usize,
        info: impl Fn(usize) -> Info,
        batch: bool,
        mut copy: impl FnMut(usize, u64),
    ) {
        match self {
            Self::Direct(n) => send(0..*n, info, batch, copy),
            Self::Striped { n, stride, order } => {
                if batch {
                    for &start in &order[..*stride] {
                        send((start as usize..*n).step_by(*stride), &info, true, &mut copy);
                    }
                } else {
                    send(0..*n, info, false, copy);
                }
            }
            Self::Indexed(r) => emit(&mut r[k], info, batch, copy),
        }
    }
}

fn emit(
    run: &mut [usize],
    info: impl Fn(usize) -> Info,
    batch: bool,
    copy: impl FnMut(usize, u64),
) {
    if batch && run.len() > 2 {
        run.sort_unstable_by_key(|&i| {
            let c = info(i);
            (c.0, c.1, c.2)
        });
    }
    send(run.iter().copied(), info, batch, copy);
}

// Fold adjacent source and destination spans only within the same barrier
// interval and accounting class. Never read the next descriptor twice.
#[inline(always)]
fn send(
    indices: impl Iterator<Item = usize>,
    info: impl Fn(usize) -> Info,
    batch: bool,
    mut copy: impl FnMut(usize, u64),
) {
    if !batch {
        for i in indices {
            copy(i, info(i).4)
        }
        return;
    }
    let mut it = indices;
    let Some(mut first) = it.next() else { return };
    let mut current = info(first);
    for i in it {
        let next = info(i);
        let (dst, src, at, off, len, class) = current;
        if (dst, src, class) == (next.0, next.1, next.5)
            && at.checked_add(len) == Some(next.2)
            && off.checked_add(len) == Some(next.3)
            && let Some(total) = len.checked_add(next.4)
        {
            current.4 = total;
        } else {
            copy(first, len);
            first = i;
            current = next;
        }
    }
    copy(first, current.4);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sequence(v: &[Info], fast: bool, batch: bool) -> Vec<Vec<(usize, u64)>> {
        let fallback = || super::super::copy_runs_core(v.len(), |i| (v[i].0, v[i].2, v[i].4));
        let mut p = if fast {
            prepare(v.len(), |i| v[i], fallback)
        } else {
            Runs::Indexed(fallback())
        };
        (0..p.len())
            .map(|k| {
                let mut ops = vec![];
                p.emit(k, |i| v[i], batch, |i, n| ops.push((i, n)));
                ops
            })
            .collect()
    }

    #[test]
    fn striped_uploads_preserve_merging_order_and_fallbacks() {
        for width in 2..=9 {
            for n in 16..=67 {
                let mut v: Vec<Info> = (0..n).map(|i| {
                    let dst = width - i % width;
                    let at = (i / width) as u64 * 64;
                    (dst, dst + 3, at, at, 64, 0)
                }).collect();
                assert_eq!(striped(n, &|i| v[i]).is_some(), width <= 8);
                for batch in [false, true] {
                    assert_eq!(sequence(&v, true, batch), sequence(&v, false, batch));
                }
                if width <= 8 {
                    assert_eq!(sequence(&v, true, true)[0].len(), width);
                }
                let saved = v[n - 1];
                for change in [0, 1, 2, 3, 4] {
                    let last = &mut v[n - 1];
                    *last = saved;
                    match change {
                        0 => last.0 += 1,
                        1 => last.1 += 1,
                        2 => last.2 = 0,
                        3 => last.4 = 0,
                        _ => last.2 = u64::MAX,
                    }
                    assert!(striped(n, &|i| v[i]).is_none());
                }
            }
        }
    }

    #[test]
    fn direct_only_for_disjoint_writes_in_emission_order() {
        let mut v = vec![
            (1, 1, 0, 0, 4, 0),
            (1, 1, 4, 4, 4, 0),
            (1, 1, 8, 8, 4, 1),
            (2, 1, 0, 0, 4, 0),
        ];
        assert!(linear(v.len(), &|i| v[i]));
        assert_eq!(sequence(&v, true, true), [vec![(0, 8), (2, 4), (3, 4)]]);
        assert_eq!(sequence(&v, true, false), sequence(&v, false, false));
        for bad in [
            (1, 1, 3, 4, 4, 0),
            (1, 0, 4, 4, 4, 0),
            (0, 1, 4, 4, 4, 0),
            (1, 1, 4, 4, 0, 0),
            (1, 1, u64::MAX, 4, 4, 0),
        ] {
            v[1] = bad;
            assert!(!linear(v.len(), &|i| v[i]));
        }
        assert_eq!(prepare(0, |_| unreachable!(), Vec::new).len(), 0);
    }

    #[test]
    fn direct_and_indexed_emission_agree() {
        let mut seed = 391u64;
        for trial in 0..1200 {
            let mut v = vec![];
            for i in 0..trial % 97 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let d = (seed >> 60) as usize % 3;
                let pos = match trial % 4 {
                    0 => i * 8,
                    1 => ((seed >> 30) % 4) * 7,
                    2 => 0,
                    _ => (seed >> 31) % 48,
                };
                let len = if trial % 4 == 3 { 1 + seed % 20 } else { 7 };
                v.push((d, 2, pos, i * 32, len, i as usize % 2));
            }
            for batch in [false, true] {
                assert_eq!(sequence(&v, true, batch), sequence(&v, false, batch));
            }
        }
    }

    #[test]
    fn direct_emission_preserves_order_and_source_gaps() {
        let mut v = Vec::new();
        for i in 0..512u64 {
            v.push((
                (i / 128) as usize,
                (i / 32) as usize,
                i * 4,
                i * 4 + i / 7,
                4,
                (i / 9) as usize % 2,
            ));
        }
        assert!(linear(v.len(), &|i| v[i]));
        for batch in [false, true] {
            assert_eq!(sequence(&v, true, batch), sequence(&v, false, batch));
        }
        // A source change does not allow overlap in the same destination.
        v[32].2 = v[31].2;
        assert!(!linear(v.len(), &|i| v[i]));
    }
}
