//! Keep per-object transforms in submission order. A rasterized 24-bit index
//! addresses this frame's table. Stable IDs match across culling and reordering.
use super::{Mat4, NativeError, invalid};

use rustc_hash::FxHashMap;

#[derive(Default)]
pub(in crate::native::scene3d) struct Motion {
    last: Vec<(u64, Mat4)>,
    next: Vec<(u64, Mat4)>,
    index: FxHashMap<u64, u32>,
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
impl Motion {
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
        // With unchanged model transforms every surface uses the same
        // camera reprojection. Slot identity still matters at silhouettes.
        // Mark row zero and upload a single shared row for the whole scene.
        if stable
            && !self.next.is_empty()
            && rigid.is_finite()
            && self.next.iter().zip(&self.last).all(|(a, b)| a.1 == b.1)
        {
            self.table[0].previous_slot[0] = u32::MAX;
            self.table.push(Transform {
                clip: rigid.to_cols_array_2d(),
                previous_slot: [1, 0, 0, 0],
            });
            return Ok(());
        }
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
                    return Err(invalid("invalid reconstruction transform"));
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
    assert_eq!(motion.table.len(), 2);
    assert_eq!(motion.table[0].previous_slot[0], u32::MAX);
    motion.prepare(a, [(3, a), (1, a)])?;
    assert_eq!(motion.table.len(), 3);
    assert_eq!(motion.table[0].previous_slot[0], 0);
    assert_eq!(motion.table[2].previous_slot[0], 2);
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
