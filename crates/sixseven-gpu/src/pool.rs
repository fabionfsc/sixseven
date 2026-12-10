//! Host memory for the textures the title fills, and for their staging
//! buffers, cut from blocks made once.
//!
//! Each such texture had an allocation of its own and its staging buffer
//! another. On an RX 7900 XTX an allocation takes about 310 microseconds
//! whatever its size, on one thread (`texture::allocation_costs`), and a
//! texture cut from a block 6: the pass that makes the textures shaders
//! pick by index (`draw.rs` `heap_textures`) got through 350-500 of the
//! 24,000 queued when the world loads in each of its 250 ms turns, some
//! forty seconds of a world without its textures.
//! `SIXSEVEN_TEXTURE_POOL=0` makes every one an allocation of its own again.
//!
//! A piece given back is used again only two seconds later (nothing the card
//! was told before that is still running: Windows resets a card that takes
//! that long over one submission), and by then no list names it (the owners' rule, as for allocations of their own): a
//! texture's piece comes back when the last reference to the host texture
//! goes (an object of ours the texture holds says so), a staging buffer's
//! when the last list that recorded its copy is reset.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// Bytes of a block; pieces of more than half of one are not pooled (with
/// blocks made ahead, [`ahead`]: of more than one). Texture blocks in the
/// card's memory take [`texture_block`] instead.
const BLOCK: u64 = 64 << 20;

/// Bytes of a texture block in the card's memory: `SIXSEVEN_TEXTURE_BLOCK_MB`
/// (a power of two from 8 to 256; 64, [`BLOCK`], unless given).
///
/// A block goes back to the card only when no texture is left in it. In 20
/// minutes of play (2026-11-28, RTX 4070 SUPER, budget 11,013 MB) 1.1 to 1.9
/// GB lay free inside texture blocks while the card stood past its budget and
/// 24,000 textures were made in the PC's memory: smaller blocks empty sooner
/// (an experiment; pieces over half a block are allocations of their own).
fn texture_block() -> u64 {
    static SIZE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *SIZE.get_or_init(|| {
        std::env::var("SIXSEVEN_TEXTURE_BLOCK_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|mb| mb.is_power_of_two() && (8..=256).contains(mb))
            .map_or(BLOCK, |mb| mb << 20)
    })
}

/// Whether a piece is cut from the fullest block it fits in, not the first
/// (`SIXSEVEN_POOL_PACK=1`; off unless asked for): the emptiest blocks are
/// left to drain, so that they go back whole ([`texture_block`]'s reason).
fn pack() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIXSEVEN_POOL_PACK").is_some_and(|v| v == "1"))
}
/// Bytes of a PC-memory texture block; smaller so commit pressure does not
/// block pooling or force individual committed allocations.
const PC_BLOCK: u64 = 16 << 20;
/// Blocks with nothing in them that are kept.
const SPARE: usize = 2;
const EMERGENCY_SPARES: [usize; 2] = [0, 0];
/// The same while the card has room ([`room`]): 4 GiB of them.
const SPARE_KEPT: usize = 64;
/// The same of blocks of staging buffers, which are the PC's memory: run
/// crash-1 held 5.2 GB of them.
const STAGING_KEPT: usize = 8;
/// How many are kept now.
static SPARES: AtomicUsize = AtomicUsize::new(SPARE);
static HOST_SPARES: AtomicUsize = AtomicUsize::new(SPARE);

/// Trim empty blocks against the applicable DXGI segment and host pressure.
/// Called once per second with the local and host-buffer budgets and usage.
pub(crate) fn room(budgets: [Option<[u64; 2]>; 2], urgent: bool) -> u64 {
    let limits = if urgent {
        EMERGENCY_SPARES
    } else {
        spare_limits(budgets, crate::host::keep_freed(), crate::residency::pressured(), crate::residency::critical_memory())
    };
    let [limit, host_limit] = limits;
    SPARES.store(limit, Ordering::Relaxed);
    HOST_SPARES.store(host_limit, Ordering::Relaxed);
    trim_idle_blocks(limits)
}

/// Apply the emergency spare limits before retrying a failed allocation.
pub(crate) fn reclaim_idle_blocks() -> u64 {
    trim_idle_blocks(EMERGENCY_SPARES)
}

fn trim_idle_blocks([local_limit, host_limit]: [usize; 2]) -> u64 {
    let tick = now();
    // A full pool can become idle while another subsystem needs the VRAM.
    // A busy allocator observes the new limit on its next allocation or tick.
    let textures = reclaim_pool(&TEXTURES, tick, local_limit);
    let staging = reclaim_pool(&STAGING, tick, host_limit);
    let pc_textures = reclaim_pool(&PC_TEXTURES, tick, host_limit);
    let tiles = if local_limit == 0 { crate::tiles::reclaim_idle_heaps() } else { 0 };
    textures + staging + pc_textures + tiles
}

fn reclaim_pool<B: Clone>(pool: &Mutex<Pool<B>>, tick: u64, limit: usize) -> u64 {
    const BATCH: usize = 32;
    let Ok(mut state) = pool.try_lock() else { return 0 };
    state.update_spares(tick, limit);
    let mut remaining = state.blocks.len();
    let mut bytes = 0;
    loop {
        if remaining == 0 {
            break;
        }
        let mut detached = std::array::from_fn::<_, BATCH, _>(|_| None);
        let mut count = 0;
        let batch = remaining.min(BATCH);
        bytes += state.trim_empty(batch, |block| {
            detached[count] = Some(block);
            count += 1;
        });
        drop(state);
        // Heap and upload buffer destruction can enter the driver. Keep the
        // detach storage on the stack so OOM cannot force a drop under lock.
        drop(detached);
        remaining -= count;
        if count < batch || remaining == 0 {
            break;
        }
        let Ok(next) = pool.try_lock() else { break };
        state = next;
    }
    bytes
}

fn spare_limits([local, host_memory]: [Option<[u64; 2]>; 2], keep: bool, pressure: bool, critical: bool) -> [usize; 2] {
    use crate::residency::segment_at_or_above;

    let keep = keep && !pressure;
    let host_limit = if critical || segment_at_or_above(host_memory, 100) == Some(true) {
        0
    } else if pressure || segment_at_or_above(host_memory, 85) == Some(true) {
        1
    } else {
        spares(host_memory, keep)
    };
    let local_limit = if segment_at_or_above(local, 100) == Some(true) {
        0
    } else {
        spares(local, keep)
    };
    [local_limit, host_limit]
}

fn spares(memory: Option<[u64; 2]>, keep: bool) -> usize {
    match memory {
        Some([budget, used]) if keep && u128::from(used) * 100 < u128::from(budget) * 85 => SPARE_KEPT,
        _ => SPARE,
    }
}

/// Milliseconds until a piece given back is used again. (It was three
/// frames, a tenth of a second while the title shows a loading screen at 30
/// a second, with up to 18 submissions in the air.)
const REST: u64 = 2500;

fn now() -> u64 {
    crate::host::now_ms()
}

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIXSEVEN_TEXTURE_POOL").is_none_or(|v| v != "0"))
}

