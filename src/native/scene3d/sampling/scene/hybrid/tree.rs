//! Stackless two-level BVH. Immutable leaves hold original primitive IDs,
//! including in meshes with UV seams or repeated indices. The same serializer
//! is used for the per-frame world instance tree and the shared mesh tree.
use super::{Result, invalid};
use glam::{Mat4, Vec3};

pub(super) type Row = [u32; 4];
#[derive(Clone, Copy, Debug)]
pub(super) struct Box3 {
    pub low: Vec3,
    pub high: Vec3,
}

impl Box3 {
    pub(super) fn union(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }
    pub fn world(self, model: Mat4) -> Result<Self> {
        let mut b = Self {
            low: Vec3::splat(f32::INFINITY),
            high: Vec3::splat(f32::NEG_INFINITY),
        };
        for i in 0..8 {
            let v = Vec3::select(
                glam::BVec3::new(i & 1 != 0, i & 2 != 0, i & 4 != 0),
                self.high,
                self.low,
            );
            let p = model.transform_point3(v);
            if !p.is_finite() {
                return Err(invalid("software query bounds overflow"));
            }
            b = b.union(Self { low: p, high: p });
        }
        Ok(b)
    }
    fn center(self) -> Vec3 {
        self.low * 0.5 + self.high * 0.5
    }
    fn padded(self) -> Self {
        // Scale with coordinate ULP, including flat boxes and negative origins.
        let e = self.low.abs().max(self.high.abs()).max(Vec3::splat(1e-6)) * (4. * f32::EPSILON);
        Self {
            low: self.low - e,
            high: self.high + e,
        }
    }
}
#[derive(Clone, Copy)]
struct Item {
    key: u32,
    id: u32,
    bounds: Box3,
}

const fn spread(mut x: u32) -> u32 {
    x = (x | (x << 16)) & 0x0300_00ff;
    x = (x | (x << 8)) & 0x0300_f00f;
    x = (x | (x << 4)) & 0x030c_30c3;
    (x | (x << 2)) & 0x0924_9249
}

fn emit(items: &[Item], out: &mut Vec<Row>) -> Box3 {
    let start = out.len();
    out.extend([[0; 4]; 2]);
    let (bounds, n) = if items.len() <= 4 {
        let mut ids = [0; 4];
        let mut b = items[0].bounds;
        for (dest, item) in ids.iter_mut().zip(items) {
            *dest = item.id;
            b = b.union(item.bounds);
        }
        out.push(ids);
        (b, items.len() as u32)
    } else {
        let xor = items[0].key ^ items[items.len() - 1].key;
        let mid = if xor == 0 {
            items.len() / 2
        } else {
            let bit = 1u32 << xor.ilog2();
            items.partition_point(|v| v.key & bit == 0)
        };
        let l = emit(&items[..mid], out);
        let r = emit(&items[mid..], out);
        (l.union(r), 0)
    };
    let b = bounds.padded();
    let [x, y, z] = b.low.to_array().map(f32::to_bits);
    out[start] = [x, y, z, out.len() as u32];
    let [x, y, z] = b.high.to_array().map(f32::to_bits);
    out[start + 1] = [x, y, z, n];
    bounds
}

