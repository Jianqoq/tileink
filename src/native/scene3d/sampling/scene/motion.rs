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
    pub(super) keep_pose: bool,
    pub(super) spare: Option<NativeTexture>,
    kernels: Option<Kernels>,
}

struct Kernels {
    meshes: u32,
    grid: [u32; 2],
    tail: [u32; 2],
    store: ShaderPipeline,
    store_poses: ShaderPipeline,
}
// Texels are addressed with a 12-bit column in capture and reprojection.
// Short images are one row wide, so the same mask applies without padding.
fn extent(n: u32) -> [u32; 2] {
    [n.clamp(1, 4096), n.div_ceil(4096).max(1)]
}

// Level changes can split or merge mesh slots. Consecutive end offsets
// stay monotone for the capture binary search. A second index buffer for
// the same stream reads the first offset without reserving a second copy.
impl QueryView {
    pub(super) fn pose_ranges(&self, mut emit: impl FnMut([u32; 4])) -> Result<u32> {
        let mut end = 3 * self.transform_count() as u32;
        let mut offsets = rustc_hash::FxHashMap::default();
        for m in &self.inputs {
            let mut offset = end;
            if let Some(p) = &m.pose {
                let key = (Rc::as_ptr(&p.image), m.vertices);
                if let Some(&start) = offsets.get(&key) {
                    offset = start;
                } else {
                    offsets.insert(key, end);
                    end = end
                        .checked_add(m.vertices)
                        .ok_or_else(|| invalid("pose history too large"))?;
                }
            }
            emit([offset, end, m.vertex_stride(), 0]);
        }
        Ok(end)
    }
}
impl History {
    pub(in crate::native::scene3d::sampling) fn publish(&mut self, scene: &QueryView) {
        if self.keep_pose
            && self
                .previous
                .as_ref()
                .is_none_or(|p| !p.ptr_eq(&Rc::downgrade(&scene.identity)))
        {
            std::mem::swap(&mut self.image, &mut self.spare);
        }
        self.previous = Some(Rc::downgrade(&scene.identity));
    }
    pub(super) fn prior(&self, scene: &QueryView, continuous: bool) -> Option<&NativeTexture> {
        // Cuts and skipped snapshots keep the camera-only path. A shared
        // identity has no object motion and needs no pose-table reads.
        let previous = self.previous.as_ref()?;
        if continuous && previous.ptr_eq(scene.geometry_parent.as_ref()?) {
            self.image.as_ref()
        } else {
            None
        }
    }
    // Put offsets beside the camera constants. Both kernels now consume
    // one exact integer table. No dependent texture lookup or unpacking.
    pub(super) fn append_table(
        &self,
        scene: &QueryView,
        prior: bool,
        raw: &mut Vec<u8>,
    ) -> Result<Option<[u32; 2]>> {
        if self
            .previous
            .as_ref()
            .is_some_and(|p| p.ptr_eq(&Rc::downgrade(&scene.identity)))
        {
            return Ok(None);
        }
        let start = 3 * scene.transform_count() as u32;
        let base = raw.len();
        raw.extend_from_slice(&[0; 16]);
        let end = scene.pose_ranges(|range| raw.extend_from_slice(bytemuck::bytes_of(&range)))?;
        let first = if !self.keep_pose && prior && scene.placements_held() {
            start
        } else {
            0
        };
        raw[base..base + 16].copy_from_slice(bytemuck::bytes_of(&[
            start,
            scene.inputs.len() as u32,
            end,
            first,
        ]));
        Ok(Some([end, first]))
    }
    pub(super) fn capture(
        &mut self,
        b: &mut NativeShaderBatch,
        device: &super::SamplingDevice,
        scene: &QueryView,
        [settings, meta, meshes, objects]: [Res; 4],
        [end, first]: [u32; 2],
    ) -> Result<()> {
        let layout = scene.descriptors();
        let grid = extent(end);
        let tail = extent(end - 3 * scene.transform_count() as u32);

        let dst_image = if self.keep_pose {
            &mut self.spare
        } else {
            &mut self.image
        };
        if dst_image
            .as_ref()
            .is_none_or(|v| v.size() != (grid[0], grid[1]))
        {
            *dst_image = Some(super::super::resident::texture(device, grid)?);
            if !self.keep_pose {
                self.previous = None;
            }
        }
        let image = dst_image
            .as_ref()
            .ok_or_else(|| invalid("no history allocation"))?;
        if self
            .kernels
            .as_ref()
            .is_none_or(|k| k.meshes < layout.meshes || k.grid != grid || k.tail != tail)
        {
            let code = super::super::resident::prelude(concat!(
                "\n// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/capture.hlsli"),
            ));
            let capture = |extent| {
                super::super::program::indexed_kernel(
                    extent,
                    &["raw_data", "mesh_buffers", "objects"],
                    &code,
                    "",
                    "capture(p);}",
                    layout,
                )
            };
            let store = capture(grid)?;
            let store_poses = capture(tail)?;
            self.kernels = Some(Kernels {
                meshes: layout.meshes,
                grid,
                tail,
                store,
                store_poses,
            });
        }
        let Kernels {
            store, store_poses, ..
        } = self
            .kernels
            .as_ref()
            .ok_or_else(|| invalid("no motion kernels"))?;
        // An adjacent pose-only frame keeps every affine row. Update only
        // the vertex suffix. After a cut or a skipped
        // snapshot a complete capture restores the prefix before reuse.
        if first == end {
            return Ok(());
        }
        let (dst, kernel) = if first != 0 {
            (b.import_texture(image)?, store_poses)
        } else {
            (b.overwrite_texture(image)?, store)
        };
        b.record(kernel, &[settings, meta, meshes, objects, dst])
    }
}