/// How many blocks of textures are made ahead, so that one has been there
/// for a while when its first piece is taken (`SIXSEVEN_RIPE_BLOCKS`, 12;
/// 0: none, and new blocks are used at once, as before).
///
/// A page fault of lists already on the card, in a texture made the same
/// tenth of a second as the first piece of a block made for it, lost the
/// device in runs n08 and n11 (2026-11-25): the title gives a slot that
/// those lists read by index a new texture. Why the card does not have the
/// new block's addresses yet is not known (n11 waited for `MakeResident`;
/// `indirect::tests::new_blocks_under_readers` never loses it). A block that
/// every submission begun before its making has left behind ([`Ripe`]) has
/// no such lists: pieces are cut from those first.
fn ahead() -> usize {
    static AHEAD: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *AHEAD.get_or_init(|| std::env::var("SIXSEVEN_RIPE_BLOCKS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(12))
}

/// Submissions begun and finished ([`crate::host::submissions`]), and how
/// many blocks to make ahead (0: every block is ripe at once).
#[derive(Clone, Copy)]
struct Ripe {
    started: u64,
    finished: u64,
    ahead: usize,
    allow_speculative_growth: fn() -> bool,
    speculative_growth: bool,
}

impl Ripe {
    const ALL: Ripe = Ripe { started: 0, finished: 0, ahead: 0, allow_speculative_growth: || true, speculative_growth: false };

    fn now(speculative_growth: bool) -> Ripe {
        let (started, finished) = crate::host::submissions();
        Ripe { started, finished, ahead: ahead(), allow_speculative_growth: || !crate::residency::upload_refused(), speculative_growth }
    }

    fn is<B>(self, block: &Block<B>) -> bool {
        self.ahead == 0 || block.made <= self.finished
    }
}

/// Pieces cut from blocks that were not ripe, for want of a ripe one.
static UNRIPE: AtomicU64 = AtomicU64::new(0);

/// The free ranges of a block: start and length, never two that touch; and
/// their bytes.
struct Ranges(BTreeMap<u64, u64>, u64);

impl Ranges {
    fn new(size: u64) -> Ranges {
        Ranges(BTreeMap::from([(0, size)]), size)
    }

    /// The tightest place for `len` bytes at a multiple of `align`: the free
    /// range with the least left over after the alignment, the lowest such on
    /// a tie; an exact fit ends the look. First-fit took the lowest place
    /// always, so small pieces were cut from a block's big ranges while its
    /// small holes stayed: the holes never joined into a whole block for
    /// [`Pool::reclaim`] to give back, and 1.1 to 1.9 GB stood free in blocks
    /// while new textures went to the PC's memory (2026-11-28, RTX 4070 SUPER).
    /// The free range's start and length, and the place.
    fn place(&self, len: u64, align: u64) -> Option<(u64, u64, u64)> {
        if align == 0 || len > self.1 {
            return None;
        }
        let mut best: Option<(u64, u64, u64, u64)> = None;
        for (&start, &size) in self.0.iter() {
            let Some(at) = start.checked_next_multiple_of(align) else {
                continue;
            };
            let Some(leftover) = size.checked_sub(at - start).and_then(|bytes| bytes.checked_sub(len)) else {
                continue;
            };
            if leftover == 0 {
                return Some((start, size, at));
            }
            // Ascending starts: a strict less keeps the lowest on a tie.
            if best.is_none_or(|(left, ..)| leftover < left) {
                best = Some((leftover, start, size, at));
            }
        }
        best.map(|(_, start, size, at)| (start, size, at))
    }

    /// Takes the tightest place for `len` bytes at a multiple of `align`.
    fn take(&mut self, len: u64, align: u64) -> Option<u64> {
        let place = self.place(len, align)?;
        Some(self.reserve(place, len))
    }

    /// Reserves a placement returned by `place` without searching the ranges again.
    fn reserve(&mut self, (start, size, at): (u64, u64, u64), len: u64) -> u64 {
        self.1 -= len;
        self.0.remove(&start);
        if at > start {
            self.0.insert(start, at - start);
        }
        if at + len < start + size {
            self.0.insert(at + len, start + size - at - len);
        }
        at
    }

    fn give(&mut self, mut start: u64, mut len: u64) {
        self.1 += len;
        if let Some((&before, &size)) = self.0.range(..start).next_back()
            && before + size == start
        {
            self.0.remove(&before);
            (start, len) = (before, len + size);
        }
        if let Some(size) = self.0.remove(&(start + len)) {
            len += size;
        }
        self.0.insert(start, len);
    }

    fn whole(&self, size: u64) -> bool {
        self.0.get(&0) == Some(&size)
    }

    /// The longest free range.
    fn longest(&self) -> u64 {
        self.0.values().copied().max().unwrap_or(0)
    }
}

/// A part of a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    block: usize,
    start: u64,
    len: u64,
}

struct Block<B> {
    memory: B,
    free: Ranges,
    /// The end of the highest piece ever taken: above it the memory is as
    /// it was made (zeros).
    used_to: u64,
    /// The newest submission begun when it was made ([`Ripe`]).
    made: u64,
    /// When that was (ms).
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    since: u64,
}

struct Pool<B> {
    /// `None`: a block let go, its place to be used again.
    blocks: Vec<Option<Block<B>>>,
    /// Pieces given back, and when each may be used again.
    resting: VecDeque<(u64, Piece)>,
    /// Bytes of the pieces resting: free in the blocks, but not to be taken
    /// until each has rested ([`REST`]).
    resting_bytes: u64,
    /// The empty blocks it was last told to keep, and the most it keeps.
    spare: usize,
    most: usize,
    block_size: u64,
    host_memory: bool,
    retry_growth_at: u64,
    retry_speculative_at: u64,
}

impl<B: Clone> Pool<B> {
    /// `block_size` 0: [`texture_block`].
    const fn new(most: usize, block_size: u64) -> Pool<B> {
        Pool { blocks: Vec::new(), resting: VecDeque::new(), resting_bytes: 0, spare: 0, most, block_size, host_memory: false, retry_growth_at: 0, retry_speculative_at: 0 }
    }

    const fn in_host_memory(mut self) -> Self {
        self.host_memory = true;
        self
    }

    fn size(&self) -> u64 {
        if self.block_size == 0 { texture_block() } else { self.block_size }
    }

    /// A piece of `len` bytes and the memory it lies in, and whether that
    /// part was ever used before; `make` makes a block when none has room.
    #[cfg(test)]
    fn take(&mut self, len: u64, align: u64, now: u64, mut make: impl FnMut() -> Option<B>) -> Option<(Piece, B, bool)> {
        self.take_ripe(len, align, now, Ripe::ALL, Some(|_| make()))
    }

    /// The same from a block that is ripe, if one has room; `make` makes one
    /// ahead too, when few are empty. `None` only searches existing blocks.
    fn take_ripe(
        &mut self,
        len: u64,
        align: u64,
        now: u64,
        ripe: Ripe,
        mut make: Option<impl FnMut(bool) -> Option<B>>,
    ) -> Option<(Piece, B, bool)> {
        // With blocks made ahead, what would be an allocation of its own (and
        // new when the card first reads it) lies in one of those too.
        let block_size = self.size();
        if len == 0 || len > if ripe.ahead > 0 { block_size } else { block_size / 2 } {
            return None;
        }
        let limit = if self.host_memory { &HOST_SPARES } else { &SPARES };
        let trim = self.update_spares(now, limit.load(Ordering::Relaxed));
        let mut found = None;
        if pack() {
            // The ripe block with the fewest free bytes that has a place.
            let fullest = self
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(i, block)| {
                    let block = block.as_ref().filter(|block| ripe.is(block))?;
                    Some(((block.free.1, i), block.free.place(len, align)?))
                })
                .min_by_key(|&(key, _)| key);
            if let Some(((_, i), place)) = fullest {
                found = Some((i, self.blocks[i].as_mut()?.free.reserve(place, len)));
            }
        } else {
            for (i, block) in self.blocks.iter_mut().enumerate() {
                if let Some(block) = block
                    && ripe.is(block)
                    && let Some(start) = block.free.take(len, align)
                {
                    found = Some((i, start));
                    break;
                }
            }
        }
        if found.is_none() && ripe.ahead > 0 {
            // Find the oldest fitting block, with the index breaking ties.
            let mut oldest = None;
            for (i, block) in self.blocks.iter().enumerate() {
                if let Some(block) = block
                    && !ripe.is(block)
                    && oldest.as_ref().is_none_or(|(key, _)| (block.made, i) < *key)
                    && let Some(place) = block.free.place(len, align)
                {
                    oldest = Some(((block.made, i), place));
                }
            }
            if let Some(((_, i), place)) = oldest {
                found = Some((i, self.blocks[i].as_mut()?.free.reserve(place, len)));
            }
        }
        // An empty block that satisfies this request is live once its range
        // is reserved. Trim the remaining spares before considering growth.
        if trim {
            self.trim_empty(usize::MAX, drop);
        }
        // A failed block must not trigger another driver call for each
        // small texture. Existing free ranges remain usable during backoff.
        let (i, start) = match found {
            Some(found) => found,
            None => {
                let memory = self.grow(now, ripe.speculative_growth, ripe.allow_speculative_growth, make.as_mut()?)?;
                let i = self.add(memory, ripe.started);
                (i, self.blocks[i].as_mut()?.free.take(len, align)?)
            }
        };
        if ripe.ahead > 0 {
            if !ripe.is(self.blocks[i].as_ref()?) {
                let n = UNRIPE.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_power_of_two() {
                    tracing::info!("textures cut from blocks made while lists ran that still run: {n}");
                }
            }
            // Cap speculative growth without disabling the placement policy.
            let target = ripe.ahead.min(self.spare);
            if target != 0 && (ripe.allow_speculative_growth)() && let Some(make) = make.as_mut() {
                let empty = self.blocks.iter().flatten().filter(|b| b.free.whole(block_size)).count();
                if empty < target && let Some(memory) = self.grow(now, true, ripe.allow_speculative_growth, make) {
                    self.add(memory, ripe.started);
                }
            }
        }
        let block = self.blocks[i].as_mut()?;
        let again = start < block.used_to;
        block.used_to = block.used_to.max(start + len);
        Some((Piece { block: i, start, len }, block.memory.clone(), again))
    }

    fn grow(&mut self, now: u64, speculative: bool, allow_speculative_growth: fn() -> bool, make: &mut impl FnMut(bool) -> Option<B>) -> Option<B> {
        // Speculative growth faces stricter admission rules than live requests.
        if now < self.retry_growth_at || (speculative && (now < self.retry_speculative_at || !allow_speculative_growth())) {
            return None;
        }
        let block = make(speculative);
        if block.is_none() {
            let retry_at = now.saturating_add(500);
            if speculative {
                self.retry_speculative_at = retry_at;
            } else {
                self.retry_growth_at = retry_at;
            }
        }
        block
    }

    fn add(&mut self, memory: B, made: u64) -> usize {
        let i = match self.blocks.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.blocks.push(None);
                self.blocks.len() - 1
            }
        };
        self.blocks[i] = Some(Block { memory, free: Ranges::new(self.size()), used_to: 0, made, since: crate::host::now_ms() });
        i
    }

    fn give(&mut self, piece: Piece, now: u64) {
        self.resting_bytes += piece.len;
        self.resting.push_back((now + REST, piece));
    }

    /// Returns a reservation after an unpublished resource was dropped.
    fn cancel(&mut self, piece: Piece) {
        let block = self.blocks[piece.block].as_mut().expect("a reserved piece keeps its block");
        block.free.give(piece.start, piece.len);
    }

    #[cfg(test)]
    fn reclaim(&mut self, now: u64, limit: usize, sweep: bool) -> u64 {
        let trim = self.update_spares(now, limit);
        if sweep || trim { self.trim_empty(usize::MAX, drop) } else { 0 }
    }

    /// Brings expired pieces back into the free ranges and updates the spare limit.
    /// Returns whether empty blocks should be checked against that limit.
    fn update_spares(&mut self, now: u64, limit: usize) -> bool {
        let block_size = self.size();
        let mut any = false;
        while let Some(&(ready, piece)) = self.resting.front()
            && ready <= now
        {
            self.resting.pop_front();
            self.resting_bytes -= piece.len;
            if let Some(block) = self.blocks[piece.block].as_mut() {
                block.free.give(piece.start, piece.len);
                any |= block.free.whole(block_size);
            }
        }
        let most = limit.min(self.most);
        let previous = std::mem::replace(&mut self.spare, most);
        any || most < previous
    }

    fn trim_empty(&mut self, max_blocks: usize, mut release: impl FnMut(Block<B>)) -> u64 {
        let block_size = self.size();
        let mut released = 0;
        let mut spare = 0;
        for block in &mut self.blocks {
            if block.as_ref().is_some_and(|b| b.free.whole(block_size)) {
                spare += 1;
                if spare > self.spare {
                    if released == max_blocks {
                        break;
                    }
                    release(block.take().expect("empty block has backing"));
                    released += 1;
                }
            }
        }
        released as u64 * block_size
    }

    /// Free ranges exclude both live pieces and pieces still resting.
    fn free_bytes(&self) -> u64 {
        self.blocks.iter().flatten().map(|block| block.free.1).sum()
    }

    /// Backing, quarantined bytes, free bytes, and largest contiguous free range.
    fn space_sample(&self) -> [u64; 4] {
        let mut backing = 0;
        let mut free = 0;
        let mut largest = 0;
        let size = self.size();
        for block in self.blocks.iter().flatten() {
            backing += size;
            free += block.free.1;
            largest = largest.max(block.free.longest());
        }
        [backing, self.resting_bytes, free, largest]
    }

    /// Bytes assigned to pieces, including allocations not yet published.
    fn held_bytes(&self, blocks: usize, free: u64) -> u64 {
        blocks as u64 * self.size() - free - self.resting_bytes
    }

    #[cfg(any(test, feature = "diagnostics"))]
    fn blocks(&self) -> usize {
        self.blocks.iter().flatten().count()
    }
}

