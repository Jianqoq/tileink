//! Mesh emitters reference the same physical geometry as primary visibility.
//! Upload one range per mesh, never a second CPU copy of its triangles.
use super::super::{program::indexed_kernel, resident};
use super::{
    GpuLights, QueryView, Result,
    environment::PATCH_COUNT,
    invalid,
    light::LightSet,
    light_distribution::{ADDRESS, BLOCK},
};
use crate::{NativeShaderBatch, NativeTexture};
use std::{
    cell::{OnceCell, RefCell},
    rc::{Rc, Weak},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshLight {
    /// Stable engine ID, not the physical TLAS slot.
    pub instance: u64,
    /// Constant linear radiance on the mesh.
    pub emission: [f32; 3],
    pub two_sided: bool,
}

// A BSDF hit provides the TLAS slot and a validated primitive index. Index
// 64 slots per row, then rank the bit in its 32-slot half to retrieve the
// emitter range. Non-emitting objects need at most one load, even when the
// same mesh is instanced as many different lights.
fn mesh_hit_index(ranges: &[[u32; 4]]) -> Vec<[u32; 4]> {
    let mut sources: Vec<_> = ranges
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| pair[0])
        .collect();
    sources.sort_unstable_by_key(|r| r[2]);
    let Some(last) = sources.last() else {
        return Vec::new();
    };
    let pages = last[2] as usize / 64 + 1;
    let mut rows = vec![[0; 4]; pages + sources.len()];
    for (index, [first, end, slot, _]) in sources.into_iter().enumerate() {
        let page = &mut rows[slot as usize / 64];
        let half = (slot as usize / 32) & 1;
        if page[half] == 0 {
            page[2 + half] = (pages + index) as u32;
        }
        page[half] |= 1 << (slot & 31);
        rows[pages + index] = [first, end - first, 0, 0];
    }
    rows
}

impl LightSet {
    /// The single-RayGen path can put one exact range in its existing view constants.
    pub(super) fn inline_mesh_hit_index(&self) -> Option<[u32; 2]> {
        inline_mesh_hit_index(&self.mesh_ranges, self.mesh_pages as usize)
    }
}

fn inline_mesh_hit_index(rows: &[[u32; 4]], pages: usize) -> Option<[u32; 2]> {
    if pages == 0 || rows.len() != pages + 1 {
        return None;
    }
    let [first, count, ..] = rows[pages];
    let first = u16::try_from(first).ok()?;
    let count = u16::try_from(count).ok()?;
    // The directory ends at the page containing the highest occupied slot.
    let page = rows[pages - 1];
    let bit = if page[0] != 0 {
        page[0].trailing_zeros()
    } else {
        32 + page[1].trailing_zeros()
    };
    let slot = u32::try_from(64 * (pages - 1)).ok()?.checked_add(bit)?;
    (slot < (1 << 31)).then(|| {
        [
            u32::from(first) | (u32::from(count) << 16),
            (1 << 31) | slot,
        ]
    })
}

// The cache key, grid and history belong to a specific light set. Only
// the emitter and distribution allocations survive an edit of equal size.
struct Storage {
    count: u32,
    data: NativeTexture,
    distribution: Option<NativeTexture>,
}

fn reclaim((_, set): (Weak<()>, Rc<LightSet>)) -> Option<Storage> {
    // Never overwrite a set still held by another consumer. A successful
    // unwrap also expires any weak history keys before we record the writes.
    let set = Rc::try_unwrap(set).ok()?;
    Some(Storage {
        count: set.active,
        data: set.data,
        distribution: set.distribution.into_inner(),
    })
}

