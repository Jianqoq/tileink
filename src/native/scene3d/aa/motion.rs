//! Keep per-object transforms in submission order. A rasterized 24-bit index
//! addresses this frame's table. Stable IDs match across culling and reordering.
use super::{Mat4, NativeError, invalid};
use glam::DMat4;
use rustc_hash::FxHashMap;

#[derive(Default)]
pub(in crate::native::scene3d) struct Motion {
    last: FxHashMap<u64, (DMat4, u32)>,
    next: FxHashMap<u64, (DMat4, u32)>,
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
        self.table.clear();
        self.table.push(Transform {
            clip: Mat4::IDENTITY.to_cols_array_2d(),
            previous_slot: [0; 4],
        });
        // Camera near planes can be millimetres from the eye. Compose in
        // double precision so cancellation cannot turn a static pose into motion.
        let camera = camera.as_dmat4();
        let inverse = camera.inverse();
        for (id, model) in instances {
            let model = model.as_dmat4();
            if self.table.len() > 0x00ff_ffff {
                return Err(invalid("too many motion instances"));
            }
            let slot = self.table.len() as u32;
            if self.next.insert(id, (camera * model, slot)).is_some() {
                return Err(invalid("motion tracking requires unique IDs"));
            }
            let (clip, previous) = if let Some(&(prev, old)) = self.last.get(&id) {
                let matrix = (prev * model.inverse() * inverse).as_mat4();
                if !matrix.is_finite() {
                    return Err(invalid("invalid TAA transform"));
                }
                (matrix, old)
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
        std::mem::swap(&mut self.last, &mut self.next);
    }
}
