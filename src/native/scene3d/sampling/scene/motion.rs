//! Retain exactly one copy of every affine row and each posed vertex, not
//! one copy per triangle or per instance of a skinned mesh. Snapshot after
//! motion reads, publish the identity only after a successful submission.
use super::{NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid};
use crate::{NativeTexture, ShaderPipeline};
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(in crate::native::scene3d::sampling) struct History {
    previous: Option<Weak<()>>,
    image: Option<NativeTexture>,
    kernels: Option<(u32, [u32; 2], ShaderPipeline, ShaderPipeline)>,
}
impl History {
    pub(in crate::native::scene3d::sampling) fn publish(&mut self, scene: &QueryView) {
        self.previous = Some(Rc::downgrade(&scene.identity));
    }
    pub(in crate::native::scene3d::sampling) fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        device: &super::SamplingDevice,
        scene: &QueryView,
        size: [u32; 2],
        args: &[Res; 5],
        continuous: bool,
    ) -> Result<()> {
        let old = self.previous.as_ref();
        if old.is_some_and(|p| p.ptr_eq(&Rc::downgrade(&scene.identity))) {
            return Ok(());
        }
        let valid = continuous
            && old
                .zip(scene.geometry_parent.as_ref())
                .is_some_and(|(p, q)| p.ptr_eq(q));
        let layout = scene.descriptors();
        let start = 3 * scene.keys.len() as u32;
        let mut end = start + scene.inputs.len() as u32;
        let mut table = vec![[start, scene.inputs.len() as u32, 0, 0]];
        for m in &scene.inputs {
            let base = end;
            if m.pose.is_some() {
                end = end
                    .checked_add(m.vertices)
                    .ok_or_else(|| invalid("pose history too large"))?;
            }
            table.push([base, end, 0, 0]);
        }
        table[0][2] = end;
        let grid = [end.min(4096), end.div_ceil(4096)];
        if self
            .image
            .as_ref()
            .is_none_or(|v| v.size() != (grid[0], grid[1]))
        {
            self.image = Some(super::super::resident::texture(device, grid)?);
            self.previous = None;
        }
        let image = self
            .image
            .as_ref()
            .ok_or_else(|| invalid("no history allocation"))?;
        if self
            .kernels
            .as_ref()
            .is_none_or(|k| k.0 < layout.meshes || k.1 != grid)
        {
            let make = |extent, inputs: &[&'static str], src: &str, body: &str| {
                let code =
                    super::super::resident::prelude(&format!("\n// TI_SCENE_FUNCTIONS\n{src}"));
                super::super::restir::program::indexed_kernel(
                    extent, inputs, &code, "", body, layout,
                )
            };
            let store = make(
                grid,
                &["raw_data", "mesh_buffers", "objects"],
                include_str!("../../../../shaders/sampling/scene/capture.hlsli"),
                "capture(p);}",
            )?;
            let motion = make(
                size,
                &["raw_data", "mesh_buffers", "objects", "prior_pose"],
                include_str!("../../../../shaders/sampling/scene/motion.hlsli"),
                "if(all(p<settings.region.xy))motion(p);}",
            )?;
            self.kernels = Some((layout.meshes, grid, store, motion));
        }
        let (_, _, store, motion) = self
            .kernels
            .as_ref()
            .ok_or_else(|| invalid("no motion kernels"))?;
        if valid {
            let prior = b.import_texture(image)?;
            b.record(
                motion,
                &[args[0], args[1], args[2], args[3], prior, args[4]],
            )?;
        }
        if self.previous.is_none() {
            // This pass cannot run without history. Compile it alongside capture.
            b.prewarm(motion, false);
        }
        let dst = b.overwrite_texture(image)?;
        let meta = b.buffer(bytemuck::cast_slice(&table).to_vec())?;
        b.record(store, &[args[0], meta, args[2], args[3], dst])
    }
}
