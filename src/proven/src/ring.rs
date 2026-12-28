//! A ring buffer that keeps the last items of a stream.

use core::num::NonZeroUsize;

use vstd::prelude::*;

verus! {

/// The last `capacity` items of a stream.
///
/// It allocates its storage once, and a push into a full ring writes over the
/// oldest item.
#[derive(Debug)]
pub struct Ring<T> {
    /// The items, in the order of their slots.
    items: Vec<T>,
    /// The largest number of items.
    capacity: usize,
    /// The slot of the oldest item when the storage is full. Before that it is 0.
    start: usize,
}

impl<T: Copy> Ring<T> {
    /// An empty ring that holds `capacity` items.
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> (ring: Ring<T>) {
        Ring { items: Vec::with_capacity(capacity.get()), capacity: capacity.get(), start: 0 }
    }

    /// Adds an item as the newest. A full ring drops its oldest item.
    pub fn push(&mut self, item: T) {
        if self.items.len() < self.capacity {
            // Verus lets no call that can unwind hold a `&mut` to a field of a
            // type with an invariant, thus the storage moves out for the push.
            let mut items = Vec::new();
            core::mem::swap(&mut items, &mut self.items);
            items.push(item);
            self.items = items;
        } else {
            self.items[self.start] = item;
            self.start = (self.start + 1) % self.capacity;
        }
    }

    /// The largest number of items that the ring holds.
    #[must_use]
    pub fn capacity(&self) -> (capacity: usize) {
        self.capacity
    }

    /// The items from the oldest to the newest, in two parts.
    #[must_use]
    pub fn as_slices(&self) -> (parts: (&[T], &[T])) {
        let (newer, older) = self.items.as_slice().split_at(self.start);
        (older, newer)
    }
}

} // verus!