/// A mapped upload buffer's memory.
#[derive(Clone)]
struct Upload(ID3D12Resource, *mut u8);
// SAFETY: the mapping is written by the owners of its pieces, each its own.
unsafe impl Send for Upload {}

static TEXTURES: Mutex<Pool<ID3D12Heap>> = Mutex::new(Pool::new(SPARE_KEPT, 0));
/// Local texture pool heaps successfully made resident, including spare refill.
pub(crate) static LOCAL_HEAPS_CREATED: AtomicU64 = AtomicU64::new(0);
static PC_TEXTURES: Mutex<Pool<ID3D12Heap>> = Mutex::new(Pool::new(STAGING_KEPT, PC_BLOCK).in_host_memory());
static STAGING: Mutex<Pool<Upload>> = Mutex::new(Pool::new(STAGING_KEPT, BLOCK).in_host_memory());

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bytes of the texture blocks no texture holds and no piece lies resting
/// in: the card's memory in use by us that new textures take first. Resting
/// pieces are not counted: they are free only once each has rested ([`REST`]),
/// and crediting them as room let the queue fill the card past its budget
/// while the holes they left could not be taken yet.
pub(crate) fn texture_room() -> u64 {
    lock(&TEXTURES).free_bytes()
}

/// Sample the card texture pool without waiting for an allocation or sweep.
pub(crate) fn texture_space_sample() -> Option<[u64; 4]> {
    TEXTURES.try_lock().ok().map(|pool| pool.space_sample())
}

/// Sample shared texture backing without blocking a frame on the pool lock.
pub(crate) fn shared_texture_space_sample() -> Option<[u64; 4]> {
    PC_TEXTURES.try_lock().ok().map(|pool| pool.space_sample())
}

/// For the frame-rate line: the texture blocks in the card's memory and what
/// lies free in them ([`texture_block`], [`pack`]).
pub(crate) fn log() {
    let (blocks, empty, resting, free, held, longest, thin) = {
        let Ok(pool) = TEXTURES.try_lock() else { return };
        let size = pool.size();
        let (mut blocks, mut empty, mut free, mut longest, mut thin) = (0, 0, 0, 0, 0);
        // Blocks under a quarter used and not empty: what keeps a block from
        // going back.
        for block in pool.blocks.iter().flatten() {
            let whole = block.free.whole(size);
            blocks += 1;
            empty += usize::from(whole);
            free += block.free.1;
            longest += block.free.longest();
            thin += usize::from(!whole && block.free.1 > size / 4 * 3);
        }
        let held = pool.held_bytes(blocks, free);
        (blocks, empty, pool.resting_bytes, free, held, longest / blocks.max(1) as u64, thin)
    };
    tracing::info!(
        "texture blocks: {blocks} of {} MB ({}), {} MB held by textures, {} MB free in them and {} MB resting before reuse; {empty} blocks \
         empty, {thin} under a quarter used; longest free range {} KB a block on average; since the start {} textures put in free \
         space of card blocks for want of room, {} found none (SIXSEVEN_PC_HOLES={})",
        texture_block() >> 20,
        if pack() { "pieces from the fullest block, SIXSEVEN_POOL_PACK=1" } else { "pieces from the first block with room" },
        held >> 20,
        free >> 20,
        resting >> 20,
        longest >> 10,
        HOLES_USED[0].load(Ordering::Relaxed),
        HOLES_USED[1].load(Ordering::Relaxed),
        u8::from(holes_first()),
    );
}

/// For the memory line: blocks of textures and of staging buffers, in MiB.
#[cfg(feature = "diagnostics")]
pub(crate) fn memory() -> [u64; 2] {
    [lock(&TEXTURES).blocks() as u64 * (texture_block() >> 20), lock(&STAGING).blocks() as u64 * (BLOCK >> 20)]
}

/// Part of a block of mapped upload memory, back in the pool when dropped.
pub(crate) struct StagingPiece(Piece);

impl Drop for StagingPiece {
    fn drop(&mut self) {
        lock(&STAGING).give(self.0, now());
    }
}

/// `bytes` of upload memory, all zeros: the buffer it lies in, where in
/// that buffer, and its mapping. `None`: not pooled.
pub(crate) fn staging(host: &crate::host::Host, bytes: u64) -> Option<(StagingPiece, ID3D12Resource, u64, *mut u8)> {
    if !on() {
        return None;
    }
    // Copies from a buffer begin at multiples of 512.
    let bytes = bytes.checked_next_multiple_of(512)?;
    let ripe = Ripe { speculative_growth: crate::texture::speculative_staging(), ..Ripe::ALL };
    let make = |_| {
        // Only gate speculative bindless prefetch on staging-pool growth
        // headroom; table-bound textures and decoration bakes are sampled
        // immediately and would otherwise read uninitialized/reused VRAM.
        let (buffer, data) = crate::texture::allocate_staging(host, BLOCK)?;
        crate::host::name(&buffer, || "staging of textures (a block)".into());
        Some(Upload(buffer, data))
    };
    let (piece, memory, again) = {
        let mut pool = lock(&STAGING);
        // A reuse-only pass can use free pieces without recording a fake
        // allocation failure or starting the pool's growth backoff.
        let make = crate::texture::staging_growth_allowed().then_some(make);
        pool.take_ripe(bytes, 512, now(), ripe, make)?
    };
    let owned = StagingPiece(piece);
    // SAFETY: the piece lies in the block's mapping.
    let data = unsafe { memory.1.add(piece.start as usize) };
    if again {
        // What is not detiled into it (an unmapped texture) uploads zeros,
        // as from a buffer of its own.
        // SAFETY: the piece is ours alone.
        unsafe { std::ptr::write_bytes(data, 0, bytes as usize) };
    }
    Some((owned, memory.0, piece.start, data))
}

