//! A fixed-topology producer can drive instance transforms and pose streams together.
//! The GPU consumes new poses once per mesh, even for shared skeletons.
use super::{QueryCache, QueryView, Result, SceneStats, invalid};
use crate::native::runtime::{buffer::Buffer, ray::Build};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture,
    ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};
use std::rc::Rc;
pub(super) struct Stream {
    rows: NativeTexture,
    header: Vec<u32>,
    pub(super) layout: Rc<Buffer>,
}
impl QueryCache {
    /// Select a dense, GPU-produced affine transform stream for the last submitted
    /// view. Three vertically stacked RGBA32F planes in hit-slot order, row major.
    /// Invalid or singular transforms preserve the last good placement. Calling
    /// scene.queries again returns ownership to the CPU scene.
    /// # Errors
    /// Missing baseline, incompatible device/format, pending build, or missing pose input.
    pub fn gpu_transforms(&mut self, rows: &NativeTexture) -> Result<&QueryView> {
        let v = self
            .view
            .as_mut()
            .filter(|v| v.map.built.get())
            .ok_or_else(|| invalid("submit a scene before GPU animation"))?;
        let (w, h) = rows.size();
        if !rows.context.adapter.same_device(&v.map.adapter)
            || rows.format != F::Rgba32Float
            || rows.array
            || !h.is_multiple_of(3)
            || (w as usize) * (h as usize / 3) < v.keys.len()
        {
            return Err(invalid("expected three affine rows per instance"));
        }
        self.policy.validate()?;
        let reuse = v.motion.is_some();
        let mut build = Build {
            resident: reuse,
            partition: None,
            reuse: Some(v.map.clone()),
            meshes: v.next_inputs(),
            instances: Vec::new(),
            count: v.capacity(),
            refit: v.refits < self.policy.max_refits,
        };
        if !reuse {
            super::top::rebuild(&mut build, &v.keys, v.keys.len(), 0);
        }
        if build.refit {
            build.inherit_partitions();
        } else if let Some(g) = &v.map.partition {
            build.partition = Some(Rc::new(
                crate::native::runtime::ray::partition::Groups::new(v.capacity(), g.size),
            ));
        }
        let layout = if let Some(m) = &v.motion {
            Rc::clone(&m.layout)
        } else {
            Rc::new(
                Buffer::new(&v.map.adapter, 16 * (1 + v.capacity()))
                    .map_err(NativeError::Recording)?,
            )
        };
        let map = v
            .map
            .adapter
            .acceleration(&build)
            .map_err(NativeError::Recording)?;
        self.cursor = None;
        let mut header = vec![v.keys.len() as u32, w, h / 3, v.revision.wrapping_add(1)];
        if build.meshes.iter().any(|m| m.pose.is_some()) {
            header.extend(build.meshes.iter().map(|m| u32::from(m.refresh)));
        }
        v.stats = SceneStats::prepared(&map, &build, 4 * header.len());
        v.inputs = build.meshes;
        for m in &mut v.inputs {
            m.refresh = false;
        }
        v.stats.instance_writes = v.capacity();
        v.stats.partitions_touched_upper_bound = v.partition_count() as usize;
        v.motion = Some(Stream {
            rows: rows.clone(),
            header,
            layout,
        });
        v.map = map;
        v.refits = if build.refit { v.refits + 1 } else { 0 };
        v.revision = v.revision.wrapping_add(1);
        v.parent = (v.revision != 0).then(|| Rc::downgrade(&v.identity));
        v.geometry_parent = Some(Rc::downgrade(&v.identity));
        v.identity = Rc::new(());
        v.patches.clear();
        Ok(v)
    }
}
impl Stream {
    pub(super) fn apply(
        &self,
        v: &QueryView,
        b: &mut NativeShaderBatch,
        objects: Res,
    ) -> Result<()> {
        let meta = b.buffer(bytemuck::cast_slice(&self.header).to_vec())?;
        let input = b.import_texture(&self.rows)?;
        let groups = (v.keys.len() as u32).div_ceil(64);
        let pipe = super::super::gpu::program(
            ShaderSources {
                hlsl: Some(include_str!("../../../../shaders/sampling/scene/animate.hlsl").into()),
                metal: None,
            },
            "animate",
            [groups.min(65535) * 8, groups.div_ceil(65535) * 8],
            &[R::Buffer, R::Texture(F::Rgba32Float), R::Buffer],
            vec![
                (0, "config", B::ReadBuffer),
                (1, "rows", B::Texture),
                (2, "table", B::ReadWriteBuffer),
            ],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        b.record(&pipe, &[meta, input, objects])
    }
}
