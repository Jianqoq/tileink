//! Allocate a bounded set of local mesh-light connections. Geometry, masking,
//! emission textures and visibility are all evaluated by the normal light
//! sampler. Bounds only decide how to divide work with the regular estimator.
//! See docs/native/research-credits.md D29, D32–34.
use super::super::{GpuLights, TraceScene, light::LightSet};
use crate::native::scene3d::EMITTER_BLOCK_TRIANGLES;
use glam::{Mat4, Vec3};
use std::rc::{Rc, Weak};

// Keep the table small even when every object has an emissive material.
// At any point at most OVERLAP volumes in each table contribute.
const TABLE_LIMIT: usize = 16;
const SECONDARY_LIMIT: usize = 16;
pub(in crate::native::scene3d) const STRATA_SIZE: [u32; 2] = [8, 8 * TABLE_LIMIT as u32];
const OVERLAP: usize = 4;
pub(super) const SAMPLES: u32 = 8;

#[derive(Clone, Copy)]
struct Candidate {
    key: [u32; 4],
    center: Vec3,
    radius: f32,
}

impl Candidate {
    fn projected_area(model: Mat4, span: Vec3) -> f32 {
        let x = model.x_axis.truncate() * span.x;
        let y = model.y_axis.truncate() * span.y;
        let z = model.z_axis.truncate() * span.z;
        x.cross(y).length() + y.cross(z).length() + z.cross(x).length()
    }

    fn new(key: [u32; 4], bounds: [Vec3; 2], model: Mat4, contrast: f32) -> Option<Self> {
        let [lo, hi] = bounds;
        let center = model.transform_point3((hi + lo) * 0.5);
        // Sum of projected face bounds, invariant under rigid rotation.
        // Give a source a local budget where the bound on its irradiance
        // is significant relative to the sky. Cap reach in a dark world.
        let area = Self::projected_area(model, hi - lo);
        let radius = (area * contrast.min(4096.) * (8. / std::f32::consts::PI)).sqrt();
        (radius.is_normal() && center.is_finite()).then_some(Self {
            key,
            center,
            radius,
        })
    }
}

fn select(mut candidates: Vec<Candidate>, limit: usize) -> Vec<[u32; 4]> {
    candidates.sort_by(|a, b| b.radius.total_cmp(&a.radius));
    let mut selected: Vec<Candidate> = Vec::new();
    for c in candidates {
        // In any overlapping set the last admitted sphere intersects
        // every earlier member. The test is conservative for disjoint
        // intersections. Skipped lights retain their full ordinary path.
        if selected
            .iter()
            .filter(|p| p.center.distance_squared(c.center) < (p.radius + c.radius).powi(2))
            .count()
            >= OVERLAP
        {
            continue;
        }
        selected.push(c);
        if selected.len() == limit {
            break;
        }
    }
    let mut rows = Vec::with_capacity(2 * selected.len());
    for c in selected {
        rows.push(
            c.center
                .extend(c.radius.recip().powi(2))
                .to_array()
                .map(f32::to_bits),
        );
        rows.push(c.key);
    }
    rows
}

#[derive(Default)]
pub(super) struct LocalEmitters {
    source: Weak<LightSet>,
    rows: Vec<[u32; 4]>,
    primary_count: u32,
}
impl LocalEmitters {
    pub fn prepare(
        &mut self,
        scene: &dyn TraceScene,
        lights: &GpuLights,
        set: &Rc<LightSet>,
    ) -> (&[[u32; 4]], u32) {
        if set.keys.meshes.is_empty() || scene.has_gpu_transforms() {
            return (&[], 0);
        }
        let source = Rc::downgrade(set);
        if !source.ptr_eq(&self.source) {
            let background = lights
                .extra
                .environment
                .as_ref()
                .filter(|s| s.active)
                .map_or(0., |s| s.mean);
            let active = lights.extra.meshes.iter().filter(|m| m.emission != [0.; 3]);
            let sources: std::collections::HashMap<_, _> = set
                .keys
                .meshes
                .iter()
                .zip(active)
                .map(|((id, keys), light)| {
                    debug_assert_eq!(*id, light.instance);
                    (*id, (keys, light))
                })
                .collect();
            let mut candidates = Vec::new();
            let mut secondary = Vec::new();
            for (slot, item) in scene.instances().iter().enumerate() {
                let Some(&(keys, light)) = sources.get(&item.id) else {
                    continue;
                };
                let mesh = &scene.meshes()[item.slot];
                if keys.is_empty() {
                    continue;
                }
                let contrast =
                    Vec3::from(light.emission).max_element() / background.max(f32::MIN_POSITIVE);
                let group = [
                    slot as u32,
                    keys.start,
                    keys.end - keys.start,
                    4 + u32::from(light.two_sided),
                ];
                if keys.len() > 1024 {
                    // A material mesh can contain disjoint fixtures. Offer a block
                    // if its footprint is below an equal division of the whole
                    // mesh. The original light table and primitive IDs stay intact.
                    if mesh.pose.is_none()
                        && !mesh.clustered
                        && let Some(bounds) = &mesh.emitter_bounds
                    {
                        let [lo, hi] = mesh.local_bounds;
                        let area =
                            Candidate::projected_area(item.model, hi - lo) / bounds.len() as f32;
                        for (i, &[lo, hi]) in bounds.iter().enumerate() {
                            if Candidate::projected_area(item.model, hi - lo) > area {
                                continue;
                            }
                            let begin = i * EMITTER_BLOCK_TRIANGLES;
                            let count =
                                EMITTER_BLOCK_TRIANGLES.min(keys.len().saturating_sub(begin));
                            if count == 0 {
                                break;
                            }
                            let key = [group[0], keys.start + begin as u32, count as u32, group[3]];
                            if let Some(candidate) =
                                Candidate::new(key, [lo, hi], item.model, contrast)
                            {
                                secondary.push(candidate);
                            }
                        }
                    }
                    continue;
                }
                // Quadrature is reserved for sources bright enough to match the
                // sky even when their projected area is below one of its slots.
                if contrast < (8 * SAMPLES) as f32 {
                    continue;
                }
                let bounds = match &mesh.pose {
                    Some(pose) => {
                        let Some(bounds) = pose.bounds.get() else {
                            continue;
                        };
                        bounds
                    }
                    None => mesh.local_bounds,
                };
                if let Some(c) = Candidate::new(group, bounds, item.model, contrast) {
                    candidates.push(c);
                }
            }
            self.rows = select(candidates, TABLE_LIMIT);
            self.primary_count = (self.rows.len() / 2) as u32;
            self.rows.extend(select(secondary, SECONDARY_LIMIT));
            self.source = source;
        }
        (&self.rows, self.primary_count)
    }
}