/// An object the host texture holds and releases when it goes: its piece
/// is free then.
#[repr(C)]
struct Reclaim {
    methods: &'static [*const (); 3],
    references: AtomicU32,
    published: AtomicBool,
    piece: Piece,
    pc: bool,
}

struct Methods([*const (); 3]);
// SAFETY: function addresses only.
unsafe impl Sync for Methods {}

static RECLAIM: Methods = Methods([query as *const (), add_ref as *const (), release as *const ()]);

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    const E_NOINTERFACE: HRESULT = HRESULT(0x8000_4002_u32 as i32);
    // SAFETY: COM's arguments.
    unsafe {
        if out.is_null() {
            return HRESULT(0x8000_4003_u32 as i32);
        }
        if iid.as_ref().is_some_and(|iid| *iid == IUnknown::IID) {
            add_ref(this);
            *out = this;
            return HRESULT(0);
        }
        *out = std::ptr::null_mut();
    }
    E_NOINTERFACE
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: one of ours, alive while a reference to it is.
    unsafe { (*this.cast::<Reclaim>()).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: as above; the last reference frees the box it was made as.
    unsafe {
        let left = (*this.cast::<Reclaim>()).references.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            let gone = Box::from_raw(this.cast::<Reclaim>());
            let pool = if gone.pc { &PC_TEXTURES } else { &TEXTURES };
            let mut pool = lock(pool);
            if gone.published.load(Ordering::Acquire) {
                pool.give(gone.piece, now());
            } else {
                pool.cancel(gone.piece);
            }
        }
        left
    }
}

/// Whether textures of 64 KiB and less are placed at multiples of 4 KiB in
/// their block, where the host allows it (as before; `SIXSEVEN_POOL_SMALL=0`:
/// at multiples of 64 KiB, as every other texture).
///
/// Ported from Belobug/VIctory-Belobug-AMD c278f0d, where 64 KiB multiples
/// are the default: the two device losses of the night of 2026-11-25 with
/// the pool in that fork's report (runs steps-ab2 and start-3) faulted in
/// the same kind of texture: 256x256, block-compressed, 7 levels, placed at
/// a 4 KiB multiple that is no 64 KiB one (offsets 0x406000 and 0x3fe6000 of
/// their blocks), never used before, read by the card the moment its slot
/// was made; the descriptor's base of both lies 0xa000 into the piece, on a
/// 64 KiB multiple, and its first level of 32 KiB from there ends 0x2000
/// past the piece. Why the card faulted there is not proven; textures at
/// 64 KiB multiples have none of that, for some memory (at most 60 KiB a
/// small texture).
fn small_placement() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("SIXSEVEN_POOL_SMALL") {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIXSEVEN_POOL_SMALL").is_none_or(|v| v != "0"))
}

/// Diagnostics: whether the card reads a pooled texture inside the piece it
/// was placed in. A block's address is taken as the lowest of its textures'
/// descriptor bases less their pieces' starts (a texture's first level may
/// lie past its piece's start, never before it); a texture whose first level
/// the card would read from past its piece's end is said loudly. (Ported
/// from Belobug/VIctory-Belobug-AMD c278f0d.)
#[cfg(feature = "diagnostics")]
fn where_the_card_reads(heap: &ID3D12Heap, texture: &ID3D12Resource, piece: Piece) {
    static BLOCKS: Mutex<Vec<(usize, u64)>> = Mutex::new(Vec::new());
    static SAID: AtomicU64 = AtomicU64::new(0);
    let Some(base) = crate::book::address(texture) else { return };
    let Some(seen) = base.checked_sub(piece.start) else { return };
    let raw = heap.as_raw() as usize;
    let block = {
        let mut blocks = BLOCKS.lock().unwrap_or_else(|e| e.into_inner());
        match blocks.iter_mut().find(|b| b.0 == raw) {
            Some(b) => {
                b.1 = b.1.min(seen);
                b.1
            }
            None => {
                if blocks.len() >= 4096 {
                    blocks.remove(0);
                }
                blocks.push((raw, seen));
                seen
            }
        }
    };
    let into = base - block - piece.start;
    // SAFETY: a live texture.
    let desc = unsafe { texture.GetDesc() };
    // The first level's bytes, as a copy would have them.
    let mut level = 0u64;
    if let Some(host) = crate::host::made_host() {
        // SAFETY: plain query of a valid description.
        unsafe { host.device.GetCopyableFootprints(&desc, 0, 1, 0, None, None, None, Some(&raw mut level)) };
    }
    if into + level > piece.len {
        let n = SAID.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 50 || n.is_power_of_two() {
            tracing::error!(
                times = n,
                base = format_args!("{base:#x}"),
                piece_start = format_args!("{:#x}", piece.start),
                piece_len = format_args!("{:#x}", piece.len),
                into = format_args!("{into:#x}"),
                first_level_bytes = format_args!("{level:#x}"),
                width = desc.Width,
                height = desc.Height,
                levels = desc.MipLevels,
                format = desc.Format.0,
                "POOL: the card reads a pooled texture's first level past the end of the piece it was placed in"
            );
        }
    }
    // Every placement offset and where the first level lies, a few of them.
    static SHOWN: AtomicU64 = AtomicU64::new(0);
    if into > 0 && SHOWN.fetch_add(1, Ordering::Relaxed) < 40 {
        tracing::info!(
            into = format_args!("{into:#x}"),
            piece_start = format_args!("{:#x}", piece.start),
            piece_len = format_args!("{:#x}", piece.len),
            width = desc.Width,
            height = desc.Height,
            levels = desc.MipLevels,
            format = desc.Format.0,
            alignment = desc.Alignment,
            "pool: a texture's first level lies past its piece's start"
        );
    }
}

/// Textures made in the last second ([`fresh`]), and when.
static RECENT: Mutex<VecDeque<(usize, u64)>> = Mutex::new(VecDeque::new());

/// Whether `texture` was made in a block in the last second.
pub(crate) fn fresh(texture: &ID3D12Resource) -> bool {
    let raw = texture.as_raw() as usize;
    let since = now().saturating_sub(1000);
    RECENT.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().take_while(|r| r.1 >= since).any(|r| r.0 == raw)
}

fn made_now(texture: &ID3D12Resource) {
    let raw = texture.as_raw() as usize;
    record_recent(&RECENT, raw, now);
    if !crate::descriptor::host::show_new_later() {
        return;
    }
    let begun = crate::host::submissions().0;
    NEWEST_BEGUN.fetch_max(begun, Ordering::Relaxed);
    let mut unseen = UNSEEN.lock().unwrap_or_else(|e| e.into_inner());
    let finished = crate::host::submissions().1;
    // Those every submission begun before them has left behind are no
    // one's concern any more (and a raw pointer may come again).
    unseen.retain(|_, b| *b > finished);
    unseen.insert(raw, begun);
}

fn record_recent(recent: &Mutex<VecDeque<(usize, u64)>>, raw: usize, clock: impl FnOnce() -> u64) {
    let mut recent = recent.lock().unwrap_or_else(|e| e.into_inner());
    // Both pruning and reverse lookup depend on chronological insertion.
    let now = clock();
    let since = now.saturating_sub(1000);
    while recent.front().is_some_and(|r| r.1 < since) {
        recent.pop_front();
    }
    recent.push_back((raw, now));
}

/// Pooled textures made while submissions begun before them may still run:
/// the submissions begun when each was made (with
/// `crate::descriptor::host::show_new_later` only). Ported from
/// Belobug/VIctory-Belobug-AMD 4cd2d13.
static UNSEEN: std::sync::LazyLock<Mutex<std::collections::HashMap<usize, u64>>> = std::sync::LazyLock::new(Default::default);
/// The newest of those numbers (nothing to look up once it has finished).
static NEWEST_BEGUN: AtomicU64 = AtomicU64::new(0);

/// Whether a texture was made in a block while a submission begun before
/// it may still run ([`begun_before`]).
fn any_unseen() -> bool {
    NEWEST_BEGUN.load(Ordering::Relaxed) > crate::host::submissions().1
}

/// The submissions begun when `texture` was made in a block, if one of
/// those may still be on the card: lists already sent then must not find it
/// in a slot they read by index (`crate::descriptor::host::show_new_later`).
/// Every device loss with the pool in the report of
/// Belobug/VIctory-Belobug-AMD (runs n08, n11, n15, steps-ab2, start-3 and a
/// user's play-1125-2107) was a page fault at the first byte of a texture
/// made that very millisecond, its title slot changed "at once" while lists
/// sent before it read that slot by index.
pub(crate) fn begun_before(texture: &ID3D12Resource) -> Option<u64> {
    if !any_unseen() {
        return None;
    }
    let finished = crate::host::submissions().1;
    let raw = texture.as_raw() as usize;
    let unseen = UNSEEN.lock().unwrap_or_else(|e| e.into_inner());
    unseen.get(&raw).copied().filter(|&begun| begun > finished)
}

