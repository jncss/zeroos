//! Dynamic memory: supports `Box`, `Vec`, `String` and the rest of `alloc`.
//!
//! It is a *buddy* allocator. The size of every block is a power of two, and the block is
//! aligned to it. To get a small block, a large one is split in halves as many times as
//! needed, and when it is freed it is joined again with its buddy if that is also free.
//! Altogether it takes a few dozen steps at most, and this bounds the time spent with
//! interrupts masked.

use crate::lock::Lock;
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ptr,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

/// Blocks go from 2^5 = 32 bytes to 2^27 = 128 MiB.
const MIN_ORDER: usize = 5;
const MAX_ORDER: usize = 27;
const ORDERS: usize = MAX_ORDER - MIN_ORDER + 1;

/// Memory that programs cannot use up. The kernel stops if it has none left for its own
/// things, such as stacks and queues: that must not depend on what they do.
const RESERVE: usize = 32 << 20;
/// Blocks larger than this one (64 KiB) never come from the reserve either. Only the content
/// of files needs them, and whoever requests it knows what to do if there is none.
const MAX_RESERVED_ORDER: usize = 16;

static TOTAL: AtomicUsize = AtomicUsize::new(0);

/// The first 2 MiB belong to the kernel (linker.ld checks it).
const START: usize = 2 << 20;

#[global_allocator]
static HEAP: Heap = Heap {
    lock: Lock::new(),
    buddy: UnsafeCell::new(Buddy {
        free_lists: [0; ORDERS],
        pair_maps: [0; ORDERS],
        free_bytes: 0,
    }),
};

struct Heap {
    lock: Lock,
    buddy: UnsafeCell<Buddy>,
}

// SAFETY: `buddy` is only accessed while holding `lock`.
unsafe impl Sync for Heap {}

struct Buddy {
    /// First free block of each size, or 0.
    free_lists: [usize; ORDERS],
    /// Address of a bitmap for each size, with one bit per pair of blocks: 1 if exactly
    /// one of them is free.
    pair_maps: [usize; ORDERS],
    free_bytes: usize,
}

/// What is written at the beginning of each free block.
struct Links {
    previous: usize,
    next: usize,
}

/// Gives `alloc` the free RAM up to `end`. Must be called only once, after `mmu::init`.
/// Until then, allocating memory fails.
pub fn init(end: usize) {
    HEAP.with(|buddy| {
        // The bitmaps go at the very beginning.
        let mut address = START;
        for order in MIN_ORDER..=MAX_ORDER {
            let pairs = (end >> (order + 1)) + 1;
            buddy.pair_maps[order - MIN_ORDER] = address;
            address += pairs.div_ceil(64) * size_of::<u64>();
        }
        address = address.next_multiple_of(1 << MIN_ORDER);
        assert!(address < end, "not enough RAM");
        // SAFETY: it is free RAM, mapped and not yet used by anybody.
        unsafe { ptr::write_bytes(START as *mut u8, 0, address - START) };

        // The rest is split into blocks as large as the alignment allows.
        while end - address >= 1 << MIN_ORDER {
            let order = (address.trailing_zeros() as usize)
                .min((end - address).ilog2() as usize)
                .min(MAX_ORDER);
            // SAFETY: it is free memory that had not been handed over before.
            unsafe { buddy.release(address, order) };
            address += 1 << order;
        }
    });
    TOTAL.store(free_bytes(), Relaxed);
}

/// Bytes there were at the beginning.
pub fn total_bytes() -> usize {
    TOTAL.load(Relaxed)
}

/// Bytes left free. They may be spread over many blocks.
pub fn free_bytes() -> usize {
    HEAP.with(|buddy| buddy.free_bytes)
}

/// Tells whether only the reserve is left. In that case, no new work from programs that
/// uses kernel memory must be accepted.
pub fn is_low() -> bool {
    free_bytes() < RESERVE
}

/// Memory full of zeros for a program, which never comes from the reserve. It is null if
/// there is not enough. It is freed with `dealloc`.
pub fn allocate_for_program(layout: Layout) -> *mut u8 {
    let block = order_for(layout)
        .and_then(|order| HEAP.with(|buddy| buddy.take(order, true)))
        .map_or(ptr::null_mut(), |block| block as *mut u8);
    if !block.is_null() {
        // SAFETY: the block is new and has at least `layout.size()` bytes.
        unsafe { ptr::write_bytes(block, 0, layout.size()) };
    }
    block
}

impl Heap {
    fn with<R>(&self, f: impl FnOnce(&mut Buddy) -> R) -> R {
        // SAFETY: the lock guarantees that there is no other reference.
        self.lock.with(|| f(unsafe { &mut *self.buddy.get() }))
    }
}