pub(super) fn build(bounds: impl IntoIterator<Item = Box3>) -> Result<Vec<Row>> {
    let mut items = Vec::new();
    for b in bounds {
        if !b.low.is_finite()
            || !b.high.is_finite()
            || b.low.cmpgt(b.high).any()
            || items.len() >= super::super::EXACT
        {
            return Err(invalid("invalid software acceleration bounds or ID range"));
        }
        items.push(Item {
            key: 0,
            id: items.len() as u32,
            bounds: b,
        });
    }
    let mut out = vec![[1, 0, 0, 0]];
    if items.is_empty() {
        return Ok(out);
    }
    let all = items.iter().fold(items[0].bounds, |b, i| b.union(i.bounds));
    let extent = (all.high - all.low).max(Vec3::splat(f32::MIN_POSITIVE));
    for v in &mut items {
        let q =
            ((v.bounds.center() - all.low) / extent * 1024.).clamp(Vec3::ZERO, Vec3::splat(1023.));
        let [x, y, z] = q.as_uvec3().to_array();
        v.key = spread(x) | (spread(y) << 1) | (spread(z) << 2);
    }
    items.sort_unstable_by_key(|v| (v.key, v.id));
    emit(&items, &mut out);
    out[0][0] = out.len() as u32;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Read the serialized rows just as the GPU will. A bad escape link,
    // missing leaf ID or coordinate conversion fails even with few objects.
    fn candidates(rows: &[Row], o: Vec3, d: Vec3) -> Vec<u32> {
        let mut ids = Vec::new();
        let mut i = 1;
        assert_eq!(rows[0][0] as usize, rows.len());
        while i < rows.len() {
            let [a, b] = [rows[i], rows[i + 1]];
            assert!((i + 2..=rows.len()).contains(&(a[3] as usize)));
            let mut t0 = 0f32;
            let mut t1 = f32::MAX;
            for k in 0..3 {
                let (min, max) = (f32::from_bits(a[k]) - o[k], f32::from_bits(b[k]) - o[k]);
                if d[k] == 0. {
                    if min > 0. || max < 0. {
                        t1 = -1.;
                    }
                } else {
                    let (x, y) = (min / d[k], max / d[k]);
                    t0 = t0.max(x.min(y));
                    t1 = t1.min(x.max(y));
                }
            }
            if t0 <= t1 {
                if b[3] == 0 {
                    i += 2;
                    continue;
                }
                assert!(b[3] <= 4);
                ids.extend_from_slice(&rows[i + 2][..b[3] as usize]);
            }
            i = a[3] as usize;
        }
        ids
    }
    #[test]
    fn software_bvh_uses_inclusive_slabs_and_original_primitive_ids() {
        assert!(candidates(&build([]).unwrap(), Vec3::ZERO, Vec3::Z).is_empty());
        let flat = Box3 {
            low: Vec3::ZERO,
            high: Vec3::new(1., 1., 0.),
        };
        let boxes: Vec<_> = (0..513)
            .map(|i| {
                flat.world(Mat4::from_translation(Vec3::new(
                    (i * 37 % 513) as f32,
                    0.,
                    5.,
                )))
                .unwrap()
            })
            .collect();
        let tree = build(boxes.iter().copied()).unwrap();
        for (id, b) in boxes.iter().enumerate() {
            for p in [b.low, b.high, b.center()] {
                let got = candidates(&tree, Vec3::new(p.x, p.y, 0.), Vec3::Z);
                assert_eq!(got.iter().filter(|&&x| x == id as u32).count(), 1);
            }
        }
        assert!(candidates(&tree, Vec3::ZERO, -Vec3::Z).is_empty());
        assert_eq!(
            candidates(&build([flat; 97]).unwrap(), Vec3::Z, -Vec3::Z).len(),
            97
        );
    }
    #[test]
    fn software_bvh_negative_nonuniform_affine_bounds_match_bruteforce() {
        let mut rng = 1u32;
        let mut random = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            rng as f32 / u32::MAX as f32
        };
        let local = Box3 {
            low: Vec3::new(-1., -1., 0.),
            high: Vec3::new(1., 1., 0.),
        };
        let transforms: Vec<_> = (0..150)
            .map(|_| {
                Mat4::from_scale_rotation_translation(
                    Vec3::new(-random() - 0.1, random() + 0.25, random() + 0.1),
                    glam::Quat::from_rotation_y(random() * 5.)
                        * glam::Quat::from_rotation_x(random() * 3.),
                    Vec3::new(
                        random() * 10. - 5.,
                        random() * 10. - 5.,
                        random() * 10. + 1.,
                    ),
                )
            })
            .collect();
        let tree = build(transforms.iter().map(|&m| local.world(m).unwrap())).unwrap();
        let mut hits = 0;
        for _ in 0..500 {
            let d = Vec3::new(random() - 0.5, random() - 0.5, 0.6).normalize();
            let ids = candidates(&tree, Vec3::ZERO, d);
            for (id, m) in transforms.iter().enumerate() {
                let inv = m.inverse();
                let o = inv.transform_point3(Vec3::ZERO);
                let v = inv.transform_vector3(d);
                let t = -o.z / v.z;
                let p = o + t * v;
                if t > 0. && p.x >= -1. && p.y >= -1. && p.x + p.y <= 0. {
                    assert!(ids.contains(&(id as u32)));
                    hits += 1;
                }
            }
        }
        assert!(hits > 50);
    }
}
