//! Prove visibility is zero before drawing direct-light candidates.
use super::super::{Layout, QueryView, cache::InstanceKey, light::LightSet, material::Evaluation};
use glam::{DVec3, Vec3};

pub(super) struct Receiver {
    object: u32,
    rows: Vec<[u32; 4]>,
}

impl Receiver {
    pub(super) const fn faces(&self) -> u8 {
        (self.rows.len() / 2) as u8
    }

    pub(super) fn append(&self, raw: &mut Vec<[u32; 4]>) {
        // This kernel has neither a sky sampler nor a frame radiance cache.
        let base = raw.len() as u32;
        raw[22][2..].copy_from_slice(&[self.object, base]);
        raw.extend_from_slice(&self.rows);
    }
}

fn world_bounds(scene: &QueryView, key: &InstanceKey, scale: &mut f64) -> Option<[DVec3; 2]> {
    let input = scene.inputs.get(key.slot)?;
    if input.pose.is_some() || input.lod.is_some() || input.ray_partition.is_some() {
        return None;
    }
    let translation = key.model.w_axis.truncate().as_dvec3();
    let [lo, hi] = input.local_bounds.map(Vec3::as_dvec3);
    let world = [lo + translation, hi + translation];
    for v in [lo, hi, translation, world[0], world[1]] {
        if !v.is_finite() {
            return None;
        }
        *scale = scale.max(v.abs().max_element());
    }
    Some(world)
}

pub(super) fn prepare(
    scene: &QueryView,
    palette: &Evaluation,
    lights: &LightSet,
    layout: Layout,
) -> Option<Receiver> {
    if lights.keys.analytic != 0 || lights.sky_patches || lights.keys.meshes.is_empty() {
        return None;
    }
    let (object, key) = scene.keys.iter().enumerate().find(|(_, key)| {
        palette
            .solid_rows
            .get(key.material)
            .copied()
            .unwrap_or(false)
    })?;
    let mask = if layout.transport_masks {
        super::super::DIRECT_MASK
    } else {
        u8::MAX
    };
    if key.policy.mask & mask == 0 {
        return None;
    }
    let faces = scene.inputs.get(key.slot)?.closed_box_faces?;
    let mut scale = 1.0;
    let receiver = world_bounds(scene, key, &mut scale)?;
    let mut bounds = [DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)];
    let mut count = 0;
    // The mesh-light directory already identifies the physical TLAS slots.
    for (page, row) in lights
        .mesh_ranges
        .get(..lights.mesh_pages as usize)?
        .iter()
        .enumerate()
    {
        for (half, mut bits) in row[..2].iter().copied().enumerate() {
            while bits != 0 {
                let slot = page * 64 + half * 32 + bits.trailing_zeros() as usize;
                let [lo, hi] = world_bounds(scene, scene.keys.get(slot)?, &mut scale)?;
                bounds = [bounds[0].min(lo), bounds[1].max(hi)];
                count += 1;
                bits &= bits - 1;
            }
        }
    }
    if count != lights.keys.meshes.len() {
        return None;
    }

    let mut rows = Vec::new();
    for (face, mask) in faces.into_iter().enumerate() {
        if let Some([lo, hi]) = region(receiver, bounds, face, scale) {
            let [x, y, z] = lo.to_array().map(f32::to_bits);
            rows.push([x, y, z, u32::from(mask)]);
            let [x, y, z] = hi.to_array().map(f32::to_bits);
            rows.push([x, y, z, 0]);
        }
    }
    (!rows.is_empty()).then_some(Receiver {
        object: object as u32,
        rows,
    })
}

fn region(
    [lo, hi]: [DVec3; 2],
    [light_lo, light_hi]: [DVec3; 2],
    face: usize,
    scale: f64,
) -> Option<[Vec3; 2]> {
    let axis = face / 2;
    let (plane, closest, furthest) = if face % 2 == 0 {
        (
            lo[axis],
            light_lo[axis] - lo[axis],
            light_hi[axis] - lo[axis],
        )
    } else {
        (
            hi[axis],
            hi[axis] - light_hi[axis],
            hi[axis] - light_lo[axis],
        )
    };
    let width = hi[axis] - lo[axis];
    let error = 8.0 * f64::from(f32::EPSILON) * scale;
    let margin = 8.0 * error;
    if closest <= width + 4.0 * margin {
        return None;
    }
    // Every segment passes through the box's interior at this fraction of
    // its length. The light is outside the opposite plane, so the segment
    // has a distinct exit triangle. See Cyrus and Beck (1978) and the
    // closed-receiver experiment in rough-glass-path-profile.md.
    let fraction = 2.0 * margin / closest;
    if fraction * furthest >= width - 4.0 * margin {
        return None;
    }
    let travel = (light_lo - hi).abs().max((light_hi - lo).abs());
    let inset = fraction * travel + margin;
    let mut min = lo + inset;
    let mut max = hi - inset;
    min[axis] = plane - error;
    max[axis] = plane + error;
    let min = Vec3::from_array(min.as_vec3().to_array().map(f32::next_up));
    let max = Vec3::from_array(max.as_vec3().to_array().map(f32::next_down));
    (min.is_finite() && max.is_finite() && min.cmplt(max).all()).then_some([min, max])
}

#[test]
fn sealed_receiver_requires_a_clear_interior_and_exterior() {
    let cuboid = [DVec3::ZERO, DVec3::ONE];
    let lamps = [DVec3::new(2., 0.2, 0.2), DVec3::new(3., 0.8, 0.8)];
    let [lo, hi] = region(cuboid, lamps, 0, 3.).unwrap();
    let on_face = Vec3::new(0., 0.5, 0.5);
    assert!(on_face.cmpge(lo).all() && on_face.cmple(hi).all());
    assert!(lo.y > 0. && hi.z < 1.);
    assert!(region(cuboid, lamps, 1, 3.).is_none());
    let in_box = [DVec3::splat(0.5), lamps[1]];
    assert!(region(cuboid, in_box, 0, 3.).is_none());
    let at_exit = [DVec3::new(1.000_001, 0.2, 0.2), lamps[1]];
    assert!(region(cuboid, at_exit, 0, 3.).is_none());
    let narrow = [DVec3::ZERO, DVec3::new(1., 0.000_001, 1.)];
    assert!(region(narrow, lamps, 0, 3.).is_none());
}
