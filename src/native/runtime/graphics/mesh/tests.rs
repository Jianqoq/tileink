use super::super::resident::Copies;
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
struct Mock {
    fail_write: Cell<bool>,
    limit: Option<usize>,
}

impl Device for Mock {
    type Buffer = RefCell<Vec<u8>>;
    fn alignment(&self) -> usize {
        256
    }

    fn allocate(&self, size: usize) -> Result<(Self::Buffer, Self::Buffer)> {
        if self.limit.is_some_and(|limit| size > limit) {
            return Err("out of space".into());
        }
        Ok((RefCell::default(), RefCell::new(vec![0xcc; size])))
    }

    fn write(&self, staging: &Self::Buffer, offset: usize, data: &Payload<'_>) -> Result<()> {
        if self.fail_write.replace(false) {
            return Err("map failed".into());
        }
        let mut bytes = staging.borrow_mut();
        let dst = &mut bytes[offset..][..data.len];
        // SAFETY: the slice bounds cover the payload, allocated independently.
        unsafe { data.copy_to(dst.as_mut_ptr()) };
        Ok(())
    }
}

#[test]
fn shared_views_use_distinct_aligned_offsets_and_one_upload() -> Result<()> {
    let d = Mock::default();
    let pool = Pool::default();
    let a = Buffers::packed(&d, Some(&pool), &[1; 96], &[2; 12])?;
    let b = Buffers::packed(&d, Some(&pool), &[3; 264], &[4; 24])?;
    assert!(Rc::ptr_eq(&a.vertex.page, &b.index.page));
    assert_ne!(a.vertex.key(), b.vertex.key());
    assert_eq!(b.pages().count(), 1);
    assert_eq!((b.vertex.len, b.index.len), (264, 24));
    assert_eq!(a.addresses(None, |_| 0), (0, 256));
    assert_eq!(b.addresses(None, |_| 0), (512, 1024));
    let pose = RefCell::default();
    assert_eq!(
        b.addresses(Some(&pose), |v| if std::ptr::eq(v, &pose) {
            10000
        } else {
            0
        }),
        (10000, 1024)
    );
    let page = &a.vertex.page;
    let mut copies = Copies::new(Rc::new(Cell::new(true)));
    {
        let bytes = copies.stage(&page.staging).unwrap().borrow();
        assert_eq!(&bytes[..96], &[1; 96]);
        assert_eq!(&bytes[96..256], &[0; 160]);
        assert_eq!(&bytes[256..268], &[2; 12]);
        assert_eq!(&bytes[512..776], &[3; 264]);
        assert_eq!(&bytes[1024..1048], &[4; 24]);
        assert_eq!(page.used(), 1048);
    }
    assert!(copies.stage(&b.index.page.staging).is_none());
    let c = Buffers::packed(&d, Some(&pool), &[5; 96], &[6; 12])?;
    assert!(!Rc::ptr_eq(page, &c.vertex.page));
    drop(copies);
    assert!(page.staging.source().is_none());
    Ok(())
}

#[test]
fn cancelled_upload_is_retryable_and_only_last_owner_releases_bytes() -> Result<()> {
    let d = Mock::default();
    let pool = Pool::default();
    let budget = Budget::new(1);
    let a = Buffers::packed(&d, Some(&pool), &[7; 12], &[8; 12])?;
    a.account(&budget);
    let mut copies = Copies::new(Rc::new(Cell::new(false)));
    assert!(copies.stage(&a.vertex.page.staging).is_some());
    drop(copies);
    d.fail_write.set(true);
    assert!(Buffers::packed(&d, Some(&pool), &[1; 20], &[2; 12]).is_err());
    let b = Buffers::packed(&d, Some(&pool), &[3; 20], &[4; 12])?;
    assert_eq!(b.vertex.offset, 512);
    assert!(Rc::ptr_eq(&a.index.page, &b.vertex.page));
    b.account(&budget);
    let mut seen = BTreeSet::new();
    assert_eq!(a.profile_bytes(&mut seen), FIRST_PAGE as u64);
    assert_eq!(b.profile_bytes(&mut seen), 0);
    drop(a);
    assert_eq!(budget.used(), FIRST_PAGE as u64);
    drop(b);
    assert_eq!(budget.used(), 0);
    assert!(pool.0.borrow().upgrade().is_none());
    Ok(())
}

#[test]
fn split_streams_share_uploads_but_reindex_releases_old_indices() -> Result<()> {
    let d = Mock::default();
    let streams = [Pool::default(), Pool::default()];
    let a = Buffers::split(&d, &[1; 288], &[2; 12], Some(&streams))?;
    let b = Buffers::split(&d, &[3; 64], &[4; 24], Some(&streams))?;
    assert!(Rc::ptr_eq(&a.vertex.page, &b.vertex.page));
    assert!(Rc::ptr_eq(&a.index.page, &b.index.page));
    assert!(!Rc::ptr_eq(&a.index.page, &a.vertex.page));
    assert_eq!(b.addresses(None, |_| 0), (512, 256));
    let mut seen = BTreeSet::new();
    assert_eq!(a.profile_bytes(&mut seen), (FIRST_PAGE * 2) as u64);
    assert_eq!(b.profile_bytes(&mut seen), 0);

    let old = Rc::downgrade(&a.index.page);
    let next = b.reindex(&d, &[5; 36])?;
    assert_eq!(b.vertex.key(), next.vertex.key());
    drop(b);
    assert!(old.upgrade().is_some());
    drop(a);
    assert!(old.upgrade().is_none());
    assert_eq!(next.addresses(None, |_| 0), (512, 0));
    Ok(())
}

#[test]
fn tight_allocation_retries_only_allocation_failures_and_cuts_retire_separately() -> Result<()> {
    let d = Mock {
        limit: Some(268),
        ..Default::default()
    };
    let pool = Pool::default();
    d.fail_write.set(true);
    assert!(Buffers::packed(&d, Some(&pool), &[0; 64], &[1; 12]).is_err());
    assert!(pool.0.borrow().upgrade().is_none());
    let a = Buffers::packed(&d, Some(&pool), &[0; 64], &[1; 12])?;
    assert_eq!(a.vertex.page.capacity, 268);
    let b = Buffers::split(&d, &[0; 64], &[1; 12], None)?;
    let old = Rc::downgrade(&b.index.page);
    let c = b.reindex(&d, &[2; 24])?;
    assert_eq!(b.vertex.key(), c.vertex.key());
    assert_eq!(c.pages().count(), 2);
    drop(b);
    assert!(old.upgrade().is_none());
    assert_eq!(c.profile_bytes(&mut BTreeSet::new()), 64 + 24);
    Ok(())
}
