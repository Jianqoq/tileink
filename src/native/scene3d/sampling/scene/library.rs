//! Share submitted static BLAS between query caches on one sampling device.
//! Weak geometry keys avoid both dangling address matches and pinning pages.
use super::{QueryCache, Result, SamplingDevice, graphics, invalid};
use crate::native::runtime::ray::{Acceleration, Bottom, Build};
use std::{
    cell::Cell,
    collections::HashMap,
    rc::{Rc, Weak},
};
type Geometry = graphics::Geometry;
struct Item {
    geometry: Weak<Geometry>,
    ready: Rc<Cell<bool>>,
    bottom: Rc<Bottom>,
    access: u64,
}
#[derive(Default)]
pub(in crate::native::scene3d::sampling) struct Library {
    items: HashMap<(*const Geometry, bool), Item>,
    // Existing explicit cache limits apply across all static entries.
    // Otherwise each resource class uses its own residency target.
    budget: Option<u64>,
    time: u64,
}
impl Library {
    pub(super) fn get(
        &mut self,
        mesh: &super::super::super::Mesh,
        g: &Rc<Geometry>,
        clustered: bool,
    ) -> Option<Rc<Bottom>> {
        #[cfg(feature = "metal")]
        let _ = mesh;
        #[cfg(any(feature = "vulkan", feature = "dx12"))]
        if let Some(lod) = &mesh.lod {
            return lod.cached(clustered);
        }
        let item = self.items.get_mut(&(Rc::as_ptr(g), clustered))?;
        self.time = self.time.wrapping_add(1);
        item.access = self.time;
        item.ready.get().then(|| Rc::clone(&item.bottom))
    }
    fn trim(&mut self, context: &crate::NativeContext) {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let pressure = || context.mega_geometry.clas.over();
        #[cfg(feature = "metal")]
        let pressure = || {
            let _ = context;
            false
        };
        let budget = self.budget.unwrap_or(256 << 20);
        let combined = self.budget.is_some();
        let mut used = 0u64;
        self.items.retain(|&(_, clustered), item| {
            let live = item.geometry.strong_count() != 0;
            if live && (combined || !clustered) {
                used += item.bottom.bytes;
            }
            live
        });
        if used <= budget && !pressure() {
            return;
        }
        let mut order: Vec<_> = self.items.iter().map(|(&k, v)| (v.access, k)).collect();
        order.sort_unstable();
        for (_, k) in order {
            if used <= budget && !pressure() {
                break;
            }
            let charged = combined || !k.1;
            if (k.1 && pressure()) || (charged && used > budget) {
                let removed = self.items.remove(&k);
                if charged && let Some(item) = removed {
                    used -= item.bottom.bytes;
                }
            }
        }
    }
    pub(super) fn publish(
        &mut self,
        build: &Build,
        map: &Acceleration,
        context: &crate::NativeContext,
    ) {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        for (mesh, (input, bottom)) in build.meshes.iter().zip(&map.native.bottom).enumerate() {
            let reused = input.previous.is_some() && input.compact.is_none();
            // The detached library has no material key. A BLAS with
            // embedded transparency can only be reused by a matching view.
            if reused
                || input.pose.is_some()
                || input.cutout.is_some()
                || input.cached.is_some()
                || map.owns_mesh(mesh)
            {
                continue;
            }
            if input.clustered && input.clas_pool.limit() == 0 {
                continue;
            }
            if let Some(lod) = &input.lod {
                lod.publish(input.clustered, &map.built, bottom);
                continue;
            }
            if bottom.bytes
                > self.budget.unwrap_or_else(|| {
                    if input.clustered {
                        input.clas_pool.limit()
                    } else {
                        256 << 20
                    }
                })
            {
                continue;
            }
            self.time = self.time.wrapping_add(1);
            self.items.insert(
                (Rc::as_ptr(&input.geometry), input.clustered),
                Item {
                    geometry: Rc::downgrade(&input.geometry),
                    bottom: Rc::clone(bottom),
                    access: self.time,
                    ready: Rc::clone(&map.built),
                },
            );
        }
        self.trim(context);
    }
}
impl SamplingDevice {
    /// Limit reusable static BLAS, including clusters. Zero disables the
    /// shared library. The CLAS pool remains an independent upper target.
    /// Live scenes and in-flight frames retain independent references.
    pub fn set_geometry_cache_budget(&self, bytes: u64) {
        let mut lib = self.geometry.borrow_mut();
        lib.budget = Some(bytes);
        lib.trim(&self.context);
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl super::QueryView {
    // During a regular animated TLAS update, also replace singleton static
    // BLAS using the completed size report. No wait, second TLAS build or
    // scan of the placement table. Never relocate a shared static mesh here:
    // a single change of address could fan out to millions of writes.
    pub(super) fn pack_static_rows(&self, device: &SamplingDevice, build: &mut Build) -> bool {
        if self.motion.is_some() {
            return false;
        }
        let bottoms = &self.map.native.bottom;
        if !self
            .static_rows
            .iter()
            .any(|&(slot, _)| bottoms[slot].compact_size.get().is_some())
        {
            return false;
        }
        // Both the old structure and the destination must fit until the
        // copy fence retires. A missing budget is not permission to grow.
        let mut available = device
            .context
            .memory_usage()
            .map_or(0, |m| m.budget_bytes.saturating_sub(m.used_bytes));
        for &(slot, row) in &self.static_rows {
            let b = &bottoms[slot];
            let Some(n) = b
                .compact_size
                .get()
                .filter(|&n| n > 0 && n < b.bytes && n <= available)
            else {
                continue;
            };
            let key = self.keys[row];
            if key.slot == slot && self.references[slot] == 1 {
                build.meshes[slot].compact = Some(n);
                build.instances.push(key.placement(row));
                available -= n;
            }
        }
        build.instances.sort_unstable_by_key(|p| p.index);
        true
    }
}
impl QueryCache {
    /// Schedule compact copies on the next query, using retired GPU size
    /// reports only. Returns the logical reduction in BLAS bytes. No wait.
    /// # Errors
    /// Propagates allocation or device errors without replacing the current view.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn compact_static(&mut self) -> Result<u64> {
        let Some(view) = self.view.as_mut().filter(|v| v.map.built.get()) else {
            return Ok(0);
        };
        if view.motion.is_some() {
            return Err(invalid("compact before GPU animation"));
        }
        let mut meshes = view.inputs.clone();
        let mut saved = 0;
        for (m, b) in meshes.iter_mut().zip(&view.map.native.bottom) {
            if let Some(n) = b.compact_size.get().filter(|&n| n > 0 && n < b.bytes) {
                saved += b.bytes - n;
                m.compact = Some(n);
            }
        }
        if saved == 0 {
            return Ok(0);
        }
        let mut instances: Vec<_> = view
            .keys
            .iter()
            .enumerate()
            .filter(|(_, k)| meshes[k.slot].compact.is_some())
            .map(|(index, k)| k.placement(index))
            .collect();
        if meshes[view.keys[0].slot].compact.is_some() {
            instances.extend(super::slots::padding(&view.keys, view.capacity()));
        }
        let mut build = Build {
            #[cfg(feature = "dx12")]
            organization: None,
            groups: None,
            resident: false,
            rebuild_meshes: false,
            partition: None,
            reuse: Some(view.map.clone()),
            meshes,
            instances,
            count: view.capacity(),
            refit: false,
        };
        build.inherit_partitions();
        let d = &self.device;
        let map = d
            .context
            .adapter
            .acceleration(&build)
            .map_err(|e| invalid(&e.to_string()))?;
        d.geometry.borrow_mut().publish(&build, &map, &d.context);
        view.stats = super::SceneStats::prepared(&map, &build, 0);
        view.map = map;
        view.pending = super::update::Pending::None;
        view.refits = 0;
        view.turnover = 0;
        Ok(saved)
    }
}
