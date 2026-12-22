//! Immutable geometry belongs in device-local memory. Stage it on the first
//! draw, retaining the host copy only until that submission retires. Recording
//! can fail before submission, so taking a copy must be reversible.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(crate) struct Pending<T>(Rc<RefCell<Option<T>>>);

impl<T> Pending<T> {
    /// A recorded copy has already taken the staging resource. Only an
    /// unsubmitted page (including a rolled-back copy) can accept more bytes.
    pub(super) fn source(&self) -> Option<std::cell::Ref<'_, T>> {
        std::cell::Ref::filter_map(self.0.borrow(), Option::as_ref).ok()
    }

    pub(crate) fn new(source: T) -> Self {
        Self(Rc::new(RefCell::new(Some(source))))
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
        let source = pending.0.borrow_mut().take()?;
        self.retained.push((Pending(Rc::clone(&pending.0)), source));
        self.retained.last().map(|(_, copy)| copy)
    }
}

impl<T> Drop for Copies<T> {
    fn drop(&mut self) {
        if !self.accepted.get() {
            for (pending, source) in self.retained.drain(..) {
                pending.0.replace(Some(source));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
