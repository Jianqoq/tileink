//! Mesh emitters reference the same physical geometry as primary visibility.
//! Upload one range per mesh, never a second CPU copy of its triangles.
use super::super::{program::indexed_kernel, resident};
use super::{
    GpuLights, QueryView, Result, invalid,
    light::LightSet,
    light_tree::{ADDRESS, BLOCK},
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

// The cache key, grid and history belong to a specific light set. Only
// the emitter and hierarchy allocations survive an edit of equal size.
struct Storage {
    count: u32,
    data: NativeTexture,
    tree: Option<NativeTexture>,
}

fn reclaim((_, set): (Weak<()>, Rc<LightSet>)) -> Option<Storage> {
    // Never overwrite a set still held by another consumer. A successful
    // unwrap also expires any weak history keys before we record the writes.
    let set = Rc::try_unwrap(set).ok()?;
    Some(Storage {
        count: set.active,
        data: set.data,
        tree: set.tree.into_inner(),
    })
}

#[derive(Default)]
pub(super) struct Sources {
    meshes: Vec<MeshLight>,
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

impl GpuLights {
    /// Append one logical source per mesh in slice order. Subtriangles
    /// share that public ID, but are distinct samples inside the light tree.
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
        self.resolve_material(scene, None)
    }

    pub(super) fn resolve_material(
        &self,
        scene: &QueryView,
        palette: Option<&super::material::Evaluation>,
    ) -> Result<Rc<LightSet>> {
        let palette = palette.filter(|_| self.extra.mapped);
        let revision = palette.map_or_else(Weak::new, |m| Rc::downgrade(&m.revision));
        let env = self.extra.environment.as_ref();
        if self.extra.meshes.is_empty() && env.is_none() {
            return Ok(Rc::clone(&self.base));
        }
        let identity = Rc::downgrade(&scene.identity);
        if let Some((old, set)) = self.extra.prepared.borrow().as_ref()
            && (self.extra.meshes.is_empty() || old.ptr_eq(&identity))
            && self.extra.map_revision.borrow().ptr_eq(&revision)
        {
            return Ok(Rc::clone(set));
        }
        let mut ranges = Vec::new();
        let mut count = self.base.active;
        let slots: std::collections::HashMap<_, _> = if self.extra.meshes.is_empty() {
            std::collections::HashMap::new()
        } else {
            scene
                .keys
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
            count += scene.inputs[mesh].indices / 3;
            if count as usize > BLOCK * BLOCK {
                return Err(invalid("mesh light tree capacity exceeded"));
            }
            ranges.push([
                first,
                count,
                slot as u32,
                (self.source.len() + i + 1) as u32,
            ]);
            let [r, g, b] = m.emission.map(f32::to_bits);
            ranges.push([r, g, b, u32::from(m.two_sided)]);
        }
        if env.is_some() {
            count += 1;
        }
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
        let (output, old_tree) = if let Some(set) = old {
            (set.data, set.tree)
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
        if ranges.is_empty() {
            ranges.push([0; 4]);
        }
        let mut inputs = vec!["emitters", "raw_data"];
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
        let extra = format!("{}\n{ADDRESS}\n{maps}", super::QUERY);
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
        args.extend(scene.bind(&mut b)?);
        if let Some(m) = palette {
            m.append(&mut b, &mut args)?;
        }
        args.push(b.overwrite_texture(&output)?);
        b.record(&kernel, &args)?;

        let mut mesh_ranges: Vec<_> = ranges
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let [first, end, slot, _] = pair[0];
                [slot, first, end - first, 0]
            })
            .collect();
        mesh_ranges.sort_unstable_by_key(|r| r[0]);
        let set = LightSet {
            mesh_ranges,
            device: device.clone(),
            data: output,
            active: count,
            tree: OnceCell::new(),
            grid: std::cell::RefCell::default(),
            builds: std::cell::Cell::default(),
        };
        if let Some(tree) = old_tree {
            super::light_tree::record(&set, &mut b, &tree, &[])?;
            set.tree.get_or_init(|| tree);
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
    let tree = Rc::downgrade(&first.hierarchy()?.state);
    let power = device.read_f32(first.hierarchy()?)?;
    let history = Rc::downgrade(&first);
    drop(first);
    lamp.emission = [5.; 3];
    lights.set_mesh_lights(&[lamp])?;
    assert!(history.upgrade().is_none());
    let second = lights.resolve(view)?;
    assert!(data.ptr_eq(&Rc::downgrade(&second.data.state)));
    assert!(tree.ptr_eq(&Rc::downgrade(&second.hierarchy()?.state)));
    assert_eq!(device.read_f32(&second.data)?[0], [5.; 4]);
    assert_ne!(device.read_f32(second.hierarchy()?)?, power);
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
