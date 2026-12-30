//! A ring buffer that keeps the last items of a stream.
//!
//! `last_of` is the spec of the ring. Verus proves that a ring of capacity `n`
//! holds the last `n` items that a caller pushed, oldest first, for each number of
//! pushes: a new ring holds no item, and [`Ring::push`] keeps the rule.

use core::num::NonZeroUsize;

use vstd::prelude::*;

verus! {

/// The last `count` items of `pushes`, or all of them when there are not more.
pub open spec fn last_of<T>(pushes: Seq<T>, count: int) -> Seq<T> {
    if pushes.len() <= count {
        pushes
    } else {
        pushes.skip(pushes.len() - count)
    }
}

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

impl<T> Ring<T> {
    /// The slot of the oldest item exists, and it is 0 until the storage is full.
    #[verifier::type_invariant]
    closed spec fn is_well_formed(self) -> bool {
        &&& self.items@.len() <= self.capacity
        &&& self.start < self.capacity
        &&& self.items@.len() < self.capacity ==> self.start == 0
    }

    /// The largest number of items, for the specs.
    pub closed spec fn spec_capacity(&self) -> usize {
        self.capacity
    }
}

impl<T> View for Ring<T> {
    type V = Seq<T>;

    /// The items from the oldest to the newest.
    closed spec fn view(&self) -> Seq<T> {
        self.items@.skip(self.start as int) + self.items@.take(self.start as int)
    }
}

impl<T: Copy> Ring<T> {
    /// An empty ring that holds `capacity` items.
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> (ring: Ring<T>)
        ensures
            ring@ == Seq::<T>::empty(),
            ring.spec_capacity() == capacity@,
    {
        let ring = Ring {
            items: Vec::with_capacity(capacity.get()),
            capacity: capacity.get(),
            start: 0,
        };
        assert(ring@ =~= Seq::empty());
        ring
    }

    /// Adds an item as the newest. A full ring drops its oldest item.
    #[expect(
        clippy::indexing_slicing,
        reason = "the type invariant holds `start` below the length of a full ring, and Verus proves the bound of the index"
    )]
    pub fn push(&mut self, item: T)
        ensures
            final(self).spec_capacity() == old(self).spec_capacity(),
            forall|pushes: Seq<T>|
                old(self)@ == #[trigger] last_of(pushes, old(self).spec_capacity() as int)
                    ==> final(self)@ == last_of(
                    pushes.push(item),
                    old(self).spec_capacity() as int,
                ),
    {
        proof {
            use_type_invariant(&*self);
        }
        if self.items.len() < self.capacity {
            // Verus lets no call that can unwind hold a `&mut` to a field of a
            // type with an invariant, thus the storage moves out for the push.
            let mut items = Vec::new();
            core::mem::swap(&mut items, &mut self.items);
            items.push(item);
            self.items = items;
            assert(self@ =~= old(self)@.push(item));
        } else {
            self.items[self.start] = item;
            self.start = (self.start + 1) % self.capacity;
            proof {
                let after = old(self).start + 1;
                if after == self.capacity {
                    vstd::arithmetic::div_mod::lemma_mod_self_0(after);
                } else {
                    vstd::arithmetic::div_mod::lemma_small_mod(after as nat, self.capacity as nat);
                }
                assert(self@ =~= old(self)@.drop_first().push(item));
            }
        }
        assert forall|pushes: Seq<T>|
            old(self)@ == #[trigger] last_of(
                pushes,
                old(self).spec_capacity() as int,
            ) implies final(self)@ == last_of(
            pushes.push(item),
            old(self).spec_capacity() as int,
        ) by {
            assert(self@ =~= last_of(pushes.push(item), old(self).spec_capacity() as int));
        }
    }

    /// The largest number of items that the ring holds.
    #[must_use]
    pub fn capacity(&self) -> (capacity: usize)
        ensures
            capacity == self.spec_capacity(),
    {
        self.capacity
    }

    /// The items from the oldest to the newest, in two parts.
    #[must_use]
    pub fn as_slices(&self) -> (parts: (&[T], &[T]))
        ensures
            parts.0@ + parts.1@ == self@,
            self@.len() <= self.spec_capacity(),
    {
        proof {
            use_type_invariant(self);
        }
        let (newer, older) = self.items.as_slice().split_at(self.start);
        (older, newer)
    }
}

} // verus!
