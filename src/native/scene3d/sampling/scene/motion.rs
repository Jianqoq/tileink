//! Retain exactly one copy of every affine row and each posed vertex, not
//! one copy per triangle or per instance of a skinned mesh. Snapshot after
//! motion reads, publish the identity only after a successful submission.
use super::{NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid};
use crate::native::runtime::ray::PoseGroups;
use crate::scene3d::passes::dispatch;
use crate::{NativeTexture, ShaderPipeline};
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(in crate::native::scene3d::sampling) struct History {
    previous: Option<Weak<()>>,
    // Source of the last sparse update. A rotating destination is two
    // captures old, so matching only the most recent revision loses stops.
    stream_parent: Option<Weak<()>>,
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
    // The layout and pose sources are fixed throughout a transform revision.
    // Only compare versions with this destination, never with the prior image.
    versions: Vec<u64>,
}

struct Kernels {
    meshes: u32,
    grid: [u32; 2],
    store: ShaderPipeline,
    sparse: bool,
}

pub(super) struct Capture {
    end: u32,
    work: u32,
    sparse: bool,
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
    pub(super) fn streamable(&self) -> bool {
        #[cfg(feature = "metal")]
        {
            false
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            self.motion.is_none()
                && self.map.groups.is_none()
                && self.transform_count() == self.keys.len()
                && self
                    .inputs
                    .iter()
                    .all(|m| m.pose.is_none() && m.lod.is_none())
        }
    }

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
        versions: &[u64],
        mut emit: impl FnMut([u32; 4]),
    ) -> Result<[u32; 2]> {
        let mut writes = 0u32;
        let start = self.affine_rows();
        let mut end = start;
        // Geometry can remain continuous when a structural edit splits a
        // group or two LOD cuts share different sets of BLASes. A snapshot
        // uses the partition from its own submission, even after the edit.
        let streamed = prior.and(self.streamed_rows.as_deref());
        let remap = streamed.is_some()
            || prior.is_some_and(|p| match (&p.groups, &self.map.groups) {
                (None, None) => false,
                (Some(a), Some(b)) => !Rc::ptr_eq(a, b) && a.records != b.records,
                _ => true,
            });
        let lookup = if remap { self.inputs.len() as u32 } else { 0 };
        let mut offsets = rustc_hash::FxHashMap::default();
        for (slot, m) in self.inputs.iter().enumerate() {
            let begin = writes;
            let mut offset = end;
            if let Some(p) = &m.pose {
                let key = (Rc::as_ptr(&p.source), m.vertices);
                if let Some(&start) = offsets.get(&key) {
                    offset = start;
                } else {
                    offsets.insert(key, end);
                    end = end
                        .checked_add(m.vertices)
                        .ok_or_else(|| invalid("pose history too large"))?;
                    if versions.get(slot) != Some(&p.version) {
                        writes += m.vertices;
                    }
                }
            }
            // Reprojection uses the absolute offset (x) and remap (w).
            // Capture searches compacted work ends (y). z holds the first
            // work index in this stream and the 32/48-byte stride bit.
            let packed = begin
                .checked_mul(2)
                .ok_or_else(|| invalid("pose index overflow"))?
                | u32::from(m.vertex_stride() == 48);
            emit([offset, writes, packed, lookup]);
        }
        if remap {
            let old = prior.and_then(|snapshot| snapshot.groups.as_deref());
            let count = old.map_or_else(|| self.transform_count(), |g| g.count);
            emit([start, 3 * count as u32, 0, 0]);
            for (block, chunk) in self.keys.chunks(4).enumerate() {
                let mut rows = [0; 4];
                for (i, key) in chunk.iter().enumerate() {
                    let id = key.anchor.unwrap_or((block * 4 + i) as u32);
                    rows[i] = if let Some(prev) = streamed {
                        prev[id as usize]
                    } else {
                        old.map_or(id, |g| g.records[id as usize])
                    };
                }
                emit(rows);
            }
        }
        Ok([end, writes])
    }
}
impl History {
    pub(in crate::native::scene3d::sampling) fn publish(&mut self, scene: &QueryView) {
        let id = Rc::downgrade(&scene.identity);
        if self.previous.as_ref().is_some_and(|p| p.ptr_eq(&id)) {
            return;
        }
        self.stream_parent = scene.sparse_transform_parent().cloned();
        if self.keep_pose {
            std::mem::swap(&mut self.image, &mut self.spare);
        }
        if let Some(image) = &mut self.image {
            image.transforms = Weak::clone(&scene.transform_revision);
            image.groups.clone_from(&scene.map.groups);
            image.versions.clear();
            image.versions.extend(
                scene
                    .inputs
                    .iter()
                    .map(|m| m.pose.as_ref().map_or(0, |p| p.version)),
            );
        }
        self.previous = Some(id);
    }
    pub(super) fn release_retained(&mut self) {
        self.keep_pose = false;
        self.spare = None;
        self.stream_parent = None;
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
    fn can_patch(&self, scene: &QueryView, dst: &Snapshot) -> bool {
        let Some(parent) = scene.sparse_transform_parent() else {
            return false;
        };
        let [w, h] = extent(scene.affine_rows());
        if !self.previous.as_ref().is_some_and(|p| p.ptr_eq(parent))
            || dst.groups.is_some()
            || dst.texture.size() != (w, h)
        {
            return false;
        }
        if self.keep_pose {
            self.stream_parent
                .as_ref()
                .is_some_and(|base| dst.transforms.ptr_eq(base))
        } else {
            dst.transforms.ptr_eq(parent)
        }
    }

    // Put offsets beside the camera constants. Both kernels now consume
    // one exact integer table. No dependent texture lookup or unpacking.
    pub(super) fn append_table(
        &self,
        scene: &QueryView,
        prior: Option<&Snapshot>,
        raw: &mut Vec<u8>,
    ) -> Result<Option<Capture>> {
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
        let dst = if self.keep_pose {
            &self.spare
        } else {
            &self.image
        };
        let reuse = dst
            .as_ref()
            .filter(|s| s.transforms.ptr_eq(&scene.transform_revision));
        let versions = reuse.map_or(&[][..], |s| s.versions.as_slice());
        let [end, vertices] = scene.pose_ranges(prior, versions, |range| {
            raw.extend_from_slice(bytemuck::bytes_of(&range));
        })?;
        let transforms = if reuse.is_some() {
            0
        } else {
            3 * scene.transform_count() as u32
        };
        // Rigid streams have no vertex suffix. Only preserve a prefix when
        // the actual destination belongs to this uninterrupted update chain.
        if transforms != 0 && end == start && dst.as_ref().is_some_and(|d| self.can_patch(scene, d))
        {
            let work = transforms / 3;
            raw[base..base + 16].copy_from_slice(bytemuck::bytes_of(&[
                start,
                0,
                work,
                u32::from(self.keep_pose),
            ]));
            return Ok(Some(Capture {
                end,
                work,
                sparse: true,
            }));
        }
        let work = vertices
            .checked_add(transforms)
            .ok_or_else(|| invalid("pose dispatch too large"))?;
        raw[base..base + 16].copy_from_slice(bytemuck::bytes_of(&[
            start,
            scene.inputs.len() as u32,
            work,
            transforms,
        ]));
        Ok(Some(Capture {
            end,
            work,
            sparse: false,
        }))
    }
    pub(super) fn capture(
        &mut self,
        b: &mut NativeShaderBatch,
        device: &super::SamplingDevice,
        scene: &QueryView,
        [settings, meta, meshes, objects]: [Res; 4],
        Capture { end, work, sparse }: Capture,
    ) -> Result<()> {
        if work == 0 {
            return Ok(());
        }
        let layout = scene.descriptors();
        let allocation = extent(end);
        let grid = extent(work);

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
                versions: Vec::new(),
            });
            if !self.keep_pose {
                self.previous = None;
            }
        }
        let dst = dst_image
            .as_mut()
            .ok_or_else(|| invalid("no history allocation"))?;
        // A partial capture preserves both the previous transforms and
        // every unchanged pose range in the selected image.
        let partial = dst.transforms.ptr_eq(&scene.transform_revision);
        if !partial {
            dst.transforms = Weak::new();
        }
        let image = &dst.texture;
        if self
            .kernels
            .as_ref()
            .is_none_or(|k| k.meshes < layout.meshes || k.grid != grid || k.sparse != sparse)
        {
            let code = super::super::resident::prelude(concat!(
                "\n// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/capture.hlsli"),
            ));
            let (input, code) = if sparse {
                ("worklist", format!("#define TI_CAPTURE_DIRTY 1\n{code}"))
            } else {
                ("mesh_buffers", code)
            };
            let store = super::super::program::indexed_kernel(
                grid,
                &["raw_data", input, "objects"],
                &code,
                "",
                "capture(p);}",
                layout,
            )?;
            self.kernels = Some(Kernels {
                meshes: layout.meshes,
                sparse,
                grid,
                store,
            });
        }
        let kernel = self
            .kernels
            .as_ref()
            .ok_or_else(|| invalid("no motion kernel"))?;
        let dst = if partial || sparse {
            b.import_texture(image)?
        } else {
            b.overwrite_texture(image)?
        };
        let input = if sparse {
            let bits = scene
                .transform_bits()
                .ok_or_else(|| invalid("missing transform mask"))?;
            Res(b
                .batch
                .read_buffer(bits)
                .map_err(crate::NativeError::Recording)?)
        } else {
            meshes
        };
        dispatch(b, &kernel.store, &[settings, meta, input, objects, dst])
    }
}
