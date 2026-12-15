//! Prepared on the scene worker. The low tier owns only its mip tail.
//! Never change the resolution underneath another cell sharing this model.
use super::{MaterialImage, extent};
use crate::asset::Model;
use anyhow::{Context, Result, ensure};
use tileink::scene3d::pbr::{Slot, Workflow, reduce_rgba8};

impl MaterialImage {
    fn bounded(&self, edge: u32, color: bool) -> Result<Self> {
        if self.size.into_iter().max().unwrap() <= edge {
            return Ok(self.clone());
        }
        let mut index = 0;
        while extent(self.size, index).iter().any(|&n| n > edge) {
            index += 1;
        }
        let size = extent(self.size, index);
        // Keep precomputed compressed blocks. Basis fallback transcoders
        // index from mip zero, so materialize only the requested RGBA mip.
        if index < self.levels.len() && self.basis.is_none() {
            return Ok(Self {
                size,
                format: self.format,
                levels: self.levels[index..].to_vec().into(),
                basis: None,
            });
        }
        let start = index.min(self.levels.len() - 1);
        let mut pixels = self.rgba8(start)?.into_raw();
        for level in start..index {
            pixels = reduce_rgba8(&pixels, extent(self.size, level), color)
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        }
        Ok(Self {
            size,
            format: None,
            levels: [pixels].into(),
            basis: None,
        })
    }
}
impl Model {
    /// Reduce atlas inputs before publication. If a source is sampled as
    /// both a colour and a data map, each receives its own filtered mip.
    pub fn limit_textures(&mut self, edge: u32) -> Result<()> {
        ensure!((1..=8192).contains(&edge), "invalid texture limit");
        let mut uses = vec![[None; 2]; self.images.len()];
        let mut images = Vec::new();
        let mut materials = self.materials.clone();
        for m in &mut materials {
            for (slot, map) in m.maps.iter_mut().enumerate() {
                let Some(map) = map else { continue };
                let src = self
                    .images
                    .get(map.image)
                    .context("invalid material image")?;
                let color = [
                    Slot::Base,
                    Slot::Emissive,
                    Slot::SpecularColor,
                    Slot::SheenColor,
                    Slot::DiffuseTransmissionColor,
                ]
                .iter()
                .any(|s| slot == *s as usize)
                    || (slot == Slot::Surface as usize
                        && m.workflow == Workflow::SpecularGlossiness);
                let split = color && src.size.iter().any(|&v| v > edge);
                let dst = &mut uses[map.image][usize::from(split)];
                map.image = if let Some(index) = *dst {
                    index
                } else {
                    let i = images.len();
                    images.push(src.bounded(edge, color)?);
                    *dst = Some(i);
                    i
                };
            }
        }
        self.images = images;
        self.materials = materials;
        Ok(())
    }
}

#[test]
fn streamed_color_and_data_use_distinct_linear_averages() {
    use tileink::scene3d::{
        AddressMode,
        pbr::{Map, Material},
    };
    let source = MaterialImage::from(
        image::RgbaImage::from_raw(2, 1, vec![0; 4].into_iter().chain([255; 4]).collect()).unwrap(),
    );
    let mut m = Material::default();
    for s in [Slot::Base, Slot::Occlusion] {
        m.maps[s as usize] = Some(Map {
            image: 0,
            uv: 0,
            address: [AddressMode::Repeat; 2],
            nearest: false,
            minification: Default::default(),
            offset: [0.; 2],
            scale: [1.; 2],
            rotation: 0.,
        });
    }
    let mut model = Model {
        images: vec![source.clone()],
        materials: vec![m],
        ..Default::default()
    };
    assert!(model.limit_textures(0).is_err());
    model.limit_textures(1).unwrap();
    assert_eq!(model.images.len(), 2);
    assert_eq!(model.images[0].levels[0], [188, 188, 188, 128]);
    assert_eq!(model.images[1].levels[0], [128; 4]);
    assert_eq!(source.size(), [2, 1]);
}
