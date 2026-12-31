//! Dynamic memory for programs: supports `Vec`, `String` and the rest of `alloc`.
//!
//! Block sizes are powers of two. Those up to 32 KiB come from 64 KiB regions that are
//! requested from the kernel and split in halves; when freed, they are kept for the next
//! request of the same size. Larger ones are requested from the kernel and given back to
//! it.

use crate::{abi, call};
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ptr,
};

/// Small blocks go from 2^4 = 16 bytes to 2^15 = 32 KiB.
const MIN_ORDER: usize = 4;
const CHUNK_ORDER: usize = 16;

/// First free block of each size, or 0. Each free block starts with the address of the next
/// one.
struct Allocator(UnsafeCell<[usize; CHUNK_ORDER - MIN_ORDER]>);

// SAFETY: a program only has one thread of execution.
unsafe impl Sync for Allocator {}

#[global_allocator]
static ALLOCATOR: Allocator = Allocator(UnsafeCell::new([0; CHUNK_ORDER - MIN_ORDER]));

fn order_for(layout: Layout) -> usize {
    let size = layout.size().max(layout.align()).max(1 << MIN_ORDER);
    size.next_power_of_two().ilog2() as usize
}

// SAFETY: every block is large enough, aligned to its size and does not overlap any other.
// Large ones are aligned to 64 KiB, and none needing more than that is handed out.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let order = order_for(layout);
        if order < CHUNK_ORDER {
            // SAFETY: there is no other reference: there is only one thread, and `take`
            // does not call anything else here.
            unsafe { take(&mut *self.0.get(), order) as *mut u8 }
        } else if layout.align() > 1 << CHUNK_ORDER {
            ptr::null_mut()
        } else {
            allocate(layout.size()) as *mut u8
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the same conditions. Memory from the kernel already comes full of zeros.
        unsafe {
            let block = self.alloc(layout);
            if !block.is_null() && order_for(layout) < CHUNK_ORDER {
                ptr::write_bytes(block, 0, layout.size());
            }
            block
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        let order = order_for(layout);
        if order < CHUNK_ORDER {
            // SAFETY: the block comes from `alloc`, and the caller no longer uses it.
            unsafe { put(&mut *self.0.get(), order, block as usize) };
        } else {
            let _ = call(abi::FREE, [block as usize, 0, 0, 0]);
        }
    }
}

/// Memory from the kernel, or 0 if there is not enough.
fn allocate(size: usize) -> usize {
    call(abi::ALLOCATE, [size, 0, 0, 0]).unwrap_or(0)
}

/// Takes a block of 2^`order` bytes, splitting a larger one if needed. 0 if there is none.
///
/// # Safety
/// The lists must be correct.
unsafe fn take(lists: &mut [usize; CHUNK_ORDER - MIN_ORDER], order: usize) -> usize {
    if order == CHUNK_ORDER {
        return allocate(1 << CHUNK_ORDER);
    }
    let first = lists[order - MIN_ORDER];
    if first != 0 {
        // SAFETY: it is a free block, and it holds the address of the next one.
        lists[order - MIN_ORDER] = unsafe { *(first as *const usize) };
        return first;
    }
    // SAFETY: both halves are free.
    unsafe {
        let block = take(lists, order + 1);
        if block != 0 {
            put(lists, order, block + (1 << order));
        }
        block
    }
}

/// Puts a block in the free list.
///
/// # Safety
/// The block must be of this size and must not be in use by anybody.
unsafe fn put(lists: &mut [usize; CHUNK_ORDER - MIN_ORDER], order: usize, block: usize) {
    let first = &mut lists[order - MIN_ORDER];
    // SAFETY: the block is free, and an address fits in it.
    unsafe { *(block as *mut usize) = *first };
    *first = block;
}
