//! Immutable geometry belongs in device-local memory. Stage it on the first
//! draw, retaining the host copy only until that submission retires. Recording
//! can fail before submission, so taking a copy must be reversible.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

// Only uploads retired by the native queue are reusable. The queue owns the
// buffer in between, including across cancellation and a second recording.
pub(crate) struct Reuse<T> {
    free: Vec<(usize, T)>,
    bytes: usize,
    limit: usize,
    in_flight: usize,
}

impl<T> Reuse<T> {
    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            free: Vec::new(),
            bytes: 0,
            limit,
            in_flight: 0,
        }
    }
    pub(crate) fn take(&mut self, bytes: usize) -> Option<T> {
        let i = self.free.iter().position(|(size, _)| *size == bytes)?;
        self.bytes -= bytes;
        Some(self.free.swap_remove(i).1)
    }
    pub(crate) fn trim(&mut self, limit: usize) {
        while self.bytes > limit {
            let Some((bytes, _)) = self.free.pop() else {
                break;
            };
            self.bytes -= bytes;
        }
    }
    pub(crate) const fn bytes(&self) -> usize {
        self.bytes + self.in_flight
    }
    pub(crate) const fn in_flight(&self) -> usize {
        self.in_flight
    }
    fn put(&mut self, bytes: usize, source: T) {
        self.in_flight -= bytes;
        if bytes <= self.limit {
            self.trim(self.limit - bytes);
            self.free.push((bytes, source));
            self.bytes += bytes;
        }
    }
}

struct Return<T> {
    bytes: usize,
    pool: std::rc::Weak<RefCell<Reuse<T>>>,
}

struct Staging<T> {
    source: Option<T>,
    recycle: Option<Return<T>>,
}

impl<T> Drop for Staging<T> {
    fn drop(&mut self) {
        if let Some(place) = &self.recycle
            && let Some(pool) = place.pool.upgrade()
        {
            pool.borrow_mut().in_flight -= place.bytes;
        }
    }
}

pub(crate) struct Pending<T>(Rc<RefCell<Staging<T>>>);

impl<T> Pending<T> {
    /// A recorded copy has already taken the staging resource. Only an
    /// unsubmitted page (including a rolled-back copy) can accept more bytes.
    pub(super) fn source(&self) -> Option<std::cell::Ref<'_, T>> {
        std::cell::Ref::filter_map(self.0.borrow(), |s| s.source.as_ref()).ok()
    }

    pub(crate) fn new(source: T) -> Self {
        Self(Rc::new(RefCell::new(Staging {
            source: Some(source),
            recycle: None,
        })))
    }
    pub(crate) fn reusable(source: T, bytes: usize, pool: &Rc<RefCell<Reuse<T>>>) -> Self {
        pool.borrow_mut().in_flight += bytes;
        Self(Rc::new(RefCell::new(Staging {
            source: Some(source),
            recycle: Some(Return {
                bytes,
                pool: Rc::downgrade(pool),
            }),
        })))
    }
}

pub(crate) struct Copies<T> {
    accepted: Rc<Cell<bool>>,
    retained: Vec<(Pending<T>, T)>,
}

impl<T> Copies<T> {
    pub(crate) const fn new(accepted: Rc<Cell<bool>>) -> Self {
        Self {
            accepted,
            retained: Vec::new(),
        }
    }
    pub(crate) fn stage(&mut self, pending: &Pending<T>) -> Option<&T> {
        let source = pending.0.borrow_mut().source.take()?;
        self.retained.push((Pending(Rc::clone(&pending.0)), source));
        self.retained.last().map(|(_, copy)| copy)
    }
}

impl<T> Drop for Copies<T> {
    fn drop(&mut self) {
        for (pending, source) in self.retained.drain(..) {
            let mut lease = pending.0.borrow_mut();
            if !self.accepted.get() {
                lease.source = Some(source);
            } else if let Some(place) = lease.recycle.take()
                && let Some(pool) = place.pool.upgrade()
            {
                pool.borrow_mut().put(place.bytes, source);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reusable_upload_is_returned_only_after_an_accepted_copy_retires() {
        let pool = Rc::new(RefCell::new(Reuse::new(64)));
        let pending = Pending::reusable(7, 64, &pool);
        let accepted = Rc::new(Cell::new(false));
        {
            let mut cancelled = Copies::new(Rc::clone(&accepted));
            assert_eq!(cancelled.stage(&pending), Some(&7));
        }
        assert_eq!(pool.borrow().bytes(), 64);
        assert!(pool.borrow_mut().take(64).is_none());
        let mut live = Copies::new(Rc::clone(&accepted));
        assert_eq!(live.stage(&pending), Some(&7));
        accepted.set(true);
        drop(pending);
        assert!(pool.borrow_mut().take(64).is_none());
        drop(live);
        assert!(pool.borrow_mut().take(32).is_none());
        assert_eq!(pool.borrow_mut().take(64), Some(7));
        assert_eq!(pool.borrow().bytes(), 0);
        let cancelled = Pending::reusable(8, 80, &pool);
        drop(cancelled);
        assert_eq!(pool.borrow().bytes(), 0);
        let oversized = Pending::reusable(9, 80, &pool);
        let mut live = Copies::new(accepted);
        assert_eq!(live.stage(&oversized), Some(&9));
        drop(live);
        assert_eq!(pool.borrow().bytes(), 0);
    }

    #[test]
    fn uploads_retry_cancelled_lists_and_retire_once_after_submission() {
        let accepted = Rc::new(Cell::new(false));
        let bytes = Rc::new([42u32]);
        let staging = Pending::new(Rc::clone(&bytes));
        let mut first = Copies::new(Rc::clone(&accepted));
        assert_eq!(first.stage(&staging), Some(&bytes));
        assert!(first.stage(&staging).is_none());
        drop(first);
        let mut retry = Copies::new(Rc::clone(&accepted));
        assert_eq!(retry.stage(&staging), Some(&bytes));
        accepted.set(true);
        let mut next = Copies::new(Rc::new(Cell::new(false)));
        assert!(next.stage(&staging).is_none());
        assert_eq!(Rc::strong_count(&bytes), 2);
        drop(retry);
        assert_eq!(Rc::strong_count(&bytes), 1);
        assert!(next.stage(&staging).is_none());
    }
}