/// Block size needed by a request, as an exponent of 2.
fn order_for(layout: Layout) -> Option<usize> {
    let size = layout.size().max(layout.align()).max(1 << MIN_ORDER);
    let order = size.checked_next_power_of_two()?.ilog2() as usize;
    (order <= MAX_ORDER).then_some(order)
}

// SAFETY: `Buddy` never hands out two overlapping blocks, and each block is large enough
// and sufficiently aligned for its request.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        order_for(layout)
            .and_then(|order| self.with(|buddy| buddy.take(order, order > MAX_RESERVED_ORDER)))
            .map_or(ptr::null_mut(), |block| block as *mut u8)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if let Some(order) = order_for(layout) {
            // SAFETY: the caller guarantees that the block comes from `alloc` with the same
            // `layout`, and that it no longer uses it.
            self.with(|buddy| unsafe { buddy.release(pointer as usize, order) });
        }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller guarantees that `new_size` is valid for the alignment.
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        if order_for(new_layout) == order_for(layout) {
            return pointer; // it still fits, and not enough is left over to change blocks
        }
        // SAFETY: the two blocks are different, and the size of the smaller one is copied.
        unsafe {
            let new_pointer = self.alloc(new_layout);
            if !new_pointer.is_null() {
                ptr::copy_nonoverlapping(pointer, new_pointer, layout.size().min(new_size));
                self.dealloc(pointer, layout);
            }
            new_pointer
        }
    }
}

impl Buddy {
    /// Takes a free block of 2^`order` bytes, splitting a larger one if needed. With
    /// `keep_reserve`, only if the whole reserve is still left.
    fn take(&mut self, order: usize, keep_reserve: bool) -> Option<usize> {
        if keep_reserve && self.free_bytes < (1 << order) + RESERVE {
            return None;
        }
        let mut current =
            (order..=MAX_ORDER).find(|&order| self.free_lists[order - MIN_ORDER] != 0)?;
        let block = self.free_lists[current - MIN_ORDER];
        // SAFETY: it comes from a list of free blocks, and so do its halves.
        unsafe {
            self.unlink(block, current);
            self.toggle_pair(block, current);
            while current > order {
                current -= 1;
                let upper_half = block + (1 << current);
                self.link(upper_half, current);
                self.toggle_pair(upper_half, current);
            }
        }
        self.free_bytes -= 1 << order;
        Some(block)
    }

    /// Gives back a block, joining it with its buddy as long as that one is free.
    ///
    /// # Safety
    /// The block must belong to the allocator and must not be in use by anybody.
    unsafe fn release(&mut self, mut block: usize, mut order: usize) {
        self.free_bytes += 1 << order;
        // SAFETY: the block is free, and when the bit becomes 0 so is its buddy.
        unsafe {
            while !self.toggle_pair(block, order) {
                self.unlink(block ^ (1 << order), order);
                block &= !(1 << order);
                order += 1;
            }
            self.link(block, order);
        }
    }

    /// Records that a block has gone from free to used, or the other way around. Returns
    /// whether exactly one of the pair is free now. The largest blocks are never joined:
    /// they behave as if their buddy were always in use.
    ///
    /// # Safety
    /// The block must belong to the allocator.
    unsafe fn toggle_pair(&mut self, block: usize, order: usize) -> bool {
        if order == MAX_ORDER {
            return true;
        }
        let pair = block >> (order + 1);
        let word = (self.pair_maps[order - MIN_ORDER] as *mut u64).wrapping_add(pair / 64);
        let bit = 1 << (pair % 64);
        // SAFETY: `init` has reserved one bit for each pair.
        unsafe {
            *word ^= bit;
            *word & bit != 0
        }
    }

    /// Adds a block to the free list of its size.
    ///
    /// # Safety
    /// The block must be free and not be in any list.
    unsafe fn link(&mut self, block: usize, order: usize) {
        let first = &mut self.free_lists[order - MIN_ORDER];
        // SAFETY: free blocks belong to the allocator, and `Links` fits in them.
        unsafe {
            (block as *mut Links).write(Links {
                previous: 0,
                next: *first,
            });
            if *first != 0 {
                (*(*first as *mut Links)).previous = block;
            }
        }
        *first = block;
    }

    /// Removes a block from the free list of its size.
    ///
    /// # Safety
    /// The block must be in this list.
    unsafe fn unlink(&mut self, block: usize, order: usize) {
        // SAFETY: all the links point to free blocks, or are 0.
        unsafe {
            let Links { previous, next } = (block as *const Links).read();
            if previous == 0 {
                self.free_lists[order - MIN_ORDER] = next;
            } else {
                (*(previous as *mut Links)).next = next;
            }
            if next != 0 {
                (*(next as *mut Links)).previous = previous;
            }
        }
    }
}