/// The private data of a texture cut from a block ([`give_back_with`]).
const KEY: GUID = GUID::from_u128(0x6f0e2f0c_5a59_4b1e_9a3f_7f4d2c9be713);

/// Whether `texture` was cut from a block (a placed resource), not an
/// allocation of its own: only those may get an aliasing barrier.
pub(crate) fn pooled(texture: &ID3D12Resource) -> bool {
    let mut size = 0u32;
    // SAFETY: a size query of private data, nothing written but `size`.
    unsafe { texture.GetPrivateData(&KEY, &mut size, None) }.is_ok()
}

/// Transfer the piece to the texture's last COM reference. On failure the
/// unpublished texture is dropped before the piece can re-enter the pool.
fn give_back_with(
    texture: ID3D12Resource,
    piece: Piece,
    pc: bool,
) -> windows::core::Result<ID3D12Resource> {
    let made = Box::into_raw(Box::new(Reclaim {
        methods: &RECLAIM.0,
        references: AtomicU32::new(1),
        published: AtomicBool::new(false),
        piece,
        pc,
    }));
    // SAFETY: this owns the initial reference to our COM object. On success
    // the texture keeps a separate reference.
    let object = unsafe { IUnknown::from_raw(made.cast()) };
    let result = unsafe { texture.SetPrivateDataInterface(&KEY, &object) };
    match result {
        Ok(()) => {
            // SAFETY: object still owns the initial reference here.
            unsafe { (*made).published.store(true, Ordering::Release) };
            Ok(texture)
        }
        Err(error) => {
            drop(texture);
            Err(error)
        }
    }
}

/// A texture of `desc` (no target, depth or unordered access) in a block;
/// `None`: not pooled, or the host refused.
///
/// # Safety
/// `desc` is a valid description.
pub(crate) unsafe fn texture(
    device: &ID3D12Device,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let heap_props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    // SAFETY: caller's contract.
    unsafe { texture_in(&TEXTURES, heap_props, false, device, desc, state) }
}

/// Like [`texture`], but only in free space of blocks already made: no
/// block is made for it, so the card's memory in use does not grow. For a
/// texture that would go to the PC's memory for want of room
/// ([`holes_first`]). `None`: no block has a place for it.
///
/// # Safety
/// `desc` is a valid description.
pub(crate) unsafe fn texture_in_holes(
    device: &ID3D12Device,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let heap_props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    // SAFETY: caller's contract.
    let made = unsafe { texture_in_with(&TEXTURES, heap_props, false, false, device, desc, state) };
    HOLES_USED[usize::from(made.is_none())].fetch_add(1, Ordering::Relaxed);
    made
}

/// Textures that went into free space of card blocks in place of the PC's
/// memory, and those that found no place there ([`texture_in_holes`]).
pub(crate) static HOLES_USED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether a texture the card has no room for tries the free space in card
/// blocks before the PC's memory (`SIXSEVEN_PC_HOLES=0`: straight to the
/// PC's memory, as before).
///
/// "No room" is about the card's memory in use, which a texture put in a
/// block already made does not change. In a 21-minute session (2026-11-30,
/// RTX 4070 SUPER, budget 10,891 MB, a city drive at the end) the card stood
/// at 11.0-11.7 GB with 91 texture blocks, of which 4.0-4.2 GB were free and
/// 1.6-1.8 GB held, while 407,000 textures (43 GB in all) were made in the
/// PC's memory: the card read them over the bus, its time a frame rose from
/// 0-2 to 50-75 ms, and the frame rate fell from 27 to 10.
pub(crate) fn holes_first() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIXSEVEN_PC_HOLES").is_none_or(|v| v != "0"))
}

/// Like [`texture`], but backed by PC system memory (L0) when card VRAM is full.
///
/// # Safety
/// `desc` is a valid description.
pub(crate) unsafe fn texture_pc(
    device: &ID3D12Device,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let heap_props = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    };
    // SAFETY: caller's contract.
    unsafe { texture_in(&PC_TEXTURES, heap_props, true, device, desc, state) }
}

/// Allocates a placed texture from `pool` using `heap_props`.
///
/// # Safety
/// `desc` is a valid description.
unsafe fn texture_in(
    pool: &'static Mutex<Pool<ID3D12Heap>>,
    heap_props: D3D12_HEAP_PROPERTIES,
    pc: bool,
    device: &ID3D12Device,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    // SAFETY: caller's contract.
    unsafe { texture_in_with(pool, heap_props, pc, true, device, desc, state) }
}

