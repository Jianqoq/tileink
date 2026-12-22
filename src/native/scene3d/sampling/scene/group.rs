//! Build a spatial assignment once, then retain it across sparse PTLAS updates.
//! Host placements can be split at exact partition boundaries. GPU-authored
//! placements stay on the device and use a counting sort on Morton cells.
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid,
};
use crate::{ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources};

// Keep the original slot for hit IDs and descriptor updates. Splitting by
// population avoids both crowded grid cells and jumps across empty cells.
struct Point {
    xyz: [f32; 3],
    slot: u32,
}

fn divide(points: &mut [Point], size: usize) {
    if points.len() <= size {
        return;
    }
    let mut low = points[0].xyz;
    let mut high = low;
    for p in &points[1..] {
        for i in 0..3 {
            low[i] = low[i].min(p.xyz[i]);
            high[i] = high[i].max(p.xyz[i]);
        }
    }
    let span = |i: usize| 0.5 * high[i] - 0.5 * low[i];
    let mut axis = 0;
    for i in 1..3 {
        if span(i) > span(axis) {
            axis = i;
        }
    }
    // Keep the single partial group at the end, adjacent to reserve slots.
    let split = (points.len().div_ceil(size) / 2) * size;
    points.select_nth_unstable_by(split, |a, b| {
        a.xyz[axis]
            .total_cmp(&b.xyz[axis])
            .then(a.slot.cmp(&b.slot))
    });
    let (left, right) = points.split_at_mut(split);
    if split >= 4096 {
        rayon::join(|| divide(left, size), || divide(right, size));
    } else {
        divide(left, size);
        divide(right, size);
    }
}

fn host_layout(positions: impl Iterator<Item = [f32; 3]>, slots: u32, size: u32) -> Vec<u32> {
    let mut points: Vec<_> = positions
        .enumerate()
        .map(|(slot, xyz)| Point {
            xyz,
            slot: slot as u32,
        })
        .collect();
    divide(&mut points, size as usize);
    let mut ids = vec![0; slots as usize];
    for (group, chunk) in points.chunks(size as usize).enumerate() {
        for p in chunk {
            ids[p.slot as usize] = group as u32;
        }
    }
    for i in points.len() as u32..slots {
        ids[i as usize] = i / size;
    }
    ids
}

impl QueryView {
    pub(super) fn group(&self, b: &mut NativeShaderBatch, objects: Res) -> Result<Res> {
        let layout = self
            .map
            .assignment
            .as_ref()
            .ok_or_else(|| invalid("missing GPU partition map"))?;
        if !self.map.regroup {
            return b
                .batch
                .import_buffer(layout, &[])
                .map(Res)
                .map_err(NativeError::Recording);
        }
        let groups = self
            .map
            .partition
            .as_ref()
            .ok_or_else(|| invalid("missing partition dimensions"))?;
        if self.motion.is_none() {
            let ids = host_layout(
                self.keys
                    .iter()
                    .map(|k| k.model.w_axis.truncate().to_array()),
                groups.slots,
                groups.size,
            );
            return b
                .batch
                .import_buffer(layout, &[(0, bytemuck::cast_slice(&ids))])
                .map(Res)
                .map_err(NativeError::Recording);
        }
        let result = Res(b
            .batch
            .import_buffer(layout, &[])
            .map_err(NativeError::Recording)?);
        let bins = 32768;
        let work = Res(b
            .batch
            .scratch((bins + 512 + 8) * 4)
            .map_err(NativeError::Recording)?);
        for (phase, n) in [
            bins as u32,
            groups.slots,
            groups.slots,
            bins as u32,
            64,
            groups.slots,
        ]
        .into_iter()
        .enumerate()
        {
            let meta = b.buffer(
                bytemuck::bytes_of(&[
                    phase as u32,
                    groups.slots,
                    groups.size,
                    self.keys.len() as u32,
                ])
                .to_vec(),
            )?;
            let g = n.div_ceil(64);
            let pipe = super::super::gpu::program(
                ShaderSources {
                    hlsl: Some(
                        include_str!("../../../../shaders/sampling/scene/group.hlsl").into(),
                    ),
                    metal: None,
                },
                "group_instances",
                [g.min(65535) * 8, g.div_ceil(65535) * 8],
                &[R::Buffer; 4],
                vec![
                    (0, "config", B::ReadBuffer),
                    (1, "objects", B::ReadBuffer),
                    (2, "work", B::ReadWriteBuffer),
                    (3, "assignment", B::ReadWriteBuffer),
                ],
            )
            .map_err(|e| invalid(&e.to_string()))?;
            b.record(&pipe, &[meta, objects, work, result])?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::host_layout;

    #[test]
    fn partition_layout_separates_interleaved_clusters_even_inside_one_grid_cell() {
        // An outlier makes both clusters occupy the first 1/32 of the scene.
        for axis in 0..3 {
            let points = [0., 10., 1., 11., 2., 12., 10_000.].map(|x| {
                let mut p = [0.; 3];
                p[axis] = x;
                p
            });
            assert_eq!(
                host_layout(points.into_iter(), 10, 3),
                [0, 1, 0, 1, 0, 1, 2, 2, 2, 3]
            );
        }
    }

    #[test]
    fn partition_layout_keeps_coincident_and_reserve_slots_in_capacity() {
        for (n, slots, size) in [
            (0, 4, 2),
            (9, 9, 1),
            (17, 19, 4),
            (15, 17, 32),
            (9001, 9500, 37),
        ] {
            let ids = host_layout(std::iter::repeat_n([3.; 3], n), slots, size);
            assert!(ids.iter().copied().eq((0..slots).map(|i| i / size)));
        }
    }
}
