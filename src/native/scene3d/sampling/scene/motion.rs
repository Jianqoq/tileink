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
    kernels: Option<Kernels>,
}

struct Kernels {
    meshes: u32,
    grid: [u32; 2],
    tail: [u32; 2],
    store: ShaderPipeline,
    store_poses: ShaderPipeline,
    motion: ShaderPipeline,
}
fn extent(n: u32) -> [u32; 2] {
    [n.min(4096), n.div_ceil(4096)]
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
        let grid = extent(end);
        let tail = extent(end - start);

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
            .is_none_or(|k| k.meshes < layout.meshes || k.grid != grid || k.tail != tail)
        {
            let make = |extent, inputs: &[&'static str], src: &str, body: &str| {
                let code =
                    super::super::resident::prelude(&format!("\n// TI_SCENE_FUNCTIONS\n{src}"));
                super::super::restir::program::indexed_kernel(
                    extent, inputs, &code, "", body, layout,
                )
            };
            let capture = |extent| {
                make(
                    extent,
                    &["raw_data", "mesh_buffers", "objects"],
                    include_str!("../../../../shaders/sampling/scene/capture.hlsli"),
                    "capture(p);}",
                )
            };
            let store = capture(grid)?;
            let store_poses = capture(tail)?;
            let motion = make(
                size,
                &["raw_data", "mesh_buffers", "objects", "prior_pose"],
                include_str!("../../../../shaders/sampling/scene/motion.hlsli"),
                "if(all(p<settings.region.xy))motion(p);}",
            )?;
            self.kernels = Some(Kernels {
                meshes: layout.meshes,
                grid,
                tail,
                store,
                store_poses,
                motion,
            });
        }
        let Kernels {
            store,
            store_poses,
            motion,
            ..
        } = self
            .kernels
            .as_ref()
            .ok_or_else(|| invalid("no motion kernels"))?;
        let valid = valid && self.previous.is_some();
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
        // An adjacent pose-only frame keeps every affine row. Update only
        // the per-mesh index and vertex suffix. After a cut or a skipped
        // snapshot a complete capture restores the prefix before reuse.
        let (dst, kernel) = if valid && scene.placements_held() {
            table[0][3] = start;
            (b.import_texture(image)?, store_poses)
        } else {
            (b.overwrite_texture(image)?, store)
        };
        let meta = b.buffer(bytemuck::cast_slice(&table).to_vec())?;
        b.record(kernel, &[args[0], meta, args[2], args[3], dst])
    }
}
