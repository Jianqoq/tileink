//! Retain exactly one copy of every affine row and each posed vertex, not
//! one copy per triangle or per instance of a skinned mesh. Snapshot after
//! motion reads, publish the identity only after a successful submission.
use super::{NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid};
use crate::native::runtime::ray::PoseGroups;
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
pub(super) struct Snapshot {
    pub(super) texture: NativeTexture,
    groups: Option<Rc<PoseGroups>>,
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
    fn affine_rows(&self) -> u32 {
        3 * self
            .map
            .groups
            .as_ref()
            .map_or_else(|| self.transform_count(), |g| g.count) as u32
    }

    pub(super) fn pose_ranges(
        &self,
        prior: Option<&Snapshot>,
        mut emit: impl FnMut([u32; 4]),
    ) -> Result<u32> {
        let start = self.affine_rows();
        let mut end = start;
        // Geometry can remain continuous when a structural edit splits a
        // group or two LOD cuts share different sets of BLASes. A snapshot
        // uses the partition from its own submission, even after the edit.
        let remap = prior.is_some_and(|p| match (&p.groups, &self.map.groups) {
            (None, None) => false,
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b) && a.records != b.records,
            _ => true,
        });
        let lookup = if remap { self.inputs.len() as u32 } else { 0 };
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
            emit([offset, end, m.vertex_stride(), lookup]);
        }
        if remap {
            let old = prior.and_then(|snapshot| snapshot.groups.as_deref());
            let count = old.map_or_else(|| self.transform_count(), |g| g.count);
            emit([start, 3 * count as u32, 0, 0]);
            for (block, chunk) in self.keys.chunks(4).enumerate() {
                let mut rows = [0; 4];
                for (i, key) in chunk.iter().enumerate() {
                    let id = key.anchor.unwrap_or((block * 4 + i) as u32);
                    rows[i] = old.map_or(id, |g| g.records[id as usize]);
                }
                emit(rows);
            }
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
            image.groups.clone_from(&scene.map.groups);
        }
        self.previous = Some(id);
    }
    pub(super) const fn retained(&self) -> Option<&Snapshot> {
        self.spare.as_ref()
    }
    pub(super) fn prior(&self, scene: &QueryView, continuous: bool) -> Option<&Snapshot> {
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
        prior: Option<&Snapshot>,
        raw: &mut Vec<u8>,
    ) -> Result<Option<[u32; 2]>> {
        if self
            .previous
            .as_ref()
            .is_some_and(|p| p.ptr_eq(&Rc::downgrade(&scene.identity)))
        {
            return Ok(None);
        }
        let start = scene.affine_rows();
        let base = raw.len();
        raw.extend_from_slice(&[0; 16]);
        let end = scene.pose_ranges(prior, |range| {
            raw.extend_from_slice(bytemuck::bytes_of(&range));
        })?;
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
            if first == 0 {
                3 * scene.transform_count() as u32
            } else {
                0
            },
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
        let allocation = extent(end);
        let vertices = end - scene.affine_rows();
        let grid = extent(
            vertices
                .checked_add(3 * scene.transform_count() as u32)
                .ok_or_else(|| invalid("pose dispatch too large"))?,
        );
        let tail = extent(vertices);

        let dst_image = if self.keep_pose {
            &mut self.spare
        } else {
            &mut self.image
        };
        if dst_image
            .as_ref()
            .is_none_or(|v| v.texture.size() != (allocation[0], allocation[1]))
        {
            *dst_image = Some(Snapshot {
                texture: super::super::resident::texture(device, allocation)?,
                groups: None,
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
