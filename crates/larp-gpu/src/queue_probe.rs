//! CPU recording evidence, independent of DRED. Never infer GPU completion
//! from an entry here. The tail belongs to one recording of a host list.
use std::collections::VecDeque;


const LIMIT: usize = 16;

#[derive(Debug, Default)]
pub(super) struct History {
    pub(super) globals: VecDeque<(u64, [u32; 2], [u32; 2])>,
    pub(super) transitions: VecDeque<Transition>,
    count: u64,
    tail: VecDeque<(&'static str, u64, u64)>,
}

#[derive(Debug, Default)]
pub(super) struct Transition {
    pub entry: usize,
    pub resource: usize,
    pub layout: [u32; 2],
    pub sync: [u32; 2],
    pub access: [u32; 2],
    pub flags: u32,
    pub sub: [u32; 6],
    pub shape: [u32; 3],
    pub resource_flags: u32,
    pub prior: Option<u32>,
}

impl History {
    pub(super) fn global(&mut self, sync: [u32; 2], access: [u32; 2]) {
        if self.globals.len() == LIMIT {
            self.globals.pop_front();
        }
        self.globals.push_back((self.count, sync, access));
    }

    pub(super) fn transition(&mut self, t: Transition) {
        if self.transitions.len() == LIMIT {
            self.transitions.pop_front();
        }
        self.transitions.push_back(t);
    }

    pub(super) fn push(&mut self, op: &'static str, a: u64, b: u64) {
        self.count = self.count.saturating_add(1);
        if self.tail.len() == LIMIT {
            self.tail.pop_front();
        }
        self.tail.push_back((op, a, b));
    }

    pub(super) fn clear(&mut self) {
        self.count = 0;
        self.tail.clear();
        self.transitions.clear();
        self.globals.clear();
    }
}

#[derive(Debug, Default)]
pub(super) struct Run {
    pub sync: bool,
    pub prelude: bool,
    pub main: bool,
    pub copyback: bool,
    pub check: bool,
    pub deferred: bool,
}

impl Run {
    pub(super) fn len(&self) -> usize {
        [
            self.sync,
            self.prelude,
            self.main,
            self.copyback,
            self.check,
        ]
        .into_iter()
        .filter(|&v| v)
        .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_is_bounded_ordered_and_reset_per_recording() {
        let mut h = History::default();
        for n in 0..100 {
            h.push("copy", n, 2);
        }
        assert_eq!(h.count, 100);
        assert_eq!(h.tail.len(), LIMIT);
        assert_eq!(h.tail.front(), Some(&("copy", 84, 2)));
        assert_eq!(h.tail.back(), Some(&("copy", 99, 2)));
        h.clear();
        h.push("barrier", 1, 0);
        assert_eq!(h.count, 1);
        assert_eq!(h.tail.len(), 1);
        assert_eq!(h.tail.front(), Some(&("barrier", 1, 0)));
    }

    #[test]
    fn global_masks_are_bounded_grouped_and_cleared() {
        let mut h = History::default();
        for n in 0..20 {
            h.push("barriers", 1, 0);
            h.global([n, 2], [0, 4]);
        }
        assert_eq!(h.globals.len(), LIMIT);
        assert_eq!(h.globals.front(), Some(&(5, [4, 2], [0, 4])));
        h.clear();
        assert!(h.globals.is_empty());
    }

    #[test]
    fn transition_history_preserves_order_across_wrap() {
        let mut h = History::default();
        for entry in 0..23 {
            h.transition(Transition { entry, ..Default::default() });
        }
        assert_eq!(h.transitions.len(), LIMIT);
        assert!(h.transitions.iter().map(|t| t.entry).eq(7..23));
        h.clear();
        assert!(h.transitions.is_empty());
    }

    #[test]
    fn deferred_steps_do_not_imply_a_main_list() {
        let mut r = Run {
            deferred: true,
            ..Run::default()
        };
        assert_eq!(r.len(), 0);
        r.prelude = true;
        assert_eq!(r.len(), 1);
        assert!(!r.main);
        r.sync = true;
        r.main = true;
        r.copyback = true;
        r.check = true;
        assert_eq!(r.len(), 5);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a D3D12 adapter, GPU_TIMING=1"]
fn isolated_graphics_groups_on_hardware() {
    assert!(super::timing_on() && super::dred_on());
    let host = super::host().expect("hardware D3D12 host");
    let queue = crate::queues::GRAPHICS;
    let lists: Vec<_> = (0..32).map(|_| host.new_list().unwrap()).collect();
    let refs: Vec<_> = lists.iter().collect();
    for pass in 0..3 {
        for l in &lists {
            if pass > 0 {
                l.reset();
            }
            crate::barriers::sync_wait(l);
            l.close();
            let h = l.probe.lock().unwrap();
            assert_eq!(h.count, 1);
            assert_eq!(h.tail.front(), Some(&("sync wait", 0, 0)));
        }
        let prior = host.submitted.lock().unwrap()[queue];
        host.execute(&refs);
        let expected = host.submitted.lock().unwrap()[queue];
        assert!(expected >= prior + 32);
        // SAFETY: the host retains the graphics fence and device for this test.
        let done = unsafe { host.fences[queue].GetCompletedValue() };
        assert_ne!(done, u64::MAX);
        assert!(done >= expected);
        eprintln!("pass {pass}: fence {prior} -> {expected}, completed {done}");
    }
}
