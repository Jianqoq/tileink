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
pub(in crate::native::scene3d::sampling) struct Library {
    items: HashMap<(*const Geometry, bool), Item>,
    budget: u64,
    time: u64,
}
impl Default for Library {
    fn default() -> Self {
        Self {
            items: HashMap::new(),
            budget: 256 << 20,
            time: 0,
        }
    }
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
    fn trim(&mut self) {
        let mut used = 0u64;
        self.items.retain(|_, item| {
            let live = item.geometry.strong_count() != 0;
            if live {
                used += item.bottom.bytes;
            }
            live
        });
        if used <= self.budget {
            return;
        }
        let mut order: Vec<_> = self.items.iter().map(|(&k, v)| (v.access, k)).collect();
        order.sort_unstable();
        for (_, k) in order {
            if used <= self.budget {
                break;
            }
            if let Some(v) = self.items.remove(&k) {
                used -= v.bottom.bytes;
            }
        }
    }
    pub(super) fn publish(&mut self, build: &Build, map: &Acceleration) {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        for (input, bottom) in build.meshes.iter().zip(&map.native.bottom) {
            let reused = input.previous.is_some() && input.compact.is_none();
            if reused || input.pose.is_some() || input.cached.is_some() {
                continue;
            }
            if let Some(lod) = &input.lod {
                lod.publish(input.clustered, &map.built, bottom);
                continue;
            }
            if bottom.bytes > self.budget {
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
        self.trim();
    }
}
impl SamplingDevice {
    /// Limit reusable static BLAS. Live scenes and in-flight frames retain
    /// independent references. Zero disables the shared library.
    pub fn set_geometry_cache_budget(&self, bytes: u64) {
        let mut lib = self.geometry.borrow_mut();
        lib.budget = bytes;
        lib.trim();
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
        d.geometry.borrow_mut().publish(&build, &map);
        view.stats = super::SceneStats::prepared(&map, &build, 0);
        view.map = map;
        view.patches.clear();
        view.refits = 0;
        view.turnover = 0;
        Ok(saved)
    }
}
