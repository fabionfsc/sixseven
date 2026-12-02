use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// CPU snapshot capacity attached to a shadow, including between submissions.
pub(super) struct Attached<'a> {
    buffer: Vec<u8>,
    bytes: &'a AtomicU64,
}

impl<'a> Attached<'a> {
    pub(super) fn new(buffer: Vec<u8>, bytes: &'a AtomicU64) -> Self {
        bytes.fetch_add(buffer.capacity() as u64, Relaxed);
        Self { buffer, bytes }
    }

    pub(super) fn as_ptr(&self) -> *const u8 {
        self.buffer.as_ptr()
    }

    pub(super) fn as_mut_ptr(&mut self) -> *mut u8 {
        self.buffer.as_mut_ptr()
    }

    pub(super) fn into_buffer(mut self) -> Vec<u8> {
        self.bytes.fetch_sub(self.buffer.capacity() as u64, Relaxed);
        std::mem::take(&mut self.buffer)
    }
}

impl Drop for Attached<'_> {
    fn drop(&mut self) {
        if self.buffer.capacity() != 0 {
            self.bytes.fetch_sub(self.buffer.capacity() as u64, Relaxed);
        }
    }
}

/// Returned CPU snapshots, sorted largest first, with owned capacity counted.
pub(super) struct Pool {
    buffers: Vec<Vec<u8>>,
    bytes: usize,
}

impl Pool {
    pub(super) const fn new() -> Self {
        Self { buffers: Vec::new(), bytes: 0 }
    }

    pub(super) fn take(&mut self, bytes: usize) -> Option<Vec<u8>> {
        let most = bytes.saturating_mul(4).max(1 << 20);
        let index = self.buffers.iter().rposition(|buffer| (bytes..=most).contains(&buffer.capacity()))?;
        let buffer = self.buffers.remove(index);
        self.bytes -= buffer.capacity();
        Some(buffer)
    }

    pub(super) fn give(&mut self, mut buffer: Vec<u8>, limit: usize, count: usize) -> Vec<Vec<u8>> {
        let capacity = buffer.capacity();
        if capacity == 0 || capacity > limit || count == 0 {
            let mut freed = self.trim(limit, count);
            freed.push(buffer);
            return freed;
        }
        buffer.clear();
        let index = self.buffers.partition_point(|other| other.capacity() >= capacity);
        self.buffers.insert(index, buffer);
        self.bytes += capacity;
        self.trim(limit, count)
    }

    pub(super) fn trim(&mut self, limit: usize, count: usize) -> Vec<Vec<u8>> {
        if self.bytes <= limit && self.buffers.len() <= count {
            return Vec::new();
        }
        if limit == 0 || count == 0 {
            self.bytes = 0;
            return std::mem::take(&mut self.buffers);
        }
        // An oversized buffer can become ineligible when memory pressure rises.
        let first_fit = self.buffers.partition_point(|buffer| buffer.capacity() > limit);
        let mut freed = self.buffers.drain(..first_fit).collect::<Vec<_>>();
        self.bytes -= freed.iter().map(Vec::capacity).sum::<usize>();
        while self.bytes > limit || self.buffers.len() > count {
            let buffer = self.buffers.pop().expect("snapshot pool bytes count occupied buffers");
            self.bytes -= buffer.capacity();
            freed.push(buffer);
        }
        freed
    }

    pub(super) fn usage(&self) -> (u64, u64) {
        (self.buffers.len() as u64, self.bytes as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::{Attached, Pool};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    #[test]
    fn attached_snapshot_capacity_follows_checkout_return_and_drop() {
        let bytes = AtomicU64::new(0);
        let mut pool = Pool::new();
        pool.give(Vec::with_capacity(64), 256, 8);
        let first = Attached::new(pool.take(32).unwrap(), &bytes);
        let second = Attached::new(Vec::with_capacity(128), &bytes);
        assert_eq!(pool.usage(), (0, 0));
        assert_eq!(bytes.load(Relaxed), 192);
        assert!(pool.give(first.into_buffer(), 256, 8).is_empty());
        assert_eq!(pool.usage(), (1, 64));
        assert_eq!(bytes.load(Relaxed), 128);
        drop(second);
        assert_eq!(bytes.load(Relaxed), 0);
        assert_eq!(pool.usage(), (1, 64));
    }

    #[test]
    fn oversized_snapshot_never_bypasses_byte_limit() {
        let mut pool = Pool::new();
        assert_eq!(pool.give(Vec::with_capacity(512), 256, 8).len(), 1);
        assert_eq!(pool.usage(), (0, 0));
    }

    #[test]
    fn pressure_drops_oversized_idle_buffers_but_keeps_a_fitting_one() {
        let mut pool = Pool::new();
        for bytes in [256, 64, 32] {
            assert!(pool.give(vec![7; bytes], 512, 8).is_empty());
        }
        let guarded = Mutex::new(pool);
        let released = super::super::trim_snapshot_pool(guarded.lock().unwrap(), 64, 8);
        assert_eq!(released, 288);
        let mut pool = guarded.into_inner().unwrap();
        assert_eq!(pool.usage(), (1, 64));
        let reused = pool.take(48).unwrap();
        assert_eq!(reused.capacity(), 64);
        assert!(reused.is_empty());
        assert_eq!(pool.usage(), (0, 0));
        assert_eq!(pool.give(reused, 0, 8).len(), 1);
    }

    #[test]
    fn returns_obey_byte_and_count_limits_and_take_prefers_best_fit() {
        let mut pool = Pool::new();
        for bytes in [32, 96, 64] {
            pool.give(Vec::with_capacity(bytes), 160, 2);
        }
        assert_eq!(pool.usage(), (2, 160));
        assert_eq!(pool.take(32).unwrap().capacity(), 64);
        assert_eq!(pool.usage(), (1, 96));
        assert_eq!(pool.trim(0, 8).len(), 1);
        assert_eq!(pool.usage(), (0, 0));
    }
}
