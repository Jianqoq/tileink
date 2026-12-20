//! Account immutable allocations, not instances or submissions. A lease is
//! released only with the last reference, including pending queue ownership.
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
};

pub(in crate::native) struct Budget {
    used: Cell<u64>,
    limit: Cell<u64>,
}

impl Budget {
    pub fn new(mib: u32) -> Rc<Self> {
        Rc::new(Self {
            used: Cell::default(),
            limit: Cell::new(u64::from(mib) << 20),
        })
    }
    pub fn resize(&self, mib: u32) {
        self.limit.set(u64::from(mib) << 20);
    }
    pub const fn used(&self) -> u64 {
        self.used.get()
    }
    pub const fn limit(&self) -> u64 {
        self.limit.get()
    }
    pub const fn over(&self) -> bool {
        self.used() > self.limit()
    }
    pub const fn available(&self) -> u64 {
        self.limit().saturating_sub(self.used())
    }
}

#[derive(Default)]
pub(in crate::native) struct Reservation(OnceCell<Lease>);
struct Lease {
    pool: Rc<Budget>,
    bytes: u64,
}
impl Reservation {
    pub fn account(&self, pool: &Rc<Budget>, bytes: u64) {
        self.0.get_or_init(|| {
            pool.used.set(pool.used() + bytes);
            Lease {
                pool: Rc::clone(pool),
                bytes,
            }
        });
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.pool.used.set(self.pool.used() - self.bytes);
    }
}

#[test]
fn mega_geometry_reservations_follow_last_owner() {
    let budget = Budget::new(1);
    let allocation = Rc::new(Reservation::default());
    let submitted = Rc::clone(&allocation);
    allocation.account(&budget, 1024);
    submitted.account(&budget, 1024);
    assert_eq!(budget.available(), (1 << 20) - 1024);
    budget.resize(0);
    drop(allocation);
    assert!(budget.over());
    assert_eq!(budget.available(), 0);
    drop(submitted);
    assert_eq!(budget.used(), 0);
}
