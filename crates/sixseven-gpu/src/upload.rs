//! Memory `allocate_upload` (`list.rs`) hands out: the title's CPU writes
//! it and its shaders read it at the same address (the structure builder's
//! instance descriptions lie there).
//!
//! The console's GPU addresses have 40 bits, and a translated shader that
//! reads by address has no more (`sixseven_shader`'s `Lower::memory`): memory
//! from the process heap lies above 2^40 and was read at another address, as
//! zeros. So this memory is taken in blocks of 64 KiB out of arenas in
//! [4 GiB, 2^37), as upstream VIctory 0f637570 and 6d021fe3 place it (there
//! an allocation of its own each). An arena is a title buffer to the host
//! copies ([`crate::shadow`]) and lives as long as the process: the directory
//! of memory by address ([`crate::memory`]) keeps the copy it found at an
//! address for good, so the same addresses must stay the same copy.
//! `SIXSEVEN_UPLOAD_LOW=0`: from the process heap, as before.

use std::sync::{Mutex, OnceLock};

/// What blocks are cut on: a page of the directory of memory by address.
const BLOCK: usize = 64 << 10;
/// An arena's size, if one request does not need more.
const ARENA: usize = 4 << 20;
const LOW_START: usize = 1 << 32;
const LOW_END: usize = 1 << 37;

struct Arena {
    at: usize,
    /// Each occupied block stores its upload's exclusive end offset plus one.
    /// Zero marks a free block.
    ends: Vec<usize>,
}

impl Arena {
    fn block_at(&self, address: usize) -> Option<(usize, usize)> {
        let offset = address.checked_sub(self.at)?;
        let block = offset / BLOCK;
        let end = self.ends.get(block)?.checked_sub(1)?;
        let start = block * BLOCK;
        (offset < end).then_some((self.at + start, end - start))
    }
}

static ARENAS: Mutex<Vec<Arena>> = Mutex::new(Vec::new());

/// Upload memory of one request, zeroed, given back when dropped.
pub(crate) struct Upload(Kind);

enum Kind {
    /// Address, bytes.
    Low(usize, usize),
    Heap(Vec<u8>),
}

fn low() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIXSEVEN_UPLOAD_LOW").is_none_or(|v| v != "0"))
}

/// The first place of `n` free blocks side by side.
fn gap(ends: &[usize], n: usize) -> Option<usize> {
    let mut free = 0;
    for (i, &end) in ends.iter().enumerate() {
        free = if end == 0 { free + 1 } else { 0 };
        if free == n {
            return Some(i + 1 - n);
        }
    }
    None
}

/// Fresh zeroed memory in [4 GiB, 2^37) (where the directory of memory by
/// address reaches, `MEMORY_PAGES`), write-watched as the title's own
/// pools are (copies then take only written pages).
pub(crate) fn reserve(len: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{
        MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_RESERVE, MemExtendedParameterAddressRequirements,
        PAGE_READWRITE, VirtualAlloc2,
    };
    const MEM_WRITE_WATCH: u32 = 0x20_0000;
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: LOW_START as *mut _,
        HighestEndingAddress: (LOW_END - 1) as *mut _,
        Alignment: 0,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    // SAFETY: a fresh allocation; the parameter points at `requirements`,
    // which outlives the call.
    let at = unsafe {
        VirtualAlloc2(
            std::ptr::null_mut(),
            std::ptr::null(),
            len,
            MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH,
            PAGE_READWRITE,
            &mut parameter,
            1,
        )
    } as usize;
    (at != 0).then_some(at)
}

/// Set up the owners of a committed range before keeping it for the session.
pub(crate) fn reserve_for<T>(len: usize, setup: impl FnOnce(usize) -> Option<T>) -> Option<(usize, T)> {
    struct Pending(usize);
    impl Drop for Pending {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            // SAFETY: this is the base of our own VirtualAlloc2 reservation.
            if unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) } == 0 {
                tracing::warn!(error = %std::io::Error::last_os_error(), "could not release a failed upload reservation");
            }
        }
    }
    let at = reserve(len)?;
    let pending = Pending(at);
    let ready = setup(at)?;
    std::mem::forget(pending);
    Some((at, ready))
}

