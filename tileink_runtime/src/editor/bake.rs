//! Single-bounce irradiance and local reflection captures. Jobs hold a shared
//! immutable model and extracted data. No worker accesses ECS or the GPU.
mod bvh;
use super::Studio;
use anyhow::{Result, ensure};
use bevy_tileink::{Instance, RenderFrame, asset::SharedModel, settings::Baked};
use bvh::{Bvh, Triangle};
use glam::{Vec3, Vec4};
use std::sync::Arc;
use tileink::scene3d::pbr::{Light, PROBE_TEXELS, Workflow};
const AXES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];
pub struct Bake {
    model: SharedModel,
    instances: Vec<Instance>,
    lights: Vec<Light>,
    variant: Option<usize>,
    revision: u64,
}
pub struct Capture {
    field: Arc<Baked>,
    revision: u64,
    model: SharedModel,
}
impl Studio {
    pub fn baked(&self) -> Option<&Arc<Baked>> {
        self.scene.world().resource::<RenderFrame>().baked.as_ref()
    }
    pub fn clear_bake(&mut self) {
        if self.baked().is_some() {
            self.edit(None, |s| {
                s.scene.app.world_mut().resource_mut::<RenderFrame>().baked = None
            });
            self.reset_history();
        }
    }
    pub fn prepare_bake(&mut self) -> Bake {
        self.scene.update();
        self.update_bounds(&self.world());
        let frame = self.scene.world().resource::<RenderFrame>();
        let cfg = self.settings;
        let mut lights = vec![Light::Directional {
            toward: Vec3::new(cfg.direction.sin(), 0.88, cfg.direction.cos()).normalize(),
            irradiance: Vec3::splat(cfg.intensity),
        }];
        let bounds = self
            .gpu
            .as_ref()
            .and_then(|g| g.bounds(frame))
            .unwrap_or(self.bounds);
        lights.extend(cfg.additional_lights(bounds, &self.lights, &frame.lights));
        Bake {
            model: self.model.clone(),
            instances: frame.instances.clone(),
            lights,
            variant: self.variant,
            revision: self.history.revision,
        }
    }
    pub fn commit_bake(&mut self, capture: Capture) -> Result<()> {
        ensure!(
            capture.revision == self.history.revision
                && std::ptr::eq(&*capture.model, &*self.model),
            "scene changed while baking"
        );
        self.edit(None, |s| {
            s.scene.app.world_mut().resource_mut::<RenderFrame>().baked = Some(capture.field)
        });
        self.reset_history();
        Ok(())
    }
}
impl Bake {
    fn geometry(&self) -> Result<Bvh> {
        let mut triangles = Vec::new();
        for instance in self.instances.iter().filter(|i| i.visible) {
            for primitive in
                &self.model.primitives[self.model.nodes[instance.source].primitives.clone()]
            {
                let mat = &self.model.materials[instance
                    .material
                    .unwrap_or_else(|| primitive.selected(self.variant))];
                if mat.blend
                    || mat.transmission > 0.
                    || mat.cutoff.is_some_and(|v| mat.color[3] < v)
                {
                    continue;
                }
                let color = Vec4::from_array(mat.color).truncate();
                let emission = if mat.workflow == Workflow::Unlit {
                    color
                } else {
                    Vec3::from(mat.emissive) * mat.emissive_strength
                };
                let diffuse = if mat.workflow == Workflow::Unlit {
                    Vec3::ZERO
                } else {
                    color * (1. - mat.metallic) / std::f32::consts::PI
                };
                ensure!(
                    triangles.len() + primitive.indices.len() / 3 <= 4_000_000,
                    "simplify the bake geometry or split the scene"
                );
                for face in primitive.indices.as_chunks::<3>().0 {
                    let at = |k: usize| {
                        instance
                            .world
                            .transform_point3(primitive.vertices[face[k] as usize].position.into())
                    };
                    let p = at(0);
                    let u = at(1) - p;
                    let v = at(2) - p;
                    if let Some(normal) = u.cross(v).try_normalize() {
                        triangles.push(Triangle {
                            p,
                            u,
                            v,
                            normal,
                            diffuse,
                            emission,
                        });
                    }
                }
            }
        }
        ensure!(!triangles.is_empty(), "no visible static surfaces to bake");
        Ok(Bvh::build(triangles))
    }
    pub fn integrate(self, side: u32) -> Result<Capture> {
        ensure!((2..=8).contains(&side), "choose 2 to 8 probes per axis");
        let bvh = self.geometry()?;
        let (lo, hi) = bvh.bounds();
        let span = (hi - lo).max_element().max(0.001);
        let min = lo - Vec3::splat(span * 0.1);
        let max = hi + Vec3::splat(span * 0.1);
        let rays = rays();
        let mut texels = Vec::with_capacity(PROBE_TEXELS * side.pow(3) as usize);
        for z in 0..side {
            for y in 0..side {
                for x in 0..side {
                    let p = min
                        + (max - min) * Vec3::new(x as f32, y as f32, z as f32) / (side - 1) as f32;
                    let mut incident = [Vec4::ZERO; 6];
                    let mut weights = [0.; 6];
                    for &(d, area) in &rays {
                        let ray = if let Some((surface, t)) = bvh.trace(p, d, f32::INFINITY, false)
                        {
                            let n = if surface.normal.dot(d) > 0. {
                                -surface.normal
                            } else {
                                surface.normal
                            };
                            let origin = p + d * t + n * (span * 0.00001);
                            let mut radiance = surface.emission;
                            for &light in &self.lights {
                                if let Some((l, range, power)) = sample(light, origin) {
                                    let cosine = l.dot(n);
                                    if cosine > 0. && bvh.trace(origin, l, range, true).is_none() {
                                        radiance += surface.diffuse * power * cosine;
                                    }
                                }
                            }
                            radiance.clamp(Vec3::ZERO, Vec3::splat(65504.)).extend(1.)
                        } else {
                            Vec4::ZERO
                        };
                        texels.push(ray.to_array());
                        for (i, axis) in AXES.iter().enumerate() {
                            let w = area * axis.dot(d).max(0.);
                            incident[i] += w * ray;
                            weights[i] += w;
                        }
                    }
                    for (c, w) in incident.into_iter().zip(weights) {
                        texels.push(
                            (c / w)
                                .clamp(Vec4::ZERO, Vec4::new(65504., 65504., 65504., 1.))
                                .to_array(),
                        );
                    }
                }
            }
        }
        let field = Arc::new(Baked {
            min: min.to_array(),
            max: max.to_array(),
            side,
            texels,
        });
        ensure!(
            field.view(Default::default()).valid(),
            "invalid probe radiance"
        );
        Ok(Capture {
            field,
            revision: self.revision,
            model: self.model,
        })
    }
}
fn rays() -> Vec<(Vec3, f32)> {
    let mut result = Vec::with_capacity(384);
    for axis in AXES {
        let up = if axis.y != 0. { Vec3::Z } else { Vec3::Y };
        for y in 0..8 {
            for x in 0..8 {
                let ray =
                    axis + axis.cross(up) * ((x as f32 - 3.5) / 4.) - up * ((y as f32 - 3.5) / 4.);
                let len = ray.length();
                result.push((ray / len, len.powi(-3)));
            }
        }
    }
    result
}
fn sample(light: Light, p: Vec3) -> Option<(Vec3, f32, Vec3)> {
    match light {
        Light::Directional { toward, irradiance } => {
            Some((toward.try_normalize()?, f32::INFINITY, irradiance))
        }
        Light::Point {
            position,
            intensity,
            range,
        }
        | Light::Spot {
            position,
            intensity,
            range,
            ..
        } => {
            let delta = position - p;
            let dist = delta.length();
            if dist >= range || dist <= 1e-6 {
                return None;
            }
            let l = delta / dist;
            let mut power =
                intensity * (1. - (dist / range).powi(4)).max(0.).powi(2) / dist.powi(2);
            if let Light::Spot {
                axis, inner, outer, ..
            } = light
            {
                let t = ((-l.dot(axis.try_normalize()?) - outer.cos())
                    / (inner.cos() - outer.cos()))
                .clamp(0., 1.);
                power *= t * t;
            }
            Some((l, dist, power))
        }
    }
}
