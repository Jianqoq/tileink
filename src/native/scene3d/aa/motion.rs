//! Keep per-object transforms in submission order. A rasterized 24-bit index
//! addresses this frame's table. Stable IDs match across culling and reordering.
use super::{Mat4, NativeError, invalid};

use rustc_hash::FxHashMap;

#[derive(Default)]
pub(in crate::native::scene3d) struct Motion {
    last: Vec<(u64, Mat4)>,
    next: Vec<(u64, Mat4)>,
    index: FxHashMap<u64, u32>,
    pub(super) water: Water,
    previous_water: [f32; 4],
    previous_camera: Mat4,
    camera: Mat4,
    pub table: Vec<Transform>,
}
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(in crate::native::scene3d) struct Transform {
    clip: [[f32; 4]; 4],
    previous_slot: [u32; 4],
}
/// Raster depth still describes the submerged mesh. Classify the visible
/// water separately in each jittered frame and map its unjittered pixels
/// with a plane homography. A zero plane disables water history.
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(super) struct Water {
    plane: [f32; 4],
    previous: [f32; 4],
    columns: [[f32; 4]; 3],
}
impl Motion {
    pub(super) fn set_water(&mut self, raster: Mat4, level: f32) {
        let plane = |inverse: glam::DMat4| inverse.row(1) - f64::from(level) * inverse.row(3);
        let inv = self.camera.as_dmat4().inverse();
        let p = plane(inv);
        if !p.is_finite() || p.z.abs() < 1e-12 {
            return;
        }
        // Eliminate clip Z before conversion to float. Reconstructing the
        // distant water depth per pixel loses precision close to the horizon.
        let map = self.previous_camera.as_dmat4() * inv;
        self.water = Water {
            plane: plane(raster.as_dmat4().inverse()).as_vec4().to_array(),
            previous: self.previous_water,
            columns: [0, 1, 3].map(|i| {
                (map.col(i) - map.z_axis * (p[i] / p.z))
                    .as_vec4()
                    .to_array()
            }),
        };
    }

    pub fn prepare(
        &mut self,
        camera: Mat4,
        instances: impl IntoIterator<Item = (u64, Mat4)>,
    ) -> Result<(), NativeError> {
        self.next.clear();
        self.next.extend(instances);
        if self.next.len() > 0x00ff_ffff {
            return Err(invalid("too many motion instances"));
        }
        // Indirect draws retain all IDs, including culled instances. The
        // common stable order needs neither a full hash rebuild nor lookups.
        let stable = self.next.len() <= self.last.len()
            && self.next.iter().zip(&self.last).all(|(a, b)| a.0 == b.0);
        if !stable {
            self.index.clear();
            for (slot, &(id, _)) in self.next.iter().enumerate() {
                if self.index.insert(id, slot as u32).is_some() {
                    return Err(invalid("motion tracking requires unique IDs"));
                }
            }
            self.index.clear();
            self.index
                .extend(self.last.iter().enumerate().map(|(i, p)| (p.0, i as u32)));
        }
        self.water = Water::default();
        self.camera = camera;
        self.table.clear();
        self.table.push(Transform {
            clip: Mat4::IDENTITY.to_cols_array_2d(),
            previous_slot: [0; 4],
        });
        // Camera near planes can be millimetres from the eye. Compose in
        // double precision so cancellation cannot turn a static pose into motion.
        let camera = camera.as_dmat4();
        let inverse = camera.inverse();
        let prior = self.previous_camera.as_dmat4();
        // A static object's transform cancels, independently of its slot.
        let rigid = if self.previous_camera == self.camera {
            Mat4::IDENTITY
        } else {
            (prior * inverse).as_mat4()
        };
        for (slot, &(id, model)) in self.next.iter().enumerate() {
            let old = if stable {
                Some(slot as u32)
            } else {
                self.index.get(&id).copied()
            };
            let (clip, previous) = if let Some(i) = old {
                let prev = self.last[i as usize].1;
                let matrix = if prev == model {
                    rigid
                } else {
                    (prior * prev.as_dmat4() * model.as_dmat4().inverse() * inverse).as_mat4()
                };
                if !matrix.is_finite() {
                    return Err(invalid("invalid TAA transform"));
                }
                (matrix, i + 1)
            } else {
                (Mat4::IDENTITY, 0)
            };
            self.table.push(Transform {
                clip: clip.to_cols_array_2d(),
                previous_slot: [previous, 0, 0, 0],
            });
        }
        Ok(())
    }
    pub const fn commit(&mut self) {
        self.previous_water = self.water.plane;
        self.previous_camera = self.camera;
        std::mem::swap(&mut self.last, &mut self.next);
    }
}

#[test]
fn motion_keeps_committed_ids_through_reorder_rejection_and_truncation() -> Result<(), NativeError>
{
    let mut motion = Motion::default();
    let a = Mat4::from_translation(glam::Vec3::X);
    let b = Mat4::from_translation(glam::Vec3::Y);
    let pair = [(3, a), (1, b)];
    motion.prepare(Mat4::IDENTITY, pair)?;
    motion.commit();
    motion.prepare(a, pair)?;
    assert_eq!(motion.table[1].clip, a.inverse().to_cols_array_2d());
    assert!(motion.prepare(a, [(3, a), (3, b)]).is_err());
    motion.prepare(Mat4::IDENTITY, [(1, b), (4, a), (3, b)])?;
    assert_eq!(
        motion
            .table
            .iter()
            .map(|v| v.previous_slot[0])
            .collect::<Vec<_>>(),
        vec![0, 2, 0, 1]
    );
    assert_eq!(motion.table[3].clip, (a * b.inverse()).to_cols_array_2d());
    motion.commit();
    motion.prepare(Mat4::IDENTITY, [(1, b)])?;
    assert_eq!(motion.table[1].previous_slot[0], 1);
    Ok(())
}