impl Upload {
    pub(crate) fn new(len: usize) -> Option<Upload> {
        if !low() {
            let mut buffer = Vec::new();
            buffer.try_reserve_exact(len).ok()?;
            buffer.resize(len, 0);
            return Some(Upload(Kind::Heap(buffer)));
        }
        let n = len.max(1).div_ceil(BLOCK);
        let mut arenas = ARENAS.lock().unwrap_or_else(|e| e.into_inner());
        let found = arenas.iter().enumerate().find_map(|(a, arena)| Some((a, gap(&arena.ends, n)?)));
        let (a, first) = match found {
            Some(place) => place,
            None => {
                let blocks = n.max(ARENA / BLOCK);
                let bytes = blocks.checked_mul(BLOCK)?;
                if bytes > LOW_END - LOW_START {
                    return None;
                }
                arenas.try_reserve(1).ok()?;
                let mut ends = Vec::new();
                ends.try_reserve_exact(blocks).ok()?;
                ends.resize(blocks, 0);
                let at = reserve(bytes)?;
                crate::shadow::register(at, at as u64, bytes as u64);
                tracing::info!(at = format_args!("{at:#x}"), bytes, "memory for lists' uploads, where shaders reach it by address");
                arenas.push(Arena { at, ends });
                (arenas.len() - 1, 0)
            }
        };
        let arena = &mut arenas[a];
        let offset = first * BLOCK;
        arena.ends[first..first + n].fill(offset + len + 1);
        let at = arena.at + offset;
        // SAFETY: the blocks are the arena's and nobody else's now.
        unsafe { std::ptr::write_bytes(at as *mut u8, 0, len) };
        Some(Upload(Kind::Low(at, len)))
    }

    pub(crate) fn start(&mut self) -> *mut u8 {
        match &mut self.0 {
            Kind::Low(at, _) => *at as *mut u8,
            Kind::Heap(block) => block.as_mut_ptr(),
        }
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        let Kind::Low(at, len) = self.0 else { return };
        let mut arenas = ARENAS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(arena) = arenas.iter_mut().find(|a| (a.at..a.at + a.ends.len() * BLOCK).contains(&at)) {
            let first = (at - arena.at) / BLOCK;
            arena.ends[first..first + len.max(1).div_ceil(BLOCK)].fill(0);
        }
    }
}

/// Initialized bytes from the block containing `address` to the end of that upload.
pub(crate) fn block(address: usize) -> Option<(usize, usize)> {
    let arenas = ARENAS.lock().unwrap_or_else(|e| e.into_inner());
    arenas.iter().find_map(|arena| arena.block_at(address))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_lie_below_40_bits_and_are_used_again_zeroed() {
        let mut a = Upload::new(100).unwrap();
        let mut b = Upload::new(BLOCK + 1).unwrap();
        let (pa, pb) = (a.start(), b.start());
        assert!((pa as usize) >= 1 << 32 && (pb as usize) + 2 * BLOCK <= 1 << 40);
        assert!((pa as usize).is_multiple_of(BLOCK) && pa != pb);
        // SAFETY: 100 bytes were handed out.
        unsafe { pa.write_bytes(0xab, 100) };
        drop(a);
        // The lowest free place (another test may have taken it meanwhile;
        // zeroed either way).
        let mut c = Upload::new(100).unwrap();
        // SAFETY: as above.
        assert!(unsafe { std::slice::from_raw_parts(c.start(), 100) }.iter().all(|&x| x == 0));
        // More than an arena.
        let mut d = Upload::new(ARENA + 1).unwrap();
        // SAFETY: the bytes were handed out.
        unsafe { d.start().add(ARENA).write(1) };
        drop(b);
    }

    #[test]
    fn a_gap_is_blocks_side_by_side() {
        let ends = [1, 0, 1, 0, 0, 1];
        assert_eq!(gap(&ends, 1), Some(1));
        assert_eq!(gap(&ends, 2), Some(3));
        assert_eq!(gap(&ends, 3), None);
    }

    #[test]
    fn lookup_stays_inside_initialized_upload_bytes() {
        let at = LOW_START;
        let next_at = at + 2 * BLOCK;
        let arena = Arena { at, ends: vec![BLOCK + 21, BLOCK + 21, 2 * BLOCK + 49, 0] };
        assert_eq!(arena.block_at(at + 8), Some((at, BLOCK + 20)));
        assert_eq!(arena.block_at(at + BLOCK + 8), Some((at + BLOCK, 20)));
        assert_eq!(arena.block_at(at + BLOCK + 20), None);
        assert_eq!(arena.block_at(next_at), Some((next_at, 48)));
        assert_eq!(arena.block_at(at + 3 * BLOCK), None);
    }

    #[test]
    fn failed_setup_releases_committed_upload_memory() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_FREE, MEMORY_BASIC_INFORMATION, VirtualQuery};

        let mut address = 0;
        let state = |at: usize| {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: VirtualQuery fills the output for the address without reading the address itself.
            assert_ne!(unsafe { VirtualQuery(at as *const _, &mut info, std::mem::size_of_val(&info)) }, 0);
            info.State
        };
        assert!(reserve_for::<()>(BLOCK, |at| {
            address = at;
            assert_eq!(state(at), MEM_COMMIT);
            None
        }).is_none());
        assert_ne!(address, 0);
        assert_eq!(state(address), MEM_FREE);
    }
}
