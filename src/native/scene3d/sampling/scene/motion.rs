//! Retain exactly one copy of every affine row and each posed vertex, not
//! one copy per triangle or per instance of a skinned mesh. Snapshot after
//! motion reads, publish the identity only after a successful submission.
use super::{NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid};
use crate::{NativeTexture, ShaderPipeline};
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(in crate::native::scene3d::sampling) struct History {
    previous: Option<Weak<()>>,
    image: Option<Snapshot>,
    pub(super) keep_pose: bool,
    spare: Option<Snapshot>,
    kernels: Option<Kernels>,
}

// A rotating history writes into the image from two captures ago.
// Each image owns its affine prefix, independently of the pose suffix.
struct Snapshot {
    texture: NativeTexture,
    transforms: Weak<()>,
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
        let id = Rc::downgrade(&scene.identity);
        if self.previous.as_ref().is_some_and(|p| p.ptr_eq(&id)) {
            return;
        }
        if self.keep_pose {
            std::mem::swap(&mut self.image, &mut self.spare);
        }
        if let Some(image) = &mut self.image {
            image.transforms = Weak::clone(&scene.transform_revision);
        }
        self.previous = Some(id);
    }
    pub(super) fn retained(&self) -> Option<&NativeTexture> {
        self.spare.as_ref().map(|s| &s.texture)
    }
    pub(super) fn prior(&self, scene: &QueryView, continuous: bool) -> Option<&NativeTexture> {
        // Cuts and skipped snapshots keep the camera-only path. A shared
        // identity has no object motion and needs no pose-table reads.
        let previous = self.previous.as_ref()?;
        if continuous && previous.ptr_eq(scene.geometry_parent.as_ref()?) {
            self.image.as_ref().map(|s| &s.texture)
        } else {
            None
        }
    }
    // Put offsets beside the camera constants. Both kernels now consume
    // one exact integer table. No dependent texture lookup or unpacking.
    pub(super) fn append_table(
        &self,
        scene: &QueryView,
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
        let dst = if self.keep_pose {
            &self.spare
        } else {
            &self.image
        };
        let [w, h] = extent(end);
        let first = if dst.as_ref().is_some_and(|s| {
            s.texture.size() == (w, h) && s.transforms.ptr_eq(&scene.transform_revision)
        }) {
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
            .is_none_or(|v| v.texture.size() != (grid[0], grid[1]))
        {
            *dst_image = Some(Snapshot {
                texture: super::super::resident::texture(device, grid)?,
                transforms: Weak::new(),
            });
            if !self.keep_pose {
                self.previous = None;
            }
        }
        let dst = dst_image
            .as_mut()
            .ok_or_else(|| invalid("no history allocation"))?;
        // Never publish a full overwrite before the queue accepts it.
        if first == 0 {
            dst.transforms = Weak::new();
        }
        let image = &dst.texture;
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
        // Motion reprojection still requires the immediately preceding
        // scene. A matching prefix only saves stores in the destination.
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
