//! H39. Conservative visibility changes at refracted receivers.
use super::{Result, World, tree::Box3};
use glam::{Mat4, Vec3};
use rustc_hash::FxHashMap;
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(super) struct Casters {
    identity: Weak<()>,
    instances: FxHashMap<u64, Caster>,
}

#[derive(Clone, Copy, PartialEq)]
struct Caster {
    model: Mat4,
    bounds: [Vec3; 2],
    pose: u64,
}
impl Caster {
    fn world_bounds(self) -> Result<Box3> {
        let [low, high] = self.bounds;
        Box3 { low, high }.world(self.model)
    }
}
impl Casters {
    pub fn update(&self, world: World<'_>, continuous: bool) -> Result<Option<(Self, Vec<Box3>)>> {
        let scene = world.bound();
        let identity = Rc::downgrade(scene.identity());
        if self.identity.ptr_eq(&identity) {
            return Ok(None);
        }
        let mut instances = FxHashMap::default();
        let mut affected = Vec::new();
        for placed in scene.instances() {
            if placed.policy.mask == 0 {
                continue;
            }
            let mesh = &scene.meshes()[placed.slot];
            let (bounds, pose) = if let Some(pose) = &mesh.pose {
                let Some(bounds) = pose.bounds.get() else {
                    continue;
                };
                (bounds, pose.version)
            } else {
                (mesh.local_bounds, 0)
            };
            let caster = Caster {
                model: placed.model,
                bounds,
                pose,
            };
            instances.insert(placed.id, caster);
            if continuous
                && let Some(&old) = self.instances.get(&placed.id)
                && caster != old
            {
                affected.push(old.world_bounds()?.union(caster.world_bounds()?));
            }
        }
        Ok(Some((
            Self {
                identity,
                instances,
            },
            affected,
        )))
    }
}
