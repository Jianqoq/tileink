//! Per-camera rigid correspondence for filtered first hits. BVH node order,
//! bounds and rigid transforms may change every frame, even for a static wall.
//! Compare the optical parameters in ID order and upload only moving transforms.
use super::Word;
use glam::Mat4;

pub(super) const ROWS: usize = 23;

struct Placement {
    id: u64,
    mesh: u64,
    inverse: Mat4,
    row: usize,
}

#[derive(Default)]
pub(super) struct History {
    objects: Vec<Placement>,
    materials: Vec<u8>,
    lighting: Vec<Word>,
}

impl History {
    pub fn capture(
        instances: impl IntoIterator<Item = (u64, u64, Mat4)>,
        descriptors: &[Word],
        lighting: &[Word],
    ) -> Self {
        let mut objects: Vec<_> = instances
            .into_iter()
            .enumerate()
            .map(|(i, (id, mesh, inverse))| Placement {
                id,
                mesh,
                inverse,
                row: ROWS * i,
            })
            .collect();
        // Untracked objects keep their relative order. Reordering them may
        // cause a reset, but cannot assign an unrelated transform.
        objects.sort_by_key(|p| p.id);
        let mut materials = Vec::with_capacity(objects.len() * (ROWS - 3) * 16);
        for p in &objects {
            let optical = &descriptors[p.row + 3..p.row + ROWS];
            materials.extend_from_slice(bytemuck::cast_slice(optical));
        }
        Self {
            objects,
            materials,
            lighting: lighting.to_vec(),
        }
    }

    pub fn reproject(&self, previous: &Self, data: &mut Vec<Word>, base: usize) -> bool {
        // Reject cuts, but allow a continuous sun cycle. A strict bitwise
        // comparison would restart both providers on every simulation tick.
        if self.materials != previous.materials
            || self.lighting.len() != previous.lighting.len()
            || self
                .lighting
                .iter()
                .flatten()
                .zip(previous.lighting.iter().flatten())
                .any(|(a, b)| (a - b).abs() > 0.02 * a.abs().max(b.abs()).max(1.))
        {
            return false;
        }
        let pairs = self.objects.iter().zip(&previous.objects);
        let mut last_id = 0;
        for (a, b) in pairs.clone() {
            if a.id != b.id
                || a.mesh != b.mesh
                || (a.id == 0 && a.inverse != b.inverse)
                || (a.id != 0 && last_id == a.id)
            {
                return false;
            }
            last_id = a.id;
        }
        for (a, b) in pairs {
            if a.inverse != b.inverse {
                let previous_from_world = b.inverse.inverse() * a.inverse;
                // The fourth component of emission is unused by transport.
                // The address is absolute, after the BVH, objects and lights.
                let address = data.len();
                data[base + a.row + 4][3] = f32::from_bits(address as u32);
                data.extend((0..3).map(|i| previous_from_world.row(i).to_array()));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn moving_actor_and_changing_daylight_keep_static_wall_history() {
        // The top-level BVH may reorder identical mesh instances on a turn.
        let wall = (11, 7, Mat4::IDENTITY);
        let boat = (22, 7, Mat4::from_translation(-Vec3::X));
        let moved = (22, 7, Mat4::from_translation(-2. * Vec3::X));
        let mut data = vec![[0.; 4]; 46];
        data[3][0] = 0.5;
        let old = History::capture([wall, boat], &data, &[[0.1; 4]]);
        data.swap(3, 26);
        let new = History::capture([moved, wall], &data, &[[0.1001; 4]]);
        let mut upload = data.clone();
        assert!(new.reproject(&old, &mut upload, 0));
        // Only the moving primitive receives a current-to-previous transform.
        assert_eq!(upload[27][3].to_bits(), 0);
        let row = upload[4][3].to_bits() as usize;
        assert_eq!(row, 46);
        assert_eq!(upload[row], [1., 0., 0., -1.]);
        let cut = History::capture([moved, wall], &data, &[[0.9; 4]]);
        assert!(!cut.reproject(&new, &mut data, 0));
        data[26][0] = 0.75;
        let painted = History::capture([moved, wall], &data, &[[0.1001; 4]]);
        assert!(!painted.reproject(&new, &mut data, 0));
    }

    #[test]
    fn ambiguous_or_missing_ids_cannot_transfer_history_between_instances() {
        let item = (4, 7, Mat4::IDENTITY);
        let mut data = vec![[0.; 4]; 46];
        let dupe = History::capture([item, item], &data, &[]);
        assert!(!dupe.reproject(&dupe, &mut data, 0));
        let old = History::capture([(0, 7, Mat4::IDENTITY)], &data[..23], &[]);
        let new = History::capture([(0, 7, Mat4::from_translation(Vec3::X))], &data[..23], &[]);
        assert!(old.reproject(&old, &mut data, 0));
        assert!(!new.reproject(&old, &mut data, 0));
    }
}
