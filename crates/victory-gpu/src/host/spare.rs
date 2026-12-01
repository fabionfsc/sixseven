/// Things of some sizes that nothing holds now, kept for whoever next asks
/// for one of the same size.
pub(super) struct Spare<T> {
    kept: Vec<(T, u64)>,
    bytes: u64,
}

impl<T> Spare<T> {
    pub(super) const fn new() -> Self {
        Spare { kept: Vec::new(), bytes: 0 }
    }

    /// A kept thing of `size` bytes, the one given last.
    pub(super) fn take(&mut self, size: u64) -> Option<T> {
        let at = self.kept.iter().rposition(|(_, s)| *s == size)?;
        self.bytes -= size;
        Some(self.kept.remove(at).0)
    }

    /// Removes the oldest entries until the cache fits the current limit.
    pub(super) fn trim(&mut self, limit: u64) -> Vec<(T, u64)> {
        if limit == 0 {
            self.bytes = 0;
            return std::mem::take(&mut self.kept);
        }
        if self.bytes <= limit {
            return Vec::new();
        }
        let mut count = 0;
        for (_, size) in &self.kept {
            self.bytes -= size;
            count += 1;
            if self.bytes <= limit {
                break;
            }
        }
        self.kept.drain(..count).collect()
    }

    /// Keeps `thing` (`size` bytes) unless that takes the kept bytes past
    /// `most`: then it comes back.
    pub(super) fn give(&mut self, thing: T, size: u64, most: u64) -> Option<T> {
        if size > most.saturating_sub(self.bytes) || self.bytes > most {
            return Some(thing);
        }
        self.bytes += size;
        self.kept.push((thing, size));
        None
    }
}

#[cfg(test)]
mod tests {
    use super::Spare;

    /// Kept things come back by size, the last given first, and nothing is
    /// kept past the limit.
    #[test]
    fn kept_things_come_back_by_size_within_the_limit() {
        let mut spare: Spare<u32> = Spare::new();
        assert_eq!(spare.take(4), None);
        assert_eq!(spare.give(1, 4, 10), None);
        assert_eq!(spare.give(2, 1, 10), None);
        assert_eq!(spare.give(3, 4, 10), None);
        assert_eq!(spare.bytes, 9);
        // Past the limit: handed back, nothing changes.
        assert_eq!(spare.give(4, 4, 10), Some(4));
        assert_eq!(spare.bytes, 9);
        assert_eq!(spare.take(2), None, "no thing of that size");
        assert_eq!(spare.take(4), Some(3));
        assert_eq!(spare.take(4), Some(1));
        assert_eq!(spare.take(4), None);
        assert_eq!(spare.take(1), Some(2));
        assert_eq!(spare.bytes, 0);
        assert!(spare.kept.is_empty());
    }
    #[test]
    fn trimming_keeps_recent_chunks_and_updates_accounting() {
        let mut spare = Spare::new();
        assert_eq!(spare.give(1, 4, 10), None);
        assert_eq!(spare.give(2, 2, 10), None);
        assert_eq!(spare.give(3, 4, 10), None);
        assert_eq!(spare.trim(6), vec![(1, 4)]);
        assert_eq!(spare.bytes, 6);
        assert_eq!(spare.give(4, 2, 6), Some(4));
        assert_eq!(spare.trim(0), vec![(2, 2), (3, 4)]);
        assert_eq!(spare.bytes, 0);
    }
}
