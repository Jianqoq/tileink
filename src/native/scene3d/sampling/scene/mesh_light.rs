//! Mesh emitters reference the same physical geometry as primary visibility.
//! Upload one range per mesh, never a second CPU copy of its triangles.
use super::super::{resident, restir::program::indexed_kernel};
use super::{
    GpuLights, QueryView, Result, invalid,
    light::LightSet,
    light_tree::{ADDRESS, BLOCK},
};
use crate::NativeShaderBatch;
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

#[derive(Default)]
pub(super) struct Sources {
    meshes: Vec<MeshLight>,
    pub environment: Option<super::GpuEnvironment>,
    pub(super) prepared: RefCell<Option<(Weak<()>, Rc<LightSet>)>>,
}
impl Sources {
    pub fn invalidate(&mut self) {
        self.prepared.get_mut().take();
    }
}

impl GpuLights {
    /// Append one logical source per mesh in slice order. Subtriangles
    /// share that public ID, but are distinct samples inside the light tree.
    /// # Errors
    /// Invalid radiance or duplicate instance.
    pub fn set_mesh_lights(&mut self, meshes: &[MeshLight]) -> Result<()> {
        if meshes == self.extra.meshes {
            return Ok(());
        }
        let mut ids = std::collections::HashSet::new();
        for m in meshes {
            if !ids.insert(m.instance) || m.emission.iter().any(|v| !v.is_finite() || *v < 0.) {
                return Err(invalid("invalid mesh light"));
            }
        }
        self.extra.meshes.clear();
        self.extra.meshes.extend_from_slice(meshes);
        self.release_analytic_cache();
        self.extra.invalidate();
        Ok(())
    }

    pub(super) fn resolve(&self, scene: &QueryView) -> Result<Rc<LightSet>> {
        let env = self.extra.environment.as_ref();
        if self.extra.meshes.is_empty() && env.is_none() {
            return Ok(Rc::clone(&self.base));
        }
        let identity = Rc::downgrade(&scene.identity);
        if let Some((old, set)) = self.extra.prepared.borrow().as_ref()
            && (self.extra.meshes.is_empty() || old.ptr_eq(&identity))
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
        let output = resident::texture(device, [extent[0], extent[1] * 5])?;
        let mut cfg = resident::params(extent);
        cfg[0][2] = count;
        cfg[0][3] = self.base.active;
        cfg[1][0] = (ranges.len() / 2) as u32;
        if env.is_some() {
            cfg[1][1] = (self.source.len() + self.extra.meshes.len() + 1) as u32;
        }
        if ranges.is_empty() {
            ranges.push([0; 4]);
        }
        let mut inputs = vec!["emitters", "raw_data", "sky"];
        inputs.extend(super::INPUTS);
        if scene.descriptors().masks != 0 {
            inputs.push("opacity_maps");
        }
        let extra = format!("{}\n{ADDRESS}", super::QUERY);
        let kernel = indexed_kernel(
            extent,
            &inputs,
            &resident::prelude(&extra),
            "",
            include_str!("../../../../shaders/sampling/scene/mesh_light.hlsli"),
            scene.descriptors(),
        )?;
        let mut b = NativeShaderBatch::new(&device.context);
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            b.import_texture(&self.base.data)?,
            b.buffer(bytemuck::cast_slice(&ranges).to_vec())?,
        ];
        args.push(if let Some(e) = env {
            b.import_texture(&e.table)?
        } else {
            args[1]
        });
        args.extend(scene.bind(&mut b)?);
        args.push(b.overwrite_texture(&output)?);
        b.record(&kernel, &args)?;
        let _job = b.submit()?;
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
        let set = Rc::new(LightSet {
            mesh_ranges,
            device: device.clone(),
            data: output,
            active: count,
            tree: OnceCell::new(),
            grid: std::cell::RefCell::default(),
            builds: std::cell::Cell::default(),
        });
        self.extra
            .prepared
            .replace(Some((identity, Rc::clone(&set))));
        Ok(set)
    }
}
