//! Arrange palette rows without changing instance or mesh order. The ray
//! pipeline binds masked pages a second time for opacity queries.
use super::{Image, Instance};
use std::collections::BTreeSet;

fn texels([mut w, mut h]: [u32; 2]) -> u64 {
    let mut n = u64::from(w) * u64::from(h);
    while w > 1 || h > 1 {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        n += 2 * u64::from(w) * u64::from(h);
    }
    n
}

#[derive(Default)]
struct Group {
    rows: Vec<usize>,
    maps: BTreeSet<usize>,
    masked: bool,
}

fn pack(mut groups: Vec<Group>, cost: &[u64], capacity: u64) -> Vec<usize> {
    // Join connected components so two materials using the same image don't
    // duplicate it on separate pages. Leave oversized components to the
    // native uploader, which can split them at material boundaries.
    let mut owner = vec![None::<usize>; cost.len()];
    for mut i in 0..groups.len() {
        let refs = std::mem::take(&mut groups[i].maps);
        for image in refs {
            if let Some(mut old) = owner[image]
                && old != i
            {
                // A popular texture can be shared by thousands of rows.
                // Move only the smaller component when joining two sets.
                if groups[i].rows.len() < groups[old].rows.len() {
                    std::mem::swap(&mut i, &mut old);
                }
                let other = std::mem::take(&mut groups[old]);
                for &id in &other.maps {
                    owner[id] = Some(i);
                }
                groups[i].rows.extend(other.rows);
                groups[i].maps.extend(other.maps);
                groups[i].masked |= other.masked;
            }
            groups[i].maps.insert(image);
            owner[image] = Some(i);
        }
    }
    let mut items = groups
        .into_iter()
        .filter(|g| !g.rows.is_empty())
        .map(|mut g| {
            g.rows.sort_unstable();
            let size: u64 = g.maps.iter().map(|&i| cost[i]).sum();
            (size, g)
        })
        .collect::<Vec<_>>();
    items.sort_by_key(|(size, g)| (!g.masked, std::cmp::Reverse(*size), g.rows.last().copied()));
    let mut bins: Vec<(u64, Vec<usize>)> = Vec::new();
    for (size, group) in items {
        if let Some((free, rows)) = bins
            .iter_mut()
            .filter(|(free, _)| *free >= size)
            .min_by_key(|(free, _)| *free)
        {
            *free -= size;
            rows.extend(group.rows);
        } else {
            bins.push((capacity.saturating_sub(size), group.rows));
        }
    }
    bins.into_iter().flat_map(|(_, rows)| rows).collect()
}

pub(super) fn arrange(
    sources: &mut [usize],
    rows: &mut [(u64, usize)],
    objects: &[Instance],
    images: &[Image],
    limit: u32,
) {
    let budget = u64::from(limit.min(16384)).pow(2).saturating_sub(1);
    let size = images.iter().map(|im| texels(im.size)).sum::<u64>();
    let mut order = if size > budget {
        let costs = images.iter().map(|im| texels(im.size)).collect::<Vec<_>>();
        let groups = sources
            .iter()
            .enumerate()
            .map(|(i, &source)| {
                let obj = &objects[source];
                let m = &obj.material;
                let maps = m
                    .texture
                    .into_iter()
                    .chain(m.emission_texture)
                    .chain(m.data_maps.into_iter().flatten())
                    .filter(|&id| id < images.len())
                    .collect();
                Group {
                    rows: vec![i],
                    maps,
                    masked: obj.alpha_blend || obj.alpha_cutoff.is_some(),
                }
            })
            .collect();
        pack(groups, &costs, budget)
    } else if sources.iter().any(|&i| objects[i].gpu_material.is_some()) {
        (0..sources.len()).collect()
    } else {
        return;
    };
    // Externally bound textures must follow the last static atlas segment.
    order.sort_by_key(|&i| objects[sources[i]].gpu_material.is_some());
    let mut remap = vec![0; order.len()];
    for (new, old) in order.iter_mut().enumerate() {
        remap[*old] = new;
        *old = sources[*old];
    }
    sources.copy_from_slice(&order);
    for (_, row) in rows {
        *row = remap[*row];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn player_groups_shared_maps_and_masked_rows() {
        let row = |i, ids: &[usize], masked| Group {
            rows: vec![i],
            maps: ids.iter().copied().collect(),
            masked,
        };
        let order = pack(
            vec![
                row(0, &[0], false),
                row(1, &[1], true),
                row(2, &[2], false),
                row(3, &[3], true),
                row(4, &[2, 0], false),
            ],
            &[3, 2, 1, 2],
            4,
        );
        assert_eq!(order, [1, 3, 0, 2, 4]);
        assert_eq!(texels([4, 2]), 8 + 2 * (2 + 1));
    }

    #[test]
    fn player_remaps_all_instances_when_materials_span_pages() {
        let object = |id: u64, map: usize, masked: bool| -> Instance {
            serde_json::from_value(serde_json::json!({
                "id": id, "geometry": id, "model": vec![0.; 16],
                "alpha_blend": masked,
                "material": {"count": 3, "color": [1,1,1], "rough": 1,
                    "metal": 0, "spec": 1, "glass": false, "texture": map}
            }))
            .unwrap()
        };
        let objects = [object(5, 0, false), object(8, 1, true), object(9, 0, false)];
        let images = [
            Image {
                id: 0,
                size: [3, 3],
                bc7_levels: 0,
            },
            Image {
                id: 1,
                size: [3, 3],
                bc7_levels: 0,
            },
        ];
        let mut sources = [0, 1];
        let mut rows = [(5, 0), (8, 1), (9, 0)];
        // Each map fits a 4x4 page. Both fit on an 8x8 page.
        arrange(&mut sources, &mut rows, &objects, &images, 8);
        assert_eq!(sources, [0, 1]);
        arrange(&mut sources, &mut rows, &objects, &images, 4);
        assert_eq!(sources, [1, 0]);
        assert_eq!(rows, [(5, 1), (8, 0), (9, 1)]);
    }
}