#[derive(Default)]
pub(super) struct Sources {
    pub(super) meshes: Vec<MeshLight>,
    mapped: bool,
    map_revision: RefCell<Weak<()>>,
    spare: RefCell<Option<Storage>>,
    pub environment: Option<super::GpuEnvironment>,
    pub(super) prepared: RefCell<Option<(Weak<()>, Rc<LightSet>)>>,
}
impl Sources {
    pub fn invalidate(&mut self) {
        self.prepared.get_mut().take();
        self.spare.get_mut().take();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LightPreparation {
    Standard,
    Feedback,
    Hybrid,
}

impl GpuLights {
    // Use one eligibility rule for Path and Hybrid. A camera-only mesh
    // cannot illuminate the rest of the world via explicit sampling.
    pub(in crate::native::scene3d) fn sync_material_lights(
        &mut self,
        scene: &crate::scene3d::pbr::Scene<'_>,
        mesh: &mut Vec<MeshLight>,
    ) -> Result<()> {
        use crate::scene3d::pbr;
        mesh.clear();
        let mut mapped = false;
        for item in scene.instances {
            let m = scene
                .materials
                .get(item.material)
                .ok_or_else(|| invalid("missing ray material"))?;
            if m.ray_visibility != pbr::RayVisibility::CameraOnly
                && m.emissive_strength > 0.
                && m.emissive != [0.; 3]
            {
                mapped |= m.maps[pbr::Slot::Emissive as usize].is_some();
                mesh.push(MeshLight {
                    instance: item.motion_id,
                    emission: m.emissive.map(|c| c * m.emissive_strength),
                    two_sided: m.double_sided && !m.front_emission_only,
                });
            }
        }
        self.set_material_lights(mesh, mapped)
    }
    /// Append one logical source per mesh in slice order. Subtriangles
    /// share that public ID, but are distinct samples inside the light distribution.
    /// # Errors
    /// Invalid radiance or duplicate instance.
    pub fn set_mesh_lights(&mut self, meshes: &[MeshLight]) -> Result<()> {
        self.set_material_lights(meshes, false)
    }

    pub(in crate::native::scene3d) fn set_material_lights(
        &mut self,
        meshes: &[MeshLight],
        mapped: bool,
    ) -> Result<()> {
        if meshes == self.extra.meshes && mapped == self.extra.mapped {
            return Ok(());
        }
        let mut ids = std::collections::HashSet::new();
        for m in meshes {
            if !ids.insert(m.instance) || m.emission.iter().any(|v| !v.is_finite() || *v < 0.) {
                return Err(invalid("invalid mesh light"));
            }
        }
        self.extra.mapped = mapped;
        self.extra.meshes.clear();
        self.extra.meshes.extend_from_slice(meshes);
        self.release_analytic_cache();
        if meshes.iter().all(|m| m.emission == [0.; 3]) {
            self.extra.invalidate();
        } else if let Some(previous) = self.extra.prepared.get_mut().take() {
            *self.extra.spare.get_mut() = reclaim(previous);
        }
        Ok(())
    }

    pub(super) fn resolve(&self, scene: &QueryView) -> Result<Rc<LightSet>> {
        self.resolve_material(scene, None, LightPreparation::Standard)
    }

    pub(super) fn resolve_material(
        &self,
        scene: &dyn super::TraceScene,
        palette: Option<&super::material::Evaluation>,
        preparation: LightPreparation,
    ) -> Result<Rc<LightSet>> {
        let palette = palette.filter(|_| self.extra.mapped);
        let revision = palette.map_or_else(Weak::new, |m| Rc::downgrade(&m.revision));
        let env = self.extra.environment.as_ref();
        if self.extra.meshes.is_empty() && env.is_none() {
            return Ok(Rc::clone(&self.base));
        }
        let identity = Rc::downgrade(scene.identity());
        // Public one-light queries and reference integration use the exact
        // latlong CDF. Only the path sampler learns individual sky regions.
        let partition = preparation == LightPreparation::Feedback
            && env.is_some_and(super::GpuEnvironment::can_partition);
        let refine_mesh_power = preparation == LightPreparation::Hybrid && palette.is_some();
        let fits =
            |first: u32| partition && first != 0 && first + PATCH_COUNT <= (BLOCK * BLOCK) as u32;
        if let Some((old, set)) = self.extra.prepared.borrow().as_ref()
            && (self.extra.meshes.is_empty() || old.ptr_eq(&identity))
            && self.extra.map_revision.borrow().ptr_eq(&revision)
            && set.refined_mesh_power == refine_mesh_power
            && set.sky_patches
                == fits(
                    set.active
                        - if set.sky_patches {
                            PATCH_COUNT
                        } else {
                            u32::from(env.is_some())
                        },
                )
        {
            return Ok(Rc::clone(set));
        }
        let mut ranges = Vec::new();
        let mut count = self.base.active;
        let mut keys = super::light::EmitterKeys {
            analytic: count,
            meshes: Vec::with_capacity(self.extra.meshes.len()),
        };
        let slots: std::collections::HashMap<_, _> = if self.extra.meshes.is_empty() {
            std::collections::HashMap::new()
        } else {
            scene
                .instances()
                .iter()
                .enumerate()
                .map(|(i, k)| (k.id, (i, k.slot)))
                .collect()
        };
        for (i, m) in self.extra.meshes.iter().enumerate() {
            if m.emission == [0.; 3] {
                continue;
            }
            let &(slot, mesh) = slots
                .get(&m.instance)
                .ok_or_else(|| invalid("emissive instance missing in query view"))?;
            let first = count;
            count += scene.meshes()[mesh].indices / 3;
            if count as usize > BLOCK * BLOCK {
                return Err(invalid("mesh light distribution capacity exceeded"));
            }
            keys.meshes.push((m.instance, first..count));
            ranges.push([
                first,
                count,
                slot as u32,
                (self.source.len() + i + 1) as u32,
            ]);
            let [r, g, b] = m.emission.map(f32::to_bits);
            ranges.push([r, g, b, u32::from(m.two_sided)]);
        }
        let patches = env
            .filter(|_| fits(count))
            .map(super::GpuEnvironment::patches)
            .transpose()?;
        count += if patches.is_some() {
            PATCH_COUNT
        } else {
            u32::from(env.is_some())
        };
        if count as usize > BLOCK * BLOCK {
            return Err(invalid("no slot for environment"));
        }
        if ranges.is_empty() && env.is_none() {
            return Ok(Rc::clone(&self.base));
        }
        let device = &self.base.device;
        let extent = [count.min(BLOCK as u32), count.div_ceil(BLOCK as u32)];
        // A changed pose or emission must rebuild all world-space
        // emitters, even if they fit in the same storage.
        let old = self
            .extra
            .prepared
            .borrow_mut()
            .take()
            .and_then(reclaim)
            .or_else(|| self.extra.spare.take())
            .filter(|set| set.count == count);
        let (output, old_distribution) = if let Some(set) = old {
            (set.data, set.distribution)
        } else {
            (resident::texture(device, [extent[0], extent[1] * 5])?, None)
        };
        let mut cfg = resident::params(extent);
        cfg[0][2] = count;
        cfg[0][3] = self.base.active;
        cfg[1][0] = (ranges.len() / 2) as u32;
        if let Some(sky) = env {
            cfg[1][2] = sky.mean.to_bits();
            cfg[1][1] = (self.source.len() + self.extra.meshes.len() + 1) as u32;
        }
        let mesh_ranges = mesh_hit_index(&ranges);
        if ranges.is_empty() {
            ranges.push([0; 4]);
        }
        let mut inputs = vec!["emitters", "raw_data"];
        if patches.is_some() {
            inputs.push("sky_cells");
            cfg[1][3] = PATCH_COUNT;
        }
        let mut layout = scene.descriptors();
        let maps = if let Some(m) = palette {
            layout.pages = m.pages_count();
            concat!(
                "\n#define TI_PATH_SURFACE 1\n#define TI_BUILD_MAPS 1\n",
                include_str!("../../../../shaders/sampling/scene/maps.hlsli"),
                include_str!("../../../../shaders/surface.hlsli"),
                "\n",
                include_str!("../../../../shaders/sampling/scene/emitter_map.hlsli")
            )
        } else {
            ""
        };
        layout.append_inputs(&mut inputs, palette.is_some());
        let emission = palette
            .and_then(|m| m.program.as_ref())
            .and_then(|p| p.source.emission);
        let extra = format!(
            "#define TI_REFINE_MESH_POWER {}\n#define TI_SKY_QUADS {}\n{}\n{ADDRESS}\n{}{}{}\n{maps}",
            u32::from(refine_mesh_power),
            u32::from(patches.is_some()),
            super::QUERY,
            if palette.is_some_and(|p| p.point_color) {
                "#define TI_POINT_COLOR 1\n"
            } else {
                ""
            },
            if emission.is_some() {
                "#define TI_POINT_EMISSION 1\n"
            } else {
                ""
            },
            emission.unwrap_or_default()
        );
        let kernel = indexed_kernel(
            extent,
            &inputs,
            &resident::prelude(&extra),
            "",
            include_str!("../../../../shaders/sampling/scene/mesh_light.hlsli"),
            layout,
        )?;
        let mut b = NativeShaderBatch::new(&device.context);
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            b.import_texture(&self.base.data)?,
            b.buffer(bytemuck::cast_slice(&ranges).to_vec())?,
        ];
        if let Some(atlas) = patches {
            args.push(b.import_texture(atlas)?);
        }
        args.extend(scene.bind(&mut b)?);
        if let Some(m) = palette {
            m.append(&mut b, &mut args)?;
        }
        args.push(b.overwrite_texture(&output)?);
        b.record(&kernel, &args)?;

        let set = LightSet {
            keys: Rc::new(keys),
            sky_patches: patches.is_some(),
            refined_mesh_power: refine_mesh_power,
            mesh_pages: mesh_ranges.len() as u32 - cfg[1][0],
            mesh_ranges,
            device: device.clone(),
            data: output,
            active: count,
            distribution: OnceCell::new(),
            grid: std::cell::RefCell::default(),
            builds: std::cell::Cell::default(),
        };
        if let Some(distribution) = old_distribution {
            super::light_distribution::record(&set, &mut b, &distribution, &[])?;
            set.distribution.get_or_init(|| distribution);
        }
        let _job = b.submit()?;
        let set = Rc::new(set);
        self.extra.map_revision.replace(revision);
        self.extra
            .prepared
            .replace(Some((identity, Rc::clone(&set))));
        Ok(set)
    }
}

#[test]
fn edited_meshes_reuse_storage_but_never_history_or_stale_power() -> Result<()> {
    use super::{QueryCache, QueryFlags};
    use crate::scene3d::{LodChain, Mesh, Msaa, Vertex, lifetime_tests, pbr};
    use glam::Mat4;
    let ctx = lifetime_tests::context()?;
    let device = super::SamplingDevice::new(&ctx);
    if !device.supports_ray_queries() {
        return Ok(());
    }
    let vertices = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let mesh = Mesh::new(&ctx, &vertices, &[0, 1, 2])?;
    let chain = LodChain::new(&mesh);
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let instances = || {
        [0, 1].map(|motion_id| pbr::Instance {
            geometry: &chain,
            motion_id,
            material: 0,
            model: Mat4::IDENTITY,
        })
    };
    let mut scene = pbr::Scene {
        instances: &instances(),
        materials: &[pbr::Material::default()],
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&device);
    let mut lights = GpuLights::new(&device, &[])?;
    let mut lamp = MeshLight {
        instance: 0,
        emission: [1.; 3],
        two_sided: true,
    };
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    lights.set_mesh_lights(&[lamp])?;
    let first = lights.resolve(view)?;
    let data = Rc::downgrade(&first.data.state);
    let distribution = Rc::downgrade(&first.light_table()?.state);
    let power = device.read_f32(first.light_table()?)?;
    let history = Rc::downgrade(&first);
    drop(first);
    lamp.emission = [5.; 3];
    lights.set_mesh_lights(&[lamp])?;
    assert!(history.upgrade().is_none());
    let second = lights.resolve(view)?;
    assert!(data.ptr_eq(&Rc::downgrade(&second.data.state)));
    assert!(distribution.ptr_eq(&Rc::downgrade(&second.light_table()?.state)));
    assert_eq!(device.read_f32(&second.data)?[0], [5.; 4]);
    assert_ne!(device.read_f32(second.light_table()?)?, power);
    drop(second);

    let mut moved = instances();
    moved[0].model = Mat4::from_translation(glam::Vec3::Z);
    scene.instances = &moved;
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let third = lights.resolve(view)?;
    assert!(data.ptr_eq(&Rc::downgrade(&third.data.state)));
    assert_eq!(device.read_f32(&third.data)?[1][2], 1.);
    lamp.emission = [2.; 3];
    lights.set_mesh_lights(&[lamp])?;
    let current = lights.resolve(view)?;
    assert!(!data.ptr_eq(&Rc::downgrade(&current.data.state)));
    assert_eq!(device.read_f32(&third.data)?[0], [5.; 4]);
    drop(current);
    lights.set_mesh_lights(&[
        lamp,
        MeshLight {
            instance: 1,
            ..lamp
        },
    ])?;
    assert_eq!(lights.resolve(view)?.data.size(), (2, 5));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{inline_mesh_hit_index, mesh_hit_index};

    #[test]
    fn inline_mesh_hit_index_preserves_slot_range_and_fallback() {
        for slot in [0, 31, 32, 63, 64, 127, 129] {
            let rows = mesh_hit_index(&[[64, 85, slot, 1], [0; 4]]);
            assert_eq!(
                inline_mesh_hit_index(&rows, slot as usize / 64 + 1),
                Some([64 | (21 << 16), (1 << 31) | slot])
            );
        }
        assert_eq!(inline_mesh_hit_index(&[], 0), None);
        let multiple = mesh_hit_index(&[[4, 6, 0, 1], [0; 4], [6, 9, 1, 2], [0; 4]]);
        assert_eq!(inline_mesh_hit_index(&multiple, 1), None);
        let large = mesh_hit_index(&[[65_536, 65_540, 0, 1], [0; 4]]);
        assert_eq!(inline_mesh_hit_index(&large, 1), None);
        let many = mesh_hit_index(&[[0, 65_536, 32, 1], [0; 4]]);
        assert_eq!(inline_mesh_hit_index(&many, 1), None);
    }

    #[test]
    fn mesh_hit_index_skips_unlit_slots_across_pages() {
        assert!(mesh_hit_index(&[]).is_empty());
        let ranges = [129, 64, 31, 63, 0]
            .into_iter()
            .flat_map(|slot| [[slot + 5, slot + 8, slot, 1], [u32::MAX; 4]])
            .collect::<Vec<_>>();
        let rows = mesh_hit_index(&ranges);
        assert_eq!(rows.len(), 8);
        for slot in 0..192u32 {
            let page = rows[slot as usize >> 6];
            let half = (slot as usize >> 5) & 1;
            let mask = page[half];
            let bit = 1 << (slot & 31);
            if mask & bit == 0 {
                assert!(!matches!(slot, 0 | 31 | 63 | 64 | 129));
            } else {
                assert!(matches!(slot, 0 | 31 | 63 | 64 | 129));
                let i = page[half + 2] + (mask & (bit - 1)).count_ones();
                assert_eq!(rows[i as usize], [slot + 5, 3, 0, 0]);
            }
        }
    }
}
