//! A single draw samples one linear atlas. Partition on material boundaries
//! when decoded pixels plus both mip tails exceed the largest texture.
//! Shared images are duplicated only across physical page boundaries.
use super::super::BlockFormat;
use super::{
    Atlas, AtlasImage, Image, NativeContext, NativeError, NativeSubmission, invalid, tail,
};
use crate::scene3d::pbr::{MAX_MATERIALS, Material};
use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
};

// RGBA texels and the blocks of each native format occupy independent images.
type Space = Option<BlockFormat>;
type Capacity = HashMap<Space, u64>;
fn fits(used: &Capacity, budget: &Capacity) -> bool {
    used.iter().all(|(kind, n)| *n <= budget[kind])
}

type Group = (Range<usize>, Vec<usize>);

fn partition(
    cost: &[(Space, u64)],
    materials: &[Vec<usize>],
    budget: &Capacity,
) -> Result<Vec<Group>, NativeError> {
    let mut groups = Vec::new();
    let mut first = 0;
    let mut ids = BTreeSet::new();
    let mut used = Capacity::new();
    for (i, maps) in materials.iter().enumerate() {
        let unique = maps.iter().copied().collect::<BTreeSet<_>>();
        let mut total = Capacity::new();
        for id in &unique {
            let &(kind, size) = cost
                .get(*id)
                .ok_or_else(|| invalid("missing material image"))?;
            *total.entry(kind).or_default() += size;
            if !ids.contains(id) {
                *used.entry(kind).or_default() += size;
            }
        }
        if !fits(&total, budget) {
            return Err(invalid("one material exceeds the device atlas limit"));
        }
        if fits(&used, budget) {
            ids.extend(unique);
        } else {
            groups.push((first..i, ids.into_iter().collect()));
            first = i;
            ids = unique;
            used = total;
        }
    }
    groups.push((first..materials.len(), ids.into_iter().collect()));
    Ok(groups)
}

impl Atlas {
    pub(in crate::native::scene3d::pbr) fn lookup(&self, id: usize) -> Option<&Image> {
        self.rects.get(match &self.indices {
            Some(ids) => ids.binary_search(&id).ok()?,
            None => id,
        })
    }

    /// Check whether a material reassignment can reuse the resident pages.
    #[must_use]
    pub fn covers(&self, materials: &[Material]) -> bool {
        materials.iter().enumerate().all(|(i, m)| {
            let page = self.at(self.slot(i));
            m.maps
                .iter()
                .flatten()
                .all(|map| page.lookup(map.image).is_some())
        })
    }

    /// Retain original map indices and resolution even when an asset needs
    /// several hardware textures. Finish each bulk page before staging the
    /// next to bound temporary memory. Small assets remain fully asynchronous.
    /// # Errors
    /// Rejects malformed inputs and materials that cannot fit on one page.
    pub fn upload_materials(
        ctx: &NativeContext,
        images: &[AtlasImage<'_>],
        materials: &[Material],
    ) -> Result<(Self, NativeSubmission), NativeError> {
        if materials.len() > MAX_MATERIALS {
            return Err(invalid("too many materials"));
        }
        let limit = ctx.capabilities().max_texture_dimension.min(16384);
        let mut budget = Capacity::from([(None, u64::from(limit).pow(2).saturating_sub(1))]);
        let mut used = Capacity::new();
        let costs = images
            .iter()
            .map(|&image| {
                image.validate()?;
                let (kind, count) = match image {
                    AtlasImage::Rgba { size, .. } => (
                        None,
                        u64::from(size[0]) * u64::from(size[1]) + 2 * tail(size),
                    ),
                    AtlasImage::Blocks { format, levels, .. } => {
                        let [bw, bh] = format.footprint();
                        budget.insert(Some(format), u64::from(limit / bw) * u64::from(limit / bh));
                        (
                            Some(format),
                            levels
                                .iter()
                                .map(|v| (v.len() / format.bytes()) as u64)
                                .sum(),
                        )
                    }
                };
                *used.entry(kind).or_default() += count;
                Ok((kind, count))
            })
            .collect::<Result<Vec<_>, NativeError>>()?;
        if fits(&used, &budget) {
            return Self::upload_images(ctx, images);
        }
        let refs = materials
            .iter()
            .map(|m| m.maps.iter().flatten().map(|v| v.image).collect())
            .collect::<Vec<_>>();
        let groups = partition(&costs, &refs, &budget)?;
        let upload = |ids: Vec<usize>| {
            let selected = ids.iter().map(|&i| images[i]).collect::<Vec<_>>();
            let (mut page, receipt) = Self::upload_images(ctx, &selected)?;
            page.indices = Some(ids);
            Ok::<_, NativeError>((page, receipt))
        };
        let mut pages = groups.into_iter();
        let (_, ids) = pages.next().ok_or_else(|| invalid("missing atlas root"))?;
        let (mut root, mut receipt) = upload(ids)?;
        for (span, ids) in pages {
            receipt.wait()?;
            let (page, next) = upload(ids)?;
            root.segments.push((span, page.into()));
            receipt = next;
        }
        Ok((root, receipt))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_boundary_keeps_all_maps_of_a_material_and_repeats_shared_images() {
        let bc = Some(BlockFormat::Bc7);
        let budget = Capacity::from([(None, 4), (bc, 4)]);
        let plan = partition(
            &[(None, 4), (bc, 3), (bc, 2)],
            &[vec![0, 1], vec![1], vec![2]],
            &budget,
        )
        .unwrap();
        assert_eq!(plan, [(0..2, vec![0, 1]), (2..3, vec![2])]);
        let plan = partition(
            &[(None, 2); 4],
            &[vec![1, 1, 0], vec![1], vec![2, 1], vec![3]],
            &budget,
        )
        .unwrap();
        assert_eq!(
            plan,
            [(0..2, vec![0, 1]), (2..3, vec![1, 2]), (3..4, vec![3])]
        );
        assert!(partition(&[(None, 3); 2], &[vec![0, 1]], &budget).is_err());
        assert!(partition(&[(None, 1)], &[vec![1]], &budget).is_err());
        assert_eq!(
            partition(&[], &[vec![]], &budget).unwrap(),
            [(0..1, vec![])]
        );
    }
}
