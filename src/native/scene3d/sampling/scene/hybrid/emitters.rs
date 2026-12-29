//! Allocate a bounded set of local mesh-light connections. Geometry, masking,
//! emission textures and visibility are all evaluated by the normal light
//! sampler. Bounds only decide how to divide work with the regular estimator.
//! See docs/native/research-credits.md D29, D32–34.
use super::super::{GpuLights, TraceScene, light::LightSet};
use glam::{Mat4, Vec3};
use std::rc::{Rc, Weak};

// Keep the table small even when every object has an emissive material.
// At any point at most OVERLAP volumes contribute, regardless of scene size.
const TABLE_LIMIT: usize = 16;
pub(super) const STRATA_SIZE: [u32; 2] = [8, 8 * TABLE_LIMIT as u32];
const OVERLAP: usize = 4;
pub(super) const SAMPLES: u32 = 8;

#[derive(Clone, Copy)]
struct Candidate {
    key: [u32; 4],
    center: Vec3,
    radius: f32,
}

impl Candidate {
    fn new(
        key: [u32; 4],
        bounds: [Vec3; 2],
        model: Mat4,
        radiance: f32,
        background: f32,
    ) -> Option<Self> {
        // The quadrature table has 8*SAMPLES slots. A source this bright
        // can match the sky even when its projected area is smaller
        // than one slot. This is an allocation heuristic, never a clamp
        // on light energy. Scale both lights and sky without changing it.
        let contrast = radiance / background.max(f32::MIN_POSITIVE);
        if contrast < (8 * SAMPLES) as f32 || radiance <= 0. {
            return None;
        }
        let [lo, hi] = bounds;
        let center = model.transform_point3((hi + lo) * 0.5);
        let span = hi - lo;
        let x = model.x_axis.truncate() * span.x;
        let y = model.y_axis.truncate() * span.y;
        let z = model.z_axis.truncate() * span.z;
        // Sum of projected face bounds, invariant under rigid rotation.
        // Give a source a local budget where the bound on its irradiance
        // is significant relative to the sky. Cap reach in a dark world.
        let area = x.cross(y).length() + y.cross(z).length() + z.cross(x).length();
        let radius = (area * contrast.min(4096.) * (8. / std::f32::consts::PI)).sqrt();
        (radius.is_normal() && center.is_finite()).then_some(Self {
            key,
            center,
            radius,
        })
    }
}

fn select(mut candidates: Vec<Candidate>) -> Vec<[u32; 4]> {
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
        if selected.len() == TABLE_LIMIT {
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
}
impl LocalEmitters {
    pub fn prepare(
        &mut self,
        scene: &dyn TraceScene,
        lights: &GpuLights,
        set: &Rc<LightSet>,
    ) -> &[[u32; 4]] {
        if set.keys.meshes.is_empty() || scene.has_gpu_transforms() {
            return &[];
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
            for (slot, item) in scene.instances().iter().enumerate() {
                let Some(&(keys, light)) = sources.get(&item.id) else {
                    continue;
                };
                let mesh = &scene.meshes()[item.slot];
                // One 64-lane group processes up to 16 triangles per lane.
                // Larger meshes retain the ordinary reservoir estimator.
                if keys.is_empty() || keys.len() > 1024 {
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
                let key = [
                    slot as u32,
                    keys.start,
                    keys.end - keys.start,
                    4 + u32::from(light.two_sided),
                ];
                if let Some(c) = Candidate::new(
                    key,
                    bounds,
                    item.model,
                    Vec3::from(light.emission).max_element(),
                    background,
                ) {
                    candidates.push(c);
                }
            }
            self.rows = select(candidates);
            self.source = source;
        }
        &self.rows
    }
}
