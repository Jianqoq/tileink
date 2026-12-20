//! Context-wide refinement budget. Allocate on first visibility. Distinct
//! instances share the same atlas. A weak LRU keeps a hidden mesh warm only
//! while the active camera has enough space for its own cut.
use super::{
    Cell, NativeContext, NativeTexture, Rc, RefCell, Result, Stream, WIDTH, Weak, invalid,
};
use rustc_hash::FxHashSet;
use std::collections::VecDeque;

pub(in crate::native) struct Pool {
    limit: Cell<usize>,
    recent: RefCell<VecDeque<Weak<Stream>>>,
}
impl Default for Pool {
    fn default() -> Self {
        Self {
            limit: Cell::new(usize::MAX),
            recent: RefCell::default(),
        }
    }
}

impl NativeContext {
    /// Limit live refinement atlas payload across all streamed meshes using
    /// this context, including clones. Applied when the next camera records.
    /// Root slots stay available at zero. Driver alignment, command leases,
    /// traversal tables and exact fallback passes are separate allocations.
    pub fn set_geometry_page_budget(&self, bytes: usize) {
        self.geometry_pool.limit.set(bytes);
    }
    /// Shared refinement budget in bytes. Initially 2048 MiB, also bounded by the geometry pool.
    #[must_use]
    pub fn geometry_page_budget(&self) -> usize {
        self.geometry_pool
            .limit
            .get()
            .min(usize::try_from(self.mega_geometry.geometry.limit()).unwrap_or(usize::MAX))
    }
}

impl Stream {
    pub(in crate::native::scene3d::pbr) fn atlas(
        &self,
    ) -> Result<std::cell::Ref<'_, NativeTexture>> {
        std::cell::Ref::filter_map(self.atlas.borrow(), Option::as_ref)
            .map_err(|_| invalid("streamed geometry has no active atlas"))
    }
    fn release(&self) {
        self.atlas.borrow_mut().take();
        self.store.reset(0);
    }
    fn allocate(&self, ctx: &NativeContext, count: usize) -> Result<()> {
        if self.atlas.borrow().is_none() {
            self.store.reset(count);
            let texture = ctx.create_texture_format(
                [WIDTH, self.store.texels() / WIDTH],
                1,
                false,
                crate::ShaderTextureFormat::Rgba32Float,
            )?;
            *self.atlas.borrow_mut() = Some(texture);
        }
        Ok(())
    }
}

impl Pool {
    pub(super) fn prepare<'a>(
        &self,
        ctx: &NativeContext,
        meshes: impl IntoIterator<Item = &'a Rc<Stream>>,
    ) -> Result<()> {
        let mut seen = FxHashSet::default();
        let mut active: Vec<_> = meshes
            .into_iter()
            .filter(|s| seen.insert(Rc::as_ptr(s)))
            .map(|s| (s, s.store.capacity()))
            .collect();
        // Give small meshes their full share first. Split any remaining
        // bytes among larger meshes, rounding down to whole pages.
        let free = ctx.mega_geometry.geometry.available();
        let mut remaining = self
            .limit
            .get()
            .min(usize::try_from(free).unwrap_or(usize::MAX));
        let mut left = active.len();
        active.sort_by_key(|(s, cap)| s.store.page_bytes() * cap);
        for (s, limit) in &mut active {
            let bytes = s.store.page_bytes();
            *limit = (*limit).min(remaining / left / bytes);
            remaining -= *limit * bytes;
            left -= 1;
            if s.store.child_slots() != *limit {
                s.release();
            }
        }
        // Free superseded atlases before allocating replacements. Queue
        // receipts can still own previous-frame textures until their fences.
        let mut recent = self.recent.borrow_mut();
        let mut idle = 0usize;
        recent.retain(|weak| {
            let Some(s) = weak.upgrade() else {
                return false;
            };
            if seen.contains(&Rc::as_ptr(&s)) {
                return false;
            }
            idle += s.store.child_slots() * s.store.page_bytes();
            true
        });
        while idle > remaining {
            let Some(entry) = recent.pop_front() else {
                break;
            };
            if let Some(s) = entry.upgrade() {
                idle -= s.store.child_slots() * s.store.page_bytes();
                s.release();
            }
        }
        // Register every entry first so a failed allocation cannot strand
        // another visible mesh outside accounting on the retry.
        recent.extend(active.iter().map(|(s, _)| Rc::downgrade(s)));
        for (s, count) in active {
            s.allocate(ctx, count)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::grid;
    use super::super::{Attributes, Mesh, Recording, WIDTH};

    #[test]
    fn shared_budget_is_lazy_fair_and_evicts_hidden_atlases() -> Recording<()> {
        let ctx = crate::scene3d::lifetime_tests::context()?;
        let (v, i) = grid(128);
        let make = || {
            Mesh::streamed(
                &ctx,
                &v,
                &i,
                &vec![Attributes::default(); v.len()],
                32 << 20,
            )
        };
        let one = make()?;
        let two = make()?;
        let (a, b) = (one.stream().unwrap(), two.stream().unwrap());
        assert!(a.atlas().is_err());
        let page = a.store.page_bytes();
        assert!(page >= WIDTH as usize * 16);
        assert!(a.store.capacity() >= 2);
        ctx.set_geometry_page_budget(2 * page);
        let clone = ctx.clone();
        clone.geometry_pool.prepare(&clone, [a, a, b])?;
        assert_eq!(a.store.child_slots(), 1);
        assert_eq!(b.store.child_slots(), 1);
        assert!(a.atlas().is_ok() && b.atlas().is_ok());
        ctx.geometry_pool.prepare(&ctx, [b])?;
        assert!(a.atlas().is_err());
        assert_eq!(b.store.child_slots(), 2);
        // The next frame must reconstruct the missing roots, even when
        // the caller changes the child budget to zero through a clone.
        clone.set_geometry_page_budget(0);
        ctx.geometry_pool.prepare(&ctx, [a, b])?;
        for s in [a, b] {
            assert!(s.atlas().is_ok());
            assert_eq!(s.store.child_slots(), 0);
            assert!(!s.store.needs_feedback());
        }
        ctx.check_validation()?;
        Ok(())
    }
}