/// [`texture_in`]; `grow`: a block may be made when none has a place.
///
/// # Safety
/// `desc` is a valid description.
unsafe fn texture_in_with(
    pool: &'static Mutex<Pool<ID3D12Heap>>,
    heap_props: D3D12_HEAP_PROPERTIES,
    pc: bool,
    grow: bool,
    device: &ID3D12Device,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    if !on() {
        return None;
    }
    // Small textures lie at multiples of 4 KiB where the host allows it
    // (the top mip is 64 KiB at most) and [`small_placement`] says so: 64 KiB
    // each otherwise.
    // SAFETY: the caller's description.
    let mut d = unsafe { *desc };
    d.Alignment = if small_placement() { u64::from(D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT) } else { 0 };
    // SAFETY: plain queries.
    let mut info = unsafe { device.GetResourceAllocationInfo(0, &[d]) };
    if info.SizeInBytes == u64::MAX || info.Alignment != d.Alignment {
        d.Alignment = 0;
        info = unsafe { device.GetResourceAllocationInfo(0, &[d]) };
    }
    if info.SizeInBytes == u64::MAX {
        return None;
    }
    let speculative = crate::resource::speculative_texture_active();
    let ripe = if pc { Ripe { speculative_growth: speculative, ..Ripe::ALL } } else { Ripe::now(speculative) };
    let block_size = if pc { PC_BLOCK } else { texture_block() };
    let make = grow.then_some(|speculative| {
        if pc && crate::residency::upload_refused() {
            return None;
        }
        let host = crate::host::host_made().filter(|host| host.device.as_raw() == device.as_raw());
        let make = || {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: block_size,
                Properties: heap_props,
                Alignment: 0,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES | crate::host::not_resident(),
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: plain creation.
            if let Err(e) = unsafe { device.CreateHeap(&desc, &mut heap) } {
                crate::residency::allocation_error(&e);
                tracing::warn!(error = %e, pc, "no block of texture memory");
                return None;
            }
            if let Some(h) = &heap
                && let Err(e) = crate::host::resident(device, h).and_then(|()| crate::host::mapped(device))
            {
                crate::residency::allocation_error(&e);
                tracing::warn!(error = %e, pc, "a block of texture memory is not resident");
                return None;
            }
            heap
        };
        if !pc {
            crate::resource::with_local_texture_growth_budget(host, block_size, speculative, make)
                .flatten()
                .inspect(|_| {
                    LOCAL_HEAPS_CREATED.fetch_add(1, Ordering::Relaxed);
                })
        } else if speculative {
            crate::residency::with_host_growth_budget(block_size, || {
                crate::resource::shared_texture_allocation_fits(host, block_size)
                    .then(make).flatten()
            })
        } else {
            make()
        }
    });
    #[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
    let (piece, heap, again) = lock(pool).take_ripe(info.SizeInBytes, info.Alignment.max(1), now(), ripe, make)?;
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: the piece is no one else's; the heap lives while a piece of
    // it is taken.
    let result = unsafe { device.CreatePlacedResource(&heap, piece.start, &d, state, None, &mut made) };
    match (result, made) {
        (Ok(()), Some(made)) => {
            let made = match give_back_with(made, piece, pc) {
                Ok(made) => made,
                Err(error) => {
                    crate::residency::allocation_error(&error);
                    tracing::warn!(%error, pc, "could not attach texture heap recycling callback");
                    return None;
                }
            };
            made_now(&made);
            #[cfg(feature = "diagnostics")]
            {
                crate::book::made(&made, || if pc { "a texture in a PC block" } else { "a texture in a block" }.into());
                where_the_card_reads(&heap, &made, piece);
                crate::book::block(&heap, &made, piece.start, block_size);
                crate::book::note(made.as_raw() as usize, || {
                    let block = lock(pool).blocks.get(piece.block).and_then(Option::as_ref).map(|b| (b.made, b.since));
                    let (submission, since) = block.unwrap_or_default();
                    format!(
                        "; piece {:#x}+{:#x} of block {} {:#x} made {:.1} s before it at submission {submission}, used before: {again}, made at submissions {:?}",
                        piece.start,
                        piece.len,
                        piece.block,
                        heap.as_raw() as usize,
                        now().saturating_sub(since) as f64 / 1e3,
                        crate::host::submissions()
                    )
                });
            }
            Some(made)
        }
        (err, made) => {
            drop(made);
            if let Err(error) = &err {
                crate::residency::allocation_error(error);
            }
            static FAILED: AtomicU64 = AtomicU64::new(0);
            let n = FAILED.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::warn!(
                    error = ?err,
                    pc,
                    size = info.SizeInBytes,
                    align = info.Alignment,
                    offset = piece.start,
                    state = ?state,
                    "CreatePlacedResource failed in pool"
                );
            }
            lock(pool).cancel(piece);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_pool_sample_distinguishes_quarantine_and_fragmentation() {
        let mut pool = Pool::new(1, BLOCK);
        let size = BLOCK / 4;
        assert_eq!(pool.space_sample(), [0; 4]);
        let ranges: Vec<_> = (0..4).map(|_| pool.take(size, 1, 0, || Some(1)).unwrap().0).collect();
        pool.cancel(ranges[0]);
        pool.give(ranges[2], 0);
        assert_eq!(pool.space_sample(), [BLOCK, size, size, size]);
        pool.reclaim(REST, 1, false);
        assert_eq!(pool.space_sample(), [BLOCK, 0, 2 * size, size]);
    }

    #[test]
    fn recent_texture_clock_is_read_under_the_insertion_lock() {
        let recent = Mutex::new(VecDeque::from([(1, 41), (2, 42)]));
        record_recent(&recent, 3, || {
            assert!(matches!(recent.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
            1_042
        });
        record_recent(&recent, 4, || 1_043);
        assert_eq!(*recent.lock().unwrap(), VecDeque::from([(3, 1_042), (4, 1_043)]));
    }

    #[test]
    fn cancelled_placement_is_reusable_without_releasing_published_pieces() {
        let mut pool = Pool::new(SPARE, BLOCK);
        let (published, _, _) = pool.take(BLOCK / 2, 1, 0, || Some(1u32)).unwrap();
        let (cancelled, _, _) = pool
            .take(BLOCK / 2, 1, 0, || panic!("the original block has space"))
            .unwrap();
        pool.give(published, 0);
        pool.cancel(cancelled);
        assert_eq!(pool.free_bytes(), BLOCK / 2);
        assert_eq!(pool.resting_bytes, BLOCK / 2);
        let (reused, _, again) = pool
            .take(BLOCK / 2, 1, 0, || panic!("the cancelled range is reusable"))
            .unwrap();
        assert_eq!(reused, cancelled);
        assert!(again);
        assert_eq!(pool.reclaim(REST - 1, 0, true), 0);
        assert_eq!(pool.free_bytes(), 0);
        assert_eq!(pool.reclaim(REST, 0, true), 0);
        assert_eq!(pool.free_bytes(), BLOCK / 2);
    }

    #[test]
    fn ranges_are_cut_aligned_and_join_again() {
        let mut r = Ranges::new(1024);
        assert_eq!(r.take(100, 64), Some(0));
        assert_eq!(r.take(100, 64), Some(128));
        assert_eq!(r.take(28, 4), Some(100));
        assert_eq!(r.take(2000, 4), None);
        assert_eq!(r.1, 1024 - 228, "free bytes counted");
        assert_eq!(r.longest(), 1024 - 228);
        r.give(128, 100);
        r.give(0, 100);
        assert!(!r.whole(1024));
        r.give(100, 28);
        assert!(r.whole(1024));
        assert_eq!(r.1, 1024);
    }

    /// A small piece takes the tightest hole, not the lowest range that fits:
    /// the big ranges stay whole for big pieces, and the holes can join into
    /// a whole block to give back.
    #[test]
    fn a_small_piece_takes_the_tightest_hole() {
        let mut r = Ranges::new(4096);
        assert_eq!(r.take(2048, 1), Some(0));
        assert_eq!(r.take(256, 1), Some(2048));
        assert_eq!(r.take(1536, 1), Some(2304));
        r.give(0, 2048);
        // Free: the big [0, 2048) and the exact hole [3840, 4096).
        // First-fit took 0; the tightest is the hole.
        assert_eq!(r.take(256, 1), Some(3840));
        // The big range is untouched.
        assert_eq!(r.take(2048, 1), Some(0));
        // A tie goes to the lowest: three equal holes, the first taken.
        let mut t = Ranges::new(1024);
        for _ in 0..3 {
            t.take(256, 1);
        }
        t.give(0, 256);
        t.give(512, 256);
        assert_eq!(t.take(128, 1), Some(0));
    }

    /// Pieces resting are not room: they are free only once each has rested.
    #[test]
    fn resting_pieces_are_not_room_until_they_have_rested() {
        let mut pool: Pool<u32> = Pool::new(SPARE, BLOCK);
        let (p, _, _) = pool.take(BLOCK / 4, 1, 0, || Some(1)).unwrap();
        assert_eq!(pool.resting_bytes, 0);
        pool.give(p, 0);
        assert_eq!(pool.resting_bytes, BLOCK / 4);
        pool.reclaim(REST - 1, SPARE, false);
        assert_eq!(pool.resting_bytes, BLOCK / 4);
        pool.reclaim(REST, SPARE, false);
        assert_eq!(pool.resting_bytes, 0);
    }

    #[test]
    fn free_bytes_exclude_reserved_and_resting_pieces_at_every_step() {
        let mut pool = Pool::new(SPARE, BLOCK);
        let (piece, _, _) = pool.take(BLOCK / 4, 1, 0, || Some(1)).unwrap();
        let free = pool.free_bytes();
        assert_eq!(free, BLOCK - piece.len);
        assert_eq!(pool.held_bytes(1, free), piece.len);

        pool.give(piece, 0);
        assert_eq!(pool.free_bytes(), free);
        assert_eq!(pool.held_bytes(1, free), 0);
        pool.reclaim(REST - 1, SPARE, false);
        assert_eq!(pool.free_bytes(), free);
        pool.reclaim(REST, SPARE, false);
        assert_eq!(pool.free_bytes(), BLOCK);
        pool.reclaim(REST, 0, true);
        assert_eq!(pool.free_bytes(), 0);
    }

    #[test]
    fn empty_blocks_follow_their_segment_budget_and_host_pressure() {
        let roomy = Some([100, 84]);
        let tight = Some([100, 85]);
        let full = Some([100, 100]);
        assert_eq!(spare_limits([roomy, tight], true, false, false), [SPARE_KEPT, 1]);
        assert_eq!(spare_limits([tight, roomy], true, false, false), [SPARE, SPARE_KEPT]);
        assert_eq!(spare_limits([roomy, full], true, false, false), [SPARE_KEPT, 0]);
        assert_eq!(spare_limits([roomy, None], true, false, false), [SPARE_KEPT, SPARE]);
        assert_eq!(spare_limits([roomy, roomy], true, false, false), [SPARE_KEPT, SPARE_KEPT]);
        assert_eq!(spare_limits([full, full], true, false, false), [0, 0]);
        assert_eq!(spare_limits([full, roomy], true, false, false), [0, SPARE_KEPT]);
        assert_eq!(spare_limits([Some([0, 10]), roomy], true, false, false), [0, SPARE_KEPT]);
        assert_eq!(spare_limits([roomy, Some([0, 10])], true, false, false), [SPARE_KEPT, 0]);
        assert_eq!(spare_limits([Some([0, 0]), Some([0, 0])], true, false, false), [SPARE, SPARE]);
        assert_eq!(spare_limits([None, roomy], true, false, false), [SPARE, SPARE_KEPT]);
        assert_eq!(spare_limits([roomy, roomy], false, false, false), [SPARE, SPARE]);
        assert_eq!(spare_limits([roomy, roomy], true, true, false), [SPARE, 1]);
        assert_eq!(spare_limits([roomy, roomy], true, true, true), [SPARE, 0]);
        assert_eq!(spare_limits([roomy, roomy], true, false, true), [SPARE_KEPT, 0]);
    }

    #[test]
    fn a_failed_block_is_not_retried_for_each_small_upload() {
        let mut pool: Pool<u32> = Pool::new(2, BLOCK);
        let calls = std::cell::Cell::new(0);
        let refuse = || { calls.set(calls.get() + 1); None };
        for size in [704008, 179720, 179720, 24080, 48648, 524288, 89616, 351760] {
            assert!(pool.take(size, 512, 12, refuse).is_none());
        }
        assert_eq!(calls.get(), 1);
        assert!(pool.take(24080, 512, 1012, || Some(1)).is_some());
    }

    #[test]
    fn speculative_growth_backoff_still_allows_required_pool_growth() {
        let mut pool = Pool::new(0, BLOCK).in_host_memory();
        let speculative = Ripe { speculative_growth: true, ..Ripe::ALL };
        let size = BLOCK / 2;
        assert!(pool.take_ripe(size, 1, 12, speculative, Some(|_| None)).is_none());
        assert!(pool.take_ripe(size, 1, 13, speculative, Some(|_| panic!("speculative growth is cooling down"))).is_none());

        let (first, _, _) = pool.take(size, 1, 13, || Some(1)).unwrap();
        let (reused, block, _) = pool.take_ripe(size, 1, 14, speculative, Some(|_| panic!("reuse needs no growth"))).unwrap();
        assert_eq!((reused.block, block), (first.block, 1));
        assert!(pool.take(size, 1, 15, || None).is_none());
        assert!(pool.take_ripe(size, 1, 512, speculative, Some(|_| panic!("required failure still backs off both paths"))).is_none());
        assert!(pool.take_ripe(size, 1, 515, speculative, Some(|_| Some(2))).is_some());
    }

    #[test]
    fn searching_existing_blocks_does_not_delay_growth() {
        let no_growth: Option<fn(bool) -> Option<u32>> = None;
        let ripe = Ripe { ahead: 1, ..Ripe::ALL };
        let mut pool = Pool::new(SPARE, BLOCK);
        assert!(pool.take_ripe(BLOCK, 1, 12, ripe, no_growth).is_none());

        pool.add(1, 0);
        let (_, block, _) = pool.take_ripe(BLOCK, 1, 12, ripe, no_growth).unwrap();
        assert_eq!(block, 1);
        assert_eq!(pool.blocks(), 1);

        let (_, block, _) = pool.take(BLOCK / 2, 1, 12, || Some(2)).unwrap();
        assert_eq!(block, 2);
    }

    #[test]
    fn zero_spares_preserves_large_placements_without_growing_ahead() {
        let mut pool = Pool::new(0, BLOCK);
        let ripe = Ripe { started: 4, finished: 2, ahead: 12, ..Ripe::ALL };
        let mut created = false;
        let (held, _, _) = pool
            .take_ripe(
                BLOCK / 4, 1, 0, ripe, Some(|_| {
                    assert!(!created, "only the requested allocation may grow the pool");
                    created = true;
                    Some(1u32)
                }),
            )
            .unwrap();
        assert_eq!(pool.reclaim(0, 0, true), 0);
        assert!(!ripe.is(pool.blocks[held.block].as_ref().unwrap()));
        let (reused, _, _) = pool
            .take_ripe(3 * BLOCK / 4, 1, 0, ripe, None::<fn(bool) -> Option<u32>>)
            .unwrap();
        assert_eq!(reused.block, held.block);
        assert_eq!(reused.start, BLOCK / 4);
        assert_eq!(pool.blocks(), 1);
    }

    #[test]
    fn oom_cooldown_pauses_spare_refill_but_keeps_local_placements() {
        let mut pool = Pool::new(SPARE, BLOCK);
        pool.add(1u32, 0);
        pool.add(2, 0);
        let ripe = Ripe { ahead: 1, ..Ripe::ALL };
        let paused = Ripe { allow_speculative_growth: || false, ..ripe };
        let (live, _, _) = pool.take_ripe(BLOCK / 4, 1, 0, ripe, None::<fn(bool) -> Option<u32>>).unwrap();
        assert_eq!(pool.reclaim(0, 0, true), BLOCK);

        let made = std::cell::Cell::new(2);
        let make = || {
            made.set(made.get() + 1);
            Some(made.get())
        };
        let (reused, _, _) = pool.take_ripe(3 * BLOCK / 4, 1, 1, paused, Some(|_| make())).unwrap();
        assert_eq!(reused.block, live.block);
        assert_eq!(made.get(), 2, "reuse must not refill the reclaimed spare");

        let speculative = Ripe { speculative_growth: true, ..paused };
        assert!(pool.take_ripe(BLOCK / 4, 1, 2, speculative, Some(|_| panic!("speculative growth is paused"))).is_none());
        let (needed, _, _) = pool.take_ripe(BLOCK / 4, 1, 2, paused, Some(|speculative: bool| {
            assert!(!speculative);
            make()
        })).unwrap();
        assert_ne!(needed.block, live.block);
        assert_eq!(made.get(), 3, "required growth is still allowed");

        let (after, _, _) = pool.take_ripe(BLOCK / 4, 1, 3, ripe, Some(|speculative: bool| {
            assert!(speculative);
            make()
        })).unwrap();
        assert_eq!(after.block, needed.block);
        assert_eq!(made.get(), 4, "spare refill resumes after cooldown");
    }

    #[test]
    fn denied_host_growth_still_allows_reuse() {
        let mut pool = Pool::new(2, BLOCK);
        pool.add(1, 0);
        let take = |pool: &mut Pool<u32>, now| pool.take(BLOCK / 2, 1, now, || None);
        let (piece, _, _) = take(&mut pool, 0).unwrap();
        assert!(take(&mut pool, 0).is_some());
        assert!(take(&mut pool, 0).is_none());
        pool.give(piece, 0);
        assert!(take(&mut pool, REST - 1).is_none());
        assert_eq!(take(&mut pool, REST).unwrap().0.start, piece.start);
    }

    #[test]
    fn allocation_reuses_a_rested_block_before_trimming_empty_spares() {
        for mut pool in [Pool::new(0, BLOCK), Pool::new(0, BLOCK).in_host_memory()] {
            let (first, _, _) = pool.take(BLOCK / 2, 1, 0, || Some(1)).unwrap();
            let (second, _, _) = pool.take(BLOCK / 2, 1, 0, || None).unwrap();
            pool.give(first, 0);
            pool.give(second, 0);
            assert!(pool.take(BLOCK / 2, 1, REST - 1, || None).is_none());

            let spare = pool.add(2, 0);
            let (reused, memory, again) = pool.take(BLOCK / 2, 1, REST, || None).unwrap();
            assert_eq!((reused, memory, again), (first, 1, true));
            assert!(pool.blocks[spare].is_none());
            assert_eq!(pool.blocks(), 1);

            pool.give(reused, REST);
            assert_eq!(pool.reclaim(2 * REST, 0, true), BLOCK);
        }
    }

    #[test]
    fn budget_tick_reclaims_idle_blocks_without_reusing_live_or_resting_pieces() {
        let mut pool = Pool::new(STAGING_KEPT, BLOCK);
        let (held, _, _) = pool.take(BLOCK / 2, 1, 0, || Some(1)).unwrap();
        let (resting, _, _) = pool.take(BLOCK / 2, 1, 0, || Some(2)).unwrap();
        pool.give(resting, 0);
        for i in 0..12 {
            pool.add(i, 0);
        }
        assert_eq!(pool.reclaim(0, SPARE_KEPT, true), (12 - STAGING_KEPT as u64) * BLOCK);
        assert_eq!(pool.blocks(), STAGING_KEPT + 1);
        assert_eq!(pool.reclaim(REST - 1, SPARE, true), (STAGING_KEPT - SPARE) as u64 * BLOCK);
        assert_eq!(pool.blocks(), SPARE + 1);
        assert_eq!(pool.resting.len(), 1);
        assert_eq!(pool.reclaim(REST, 0, true), SPARE as u64 * BLOCK);
        assert_eq!(pool.blocks(), 1);
        assert!(pool.resting.is_empty());
        pool.give(held, REST);
        assert_eq!(pool.reclaim(2 * REST, 0, true), BLOCK);
        assert_eq!(pool.blocks(), 0);
    }

    #[test]
    fn empty_backing_is_destroyed_after_unlocking_the_pool() {
        use std::sync::{Arc, Weak};

        struct Backing {
            owner: Weak<Mutex<Pool<Arc<Backing>>>>,
            released: Arc<AtomicUsize>,
        }

        impl Drop for Backing {
            fn drop(&mut self) {
                let Some(owner) = self.owner.upgrade() else { return };
                let pool = owner.try_lock().expect("the backing may enter the driver on release");
                assert!(pool.blocks[0].is_some(), "the live block must stay backed");
                self.released.fetch_add(1, Ordering::Relaxed);
            }
        }

        let pool = Arc::new(Mutex::new(Pool::new(SPARE, BLOCK)));
        let released = Arc::new(AtomicUsize::new(0));
        {
            let mut state = pool.lock().unwrap();
            for _ in 0..70 {
                state.add(Arc::new(Backing { owner: Arc::downgrade(&pool), released: released.clone() }), 0);
            }
            state.blocks[0].as_mut().unwrap().free.take(1, 1).unwrap();
        }
        assert_eq!(reclaim_pool(&pool, 0, 1), 68 * BLOCK);
        assert_eq!(released.load(Ordering::Relaxed), 68);
        let state = pool.lock().unwrap();
        assert!(state.blocks[1].is_some(), "the first empty block is the spare");
        assert_eq!(state.blocks(), 2);
    }

    #[test]
    fn allocation_reclaim_releases_the_last_local_spares() {
        let mut pool = Pool::new(SPARE, BLOCK);
        pool.add(1, 0);
        pool.add(2, 0);
        let ripe = Ripe { ahead: 1, ..Ripe::ALL };
        let no_growth: Option<fn(bool) -> Option<u32>> = None;
        let (resting, _, _) = pool.take_ripe(BLOCK, 1, 0, ripe, no_growth).unwrap();
        let (live, _, _) = pool.take_ripe(BLOCK, 1, 0, ripe, no_growth).unwrap();
        pool.give(resting, 0);
        for i in 0..SPARE {
            pool.add(i as u32 + 3, 0);
        }
        assert_eq!(pool.reclaim(REST - 1, SPARE, true), 0);
        assert_eq!(pool.reclaim(REST - 1, EMERGENCY_SPARES[0], true), SPARE as u64 * BLOCK);
        assert_eq!(pool.blocks(), 2);
        assert_eq!(pool.resting.len(), 1);
        assert_eq!(pool.reclaim(REST, EMERGENCY_SPARES[0], true), BLOCK);
        assert!(pool.blocks[live.block].is_some());
    }

    #[test]
    fn pieces_never_overlap_and_rest_before_they_are_used_again() {
        let mut pool: Pool<u32> = Pool::new(SPARE, BLOCK);
        let made = std::cell::Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            Some(made.get())
        };
        let mut taken: Vec<Piece> = Vec::new();
        for i in 0..500u64 {
            let (p, _, again) = pool.take(65536 * (1 + i % 7), 65536, 0, make).unwrap();
            assert!(!again);
            assert!(taken.iter().all(|q| q.block != p.block || p.start + p.len <= q.start || q.start + q.len <= p.start));
            taken.push(p);
        }
        let blocks = pool.blocks();
        assert!(blocks >= 2);
        // Given back at 10: not used again before 10 + REST.
        let first = taken[0];
        pool.give(first, 10);
        let (p, _, _) = pool.take(first.len, 65536, 10 + REST - 1, make).unwrap();
        assert_ne!((p.block, p.start), (first.block, first.start));
        let (q, _, again) = pool.take(first.len, 65536, 10 + REST, make).unwrap();
        assert_eq!((q.block, q.start, again), (first.block, first.start, true));
        // Everything back: the empty blocks past the spare ones go.
        for p in taken.drain(1..).chain([p, q]) {
            pool.give(p, 20);
        }
        pool.reclaim(20 + REST, SPARE, false);
        assert_eq!(pool.blocks(), blocks.min(SPARE));
        // Too big for a block, and a block that cannot be made.
        assert!(pool.take(BLOCK, 65536, 30, make).is_none());
        let mut none: Pool<u32> = Pool::new(SPARE, BLOCK);
        assert!(none.take(65536, 65536, 0, || None).is_none());
    }

    #[test]
    fn pieces_come_from_blocks_older_than_the_lists_that_run() {
        let mut pool: Pool<u64> = Pool::new(SPARE_KEPT, BLOCK);
        let made = std::cell::Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            Some(made.get())
        };
        let at = |started, finished| Ripe { started, finished, ahead: 2, ..Ripe::ALL };
        let take = |pool: &mut Pool<u64>, ripe| pool.take_ripe(BLOCK / 2, 65536, 0, ripe, Some(|_| make())).unwrap().1;
        // Nothing runs: at once, and two are made ahead, one a time.
        assert_eq!(take(&mut pool, at(0, 0)), 1);
        assert_eq!(made.get(), 2);
        assert_eq!(take(&mut pool, at(0, 0)), 1);
        assert_eq!(made.get(), 3);
        // 4 is made while submission 5 runs.
        assert_eq!(take(&mut pool, at(5, 4)), 2);
        assert_eq!(made.get(), 4);
        assert_eq!(take(&mut pool, at(5, 4)), 2);
        assert_eq!(take(&mut pool, at(6, 4)), 3);
        assert_eq!(take(&mut pool, at(6, 4)), 3);
        // None is ripe: the oldest; it is ripe once 5 has finished.
        assert_eq!(take(&mut pool, at(7, 4)), 4);
        assert_eq!(take(&mut pool, at(7, 5)), 4);
        // A whole block's worth too.
        assert_eq!(pool.take_ripe(BLOCK, 65536, 0, at(8, 7), Some(|_| make())).unwrap().1, 5);
        // Off: the first with room, whatever its age, none ahead.
        let n = made.get();
        assert_eq!(pool.take(BLOCK / 2, 65536, 0, make).unwrap().1, 6);
        assert_eq!(made.get(), n);
        assert!(pool.take(BLOCK, 65536, 0, make).is_none());
    }

    #[test]
    fn unripe_fallback_keeps_age_index_and_alignment_order() {
        let mut pool = Pool::new(0, BLOCK);
        let newer = pool.add(10, 9);
        let first = pool.add(20, 4);
        let too_small = pool.add(30, 2);
        let second = pool.add(40, 4);
        let ripe = Ripe { finished: 1, ahead: 1, ..Ripe::ALL };
        let len = 3 * BLOCK / 4;
        let align = 512;
        pool.blocks[first].as_mut().unwrap().free.take(1, 1).unwrap();
        pool.blocks[too_small].as_mut().unwrap().free.take(BLOCK / 2, 1).unwrap();

        let no_growth: Option<fn(bool) -> Option<u32>> = None;
        for (index, value, start) in [(first, 20, align), (second, 40, 0), (newer, 10, 0)] {
            let (piece, memory, _) = pool.take_ripe(len, align, 0, ripe, no_growth).unwrap();
            assert_eq!((piece.block, memory, piece.start), (index, value, start));
        }
        assert!(pool.take_ripe(len, align, 0, ripe, no_growth).is_none());
    }

    /// A pooled texture's piece comes back when its last reference goes, not
    /// before; its staging piece begins as zeros.
    #[test]
    fn a_texture_gives_its_piece_back_when_it_goes() {
        if !isolated_pool_test("pool::tests::a_texture_gives_its_piece_back_when_it_goes") {
            return;
        }
        let Some(host) = crate::host::host() else { return };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 256,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // SAFETY: a valid description.
        let Some(t) = (unsafe { texture(&host.device, &desc, D3D12_RESOURCE_STATE_COMMON) }) else { return };
        assert_eq!(crate::host::references(&t), 1, "what the texture holds is no reference to it");
        assert!(pooled(&t) && crate::host::in_card_heap(&t), "cut from a block: may get an aliasing barrier");
        // An allocation of its own in the card's memory may not (the runtime
        // refuses the barrier: run exp1-vram).
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut own: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut own) }.unwrap();
        let own = own.unwrap();
        assert!(!pooled(&own) && !crate::host::in_card_heap(&own), "an allocation of its own");
        // A texture for want of room goes into free space of a block made
        // already (the one `t` lies in has room), never a new block.
        // SAFETY: a valid description.
        let blocks = lock(&TEXTURES).blocks();
        let in_hole = unsafe { texture_in_holes(&host.device, &desc, D3D12_RESOURCE_STATE_COMMON) };
        assert!(in_hole.as_ref().is_some_and(pooled), "placed in free space of a card block");
        assert_eq!(lock(&TEXTURES).blocks(), blocks, "no block made for it");
        drop(in_hole);
        let resting = || lock(&TEXTURES).resting.len();
        let before = resting();
        let other = t.clone();
        drop(t);
        assert_eq!(resting(), before);
        drop(other);
        assert_eq!(resting(), before + 1);
        // SAFETY: the piece's mapping, 4096 bytes of it ours.
        unsafe {
            let (piece, _, at, data) = staging(host, 4096).unwrap();
            assert!(at.is_multiple_of(512));
            std::ptr::write_bytes(data, 0xAB, 4096);
            drop(piece);
            lock(&STAGING).reclaim(u64::MAX, HOST_SPARES.load(Ordering::Relaxed), false);
            let (_piece, _, _, data) = staging(host, 4096).unwrap();
            assert!((0..4096).all(|i| *data.add(i) == 0));
            // SAFETY: plain query.
            assert!(host.device.GetDeviceRemovedReason().is_ok());
        }
    }

    #[test]
    fn a_pc_texture_gives_its_piece_back_when_it_goes() {
        if !isolated_pool_test("pool::tests::a_pc_texture_gives_its_piece_back_when_it_goes") {
            return;
        }
        let Some(host) = crate::host::host() else { return };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 256,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let local_pool_bytes = || lock(&TEXTURES).free_bytes();
        let free_before = local_pool_bytes();
        let resting = || lock(&PC_TEXTURES).resting.len();
        let before = resting();
        // SAFETY: a valid description.
        let t = unsafe { texture_pc(&host.device, &desc, D3D12_RESOURCE_STATE_COMMON) }
            .expect("texture_pc must allocate from PC_TEXTURES pool");
        assert_eq!(crate::host::references(&t), 1, "what the PC texture holds is no reference to it");
        assert_eq!(local_pool_bytes(), free_before, "PC texture must not take a VRAM range");
        let other = t.clone();
        drop(t);
        assert_eq!(resting(), before);
        drop(other);
        assert_eq!(resting(), before + 1);
        // SAFETY: plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }

    // These tests assert exact changes to process-wide pool counters. Run
    // each in a fresh process so other GPU tests cannot mutate those pools.
    fn isolated_pool_test(name: &str) -> bool {
        const CHILD: &str = "SIXSEVEN_TEST_ISOLATED_POOL";
        if std::env::var(CHILD).is_ok_and(|child| child == name) {
            return true;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, name)
            .output()
            .expect("could not start the isolated pool test");
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{name} failed in the isolated process ({})\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        false
    }
}
