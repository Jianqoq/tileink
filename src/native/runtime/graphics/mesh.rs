//! Immutable meshes created together can share a device allocation. The first
//! consumer seals the page by taking its staging buffer. Meshes uploaded later
//! never write or transition a page that might still be in use by the queue.
use super::resident::Pending;
use crate::native::runtime::{
    Result,
    residency::{Budget, Reservation},
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

#[cfg(test)]
mod tests;

// Grow only during a burst of uploads. Do not pin a scene-sized allocation
// when a single mesh outlives its neighbours.
const FIRST_PAGE: usize = 64 << 10;
const MAX_PAGE: usize = 16 << 20;

pub(crate) trait Device {
    type Buffer;
    fn alignment(&self) -> usize;
    fn allocate(&self, bytes: usize) -> Result<(Self::Buffer, Self::Buffer)>;
    fn write(&self, staging: &Self::Buffer, offset: usize, data: &Payload<'_>) -> Result<()>;
}

// The renderer owns allocation. Only a fresh, unmapped staging buffer and
// its stateless writer can cross to a decoding worker.
pub(crate) trait TransferDevice {
    type Buffer;
    fn alignment(&self) -> usize;
    fn local(&self, bytes: usize) -> Result<Self::Buffer>;
    fn host(&self, bytes: usize) -> Result<Self::Buffer>;
    fn write_host(staging: &Self::Buffer, offset: usize, data: &Payload<'_>) -> Result<()>;
}

impl<D: TransferDevice> Device for D {
    type Buffer = D::Buffer;
    fn alignment(&self) -> usize {
        TransferDevice::alignment(self)
    }
    fn allocate(&self, bytes: usize) -> Result<(Self::Buffer, Self::Buffer)> {
        Ok((self.local(bytes)?, self.host(bytes)?))
    }
    fn write(&self, staging: &Self::Buffer, offset: usize, data: &Payload<'_>) -> Result<()> {
        Self::write_host(staging, offset, data)
    }
}

pub(crate) struct Transfer<B> {
    staging: B,
    align: usize,
    size: usize,
    writer: fn(&B, usize, &Payload<'_>) -> Result<()>,
}

pub(crate) struct Filled<B> {
    staging: B,
    size: usize,
    vertex: u32,
    index: u32,
    offset: u64,
}

impl<B> Transfer<B> {
    pub(crate) fn reserve<D: TransferDevice<Buffer = B>>(
        d: &D,
        free: &RefCell<super::resident::Reuse<B>>,
        vertices: usize,
        indices: usize,
    ) -> Result<(Self, bool)> {
        let align = d.alignment();
        let size = vertices
            .checked_next_multiple_of(align)
            .and_then(|v| v.checked_add(indices))
            .ok_or("mesh upload overflow")?;
        let (staging, reused) = if let Some(b) = free.borrow_mut().take(size) {
            (b, true)
        } else {
            (d.host(size)?, false)
        };
        Ok((
            Self {
                staging,
                size,
                align,
                writer: D::write_host,
            },
            reused,
        ))
    }

    pub(crate) fn write(self, vertices: &[u8], indices: &[u8]) -> Result<Filled<B>> {
        let payload = Payload::new(vertices, indices, self.align)?;
        if payload.len != self.size || indices.is_empty() {
            return Err("mesh transfer size mismatch".into());
        }
        (self.writer)(&self.staging, 0, &payload)?;
        Ok(Filled {
            staging: self.staging,
            size: self.size,
            vertex: vertices.len() as u32,
            index: indices.len() as u32,
            offset: payload.split as u64,
        })
    }
}

impl<B> Filled<B> {
    pub(crate) fn finish(
        self,
        d: &impl TransferDevice<Buffer = B>,
        pool: &Rc<RefCell<super::resident::Reuse<B>>>,
    ) -> Result<Buffers<B>> {
        let page = Rc::new(Page {
            buffer: d.local(self.size)?,
            staging: Pending::reusable(self.staging, self.size, pool),
            capacity: self.size,
            used: Cell::new(self.size),
            reservation: Reservation::default(),
        });
        Ok(Buffers {
            vertex: Span {
                page: Rc::clone(&page),
                offset: 0,
                len: self.vertex,
            },
            index: Span {
                page,
                offset: self.offset,
                len: self.index,
            },
        })
    }
}

/// Gaps before a vertex or index view belong to the allocation, never to an SRV.
pub(crate) struct Payload<'a> {
    first: &'a [u8],
    second: &'a [u8],
    split: usize,
    pub len: usize,
}

impl<'a> Payload<'a> {
    fn new(first: &'a [u8], second: &'a [u8], align: usize) -> Result<Self> {
        if first.is_empty()
            || first.len() > u32::MAX as usize
            || second.len() > u32::MAX as usize
            || !align.is_power_of_two()
        {
            return Err("invalid geometry size or alignment".into());
        }
        let split = if second.is_empty() {
            first.len()
        } else {
            first
                .len()
                .checked_next_multiple_of(align)
                .ok_or("mesh alignment overflow")?
        };
        let len = split
            .checked_add(second.len())
            .ok_or("geometry allocation overflow")?;
        Ok(Self {
            first,
            second,
            split,
            len,
        })
    }

    /// # Safety
    /// The destination owns len writable bytes and does not overlap either input.
    pub const unsafe fn copy_to(&self, dst: *mut u8) {
        // SAFETY: new checked the combined size, and the two intervals are disjoint.
        unsafe {
            std::ptr::copy_nonoverlapping(self.first.as_ptr(), dst, self.first.len());
            dst.add(self.first.len())
                .write_bytes(0, self.split - self.first.len());
            std::ptr::copy_nonoverlapping(
                self.second.as_ptr(),
                dst.add(self.split),
                self.second.len(),
            );
        }
    }
}

pub(crate) struct Page<B> {
    pub buffer: B,
    pub staging: Pending<B>,
    used: Cell<usize>,
    capacity: usize,
    reservation: Reservation,
}

impl<B> Page<B> {
    pub const fn used(&self) -> u64 {
        self.used.get() as u64
    }
}

pub(crate) struct Span<B> {
    pub page: Rc<Page<B>>,
    pub offset: u64,
    pub len: u32,
}

impl<B> Span<B> {
    pub fn key(&self) -> (*const Page<B>, u64) {
        (Rc::as_ptr(&self.page), self.offset)
    }
    pub fn view(&self) -> (&B, u64, u32) {
        (&self.page.buffer, self.offset, self.len)
    }
}

pub(crate) struct Buffers<B> {
    pub vertex: Span<B>,
    pub index: Span<B>,
}

pub(crate) struct Pool<B>(RefCell<Weak<Page<B>>>);
impl<B> Default for Pool<B> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<B> Pool<B> {
    fn reserve(
        &self,
        d: &impl Device<Buffer = B>,
        data: &Payload<'_>,
    ) -> Result<(Rc<Page<B>>, usize)> {
        if data.len > MAX_PAGE / 2 {
            return allocate(d, data, data.len).map(|page| (page, 0));
        }
        let target = if let Some(page) = self.0.borrow().upgrade()
            && let Some(staging) = page.staging.source()
        {
            let start = page
                .used
                .get()
                .checked_next_multiple_of(d.alignment())
                .ok_or("mesh alignment overflow")?;
            let end = start
                .checked_add(data.len)
                .ok_or("geometry allocation overflow")?;
            if end <= page.capacity {
                d.write(&staging, start, data)?;
                page.used.set(end);
                return Ok((Rc::clone(&page), start));
            }
            (page.capacity * 2).min(MAX_PAGE)
        } else {
            FIRST_PAGE
        };
        let capacity = target.max(data.len.next_multiple_of(FIRST_PAGE));
        let page = allocate(d, data, capacity)?;
        self.0.replace(Rc::downgrade(&page));
        Ok((page, 0))
    }
}

fn allocate<B>(
    d: &impl Device<Buffer = B>,
    data: &Payload<'_>,
    capacity: usize,
) -> Result<Rc<Page<B>>> {
    // If spare capacity does not fit, retry just this mesh. Mapping and
    // upload failures must propagate without publishing a partial range.
    let (buffer, staging, capacity) = match d.allocate(capacity) {
        Ok((buffer, staging)) => (buffer, staging, capacity),
        Err(_) if capacity > data.len => {
            let (buffer, staging) = d.allocate(data.len)?;
            (buffer, staging, data.len)
        }
        Err(e) => return Err(e),
    };
    d.write(&staging, 0, data)?;
    Ok(Rc::new(Page {
        buffer,
        staging: Pending::new(staging),
        used: Cell::new(data.len),
        capacity,
        reservation: Reservation::default(),
    }))
}

impl<B> Buffers<B> {
    pub fn packed(
        d: &impl Device<Buffer = B>,
        pool: Option<&Pool<B>>,
        vertices: &[u8],
        indices: &[u8],
    ) -> Result<Self> {
        if indices.is_empty() {
            return Err("empty mesh indices".into());
        }
        let data = Payload::new(vertices, indices, d.alignment())?;
        let (page, start) = if let Some(pool) = pool {
            pool.reserve(d, &data)?
        } else {
            (allocate(d, &data, data.len)?, 0)
        };
        Ok(Self {
            vertex: Span {
                page: Rc::clone(&page),
                offset: start as u64,
                len: vertices.len() as u32,
            },
            index: Span {
                page,
                offset: (start + data.split) as u64,
                len: indices.len() as u32,
            },
        })
    }
    fn separate(
        d: &impl Device<Buffer = B>,
        bytes: &[u8],
        pool: Option<&Pool<B>>,
    ) -> Result<Span<B>> {
        let data = Payload::new(bytes, &[], 1)?;
        let (page, offset) = if let Some(pool) = pool {
            pool.reserve(d, &data)?
        } else {
            (allocate(d, &data, data.len)?, 0)
        };
        Ok(Span {
            page,
            offset: offset as u64,
            len: bytes.len() as u32,
        })
    }
    // Streamed indices need their own lifetime. Evicting a cut must not pin
    // its index buffer through the next cut's shared vertex reference.
    pub fn split(
        d: &impl Device<Buffer = B>,
        vertices: &[u8],
        indices: &[u8],
        pools: Option<&[Pool<B>; 2]>,
    ) -> Result<Self> {
        Ok(Self {
            vertex: Self::separate(d, vertices, pools.map(|p| &p[0]))?,
            index: Self::separate(d, indices, pools.map(|p| &p[1]))?,
        })
    }
    pub fn reindex(&self, d: &impl Device<Buffer = B>, indices: &[u8]) -> Result<Self> {
        Ok(Self {
            vertex: Span {
                page: Rc::clone(&self.vertex.page),
                offset: self.vertex.offset,
                len: self.vertex.len,
            },
            index: Self::separate(d, indices, None)?,
        })
    }

    // A deformed vertex stream starts at its own origin. Its indices always
    // reference the immutable index span, even for a shared LOD cut.
    pub fn addresses(&self, pose: Option<&B>, address: impl Fn(&B) -> u64) -> (u64, u64) {
        let vertex = pose.map_or_else(
            || address(&self.vertex.page.buffer) + self.vertex.offset,
            &address,
        );
        (vertex, address(&self.index.page.buffer) + self.index.offset)
    }
    pub fn view(&self, indices: bool) -> (&B, u64, u32) {
        if indices {
            self.index.view()
        } else {
            self.vertex.view()
        }
    }
    pub fn pages(&self) -> impl Iterator<Item = &Page<B>> {
        let first = &*self.vertex.page;
        let second = &*self.index.page;
        std::iter::once(first).chain((!std::ptr::eq(first, second)).then_some(second))
    }
    pub(in crate::native) fn account(&self, pool: &Rc<Budget>) {
        for page in self.pages() {
            page.reservation.account(pool, page.capacity as u64);
        }
    }
    pub(in crate::native) fn profile_bytes(
        &self,
        seen: &mut std::collections::BTreeSet<usize>,
    ) -> u64 {
        self.pages()
            .filter(|p| seen.insert(std::ptr::from_ref(*p) as usize))
            .map(|p| p.capacity as u64)
            .sum()
    }
}
