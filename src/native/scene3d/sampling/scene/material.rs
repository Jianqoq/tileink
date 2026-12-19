//! Material factors are retained independently from acceleration structures.
//! This pass evaluates parameters only. No rays, radiance or filtering history.
use super::{Layout, NativeError, Result, SamplingDevice, invalid};
use crate::native::runtime::buffer::Buffer;
use crate::{
    NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline, scene3d::pbr,
};
/// Full retains all 16 tiles. Core evaluates only base, metal/rough,
/// perturbed normal and identity. A positive red channel requests work.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum MaterialOutput {
    #[default]
    Full,
    Core,
}
#[expect(
    clippy::struct_excessive_bools,
    reason = "Volume, transmission, lobe and texture specialization have independent proofs."
)]
pub(super) struct Evaluation {
    output: Option<MaterialPass>,
    table: Buffer,
    data: Vec<u8>,
    images: Vec<NativeTexture>,
    pub has_solids: bool,
    pub has_transmission: bool,
    pub has_glass: bool,
    pub standard: bool,
    pub base_map_only: bool,
    pub solid_rows: Vec<bool>,
}
// Path transport fetches its own per-hit attributes. Only consumers of
// screen-space material signals need this pass and the preceding surfaces.
struct MaterialPass {
    mask: Option<NativeTexture>,
    image: NativeTexture,
    kernel: ShaderPipeline,
}
impl Evaluation {
    /// Match the actual encoded palette and texture identities. An atlas can
    /// retain its first page across an edit to a different streamed segment.
    pub(super) fn matches(&self, atlas: &pbr::Atlas, materials: &[pbr::Material]) -> Result<bool> {
        let mut images = Vec::new();
        let mut data = &self.data[16..];
        for (i, m) in materials.iter().enumerate() {
            let row = atlas.query_material(i, m, &mut images)?;
            let Some(rest) = data.strip_prefix(bytemuck::cast_slice(&row)) else {
                return Ok(false);
            };
            data = rest;
        }
        Ok(data.is_empty()
            && images.len() == self.images.len()
            && images
                .iter()
                .zip(&self.images)
                .all(|(a, b)| std::rc::Rc::ptr_eq(&a.state, &b.state)))
    }
    pub fn new(
        device: &SamplingDevice,
        size: [u32; 2],
        atlas: &pbr::Atlas,
        materials: &[pbr::Material],
        output: Option<MaterialOutput>,
        mask: Option<&NativeTexture>,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let tiles = match output {
            Some(MaterialOutput::Core) => 2,
            Some(MaterialOutput::Full) => 4,
            None => 1,
        };
        if mask.is_some_and(|m| {
            m.size() != (size[0], size[1])
                || m.array
                || m.format != crate::ShaderTextureFormat::Rgba32Float
                || !m.context.shares_device(&device.context)
        }) {
            return Err(invalid("invalid material demand mask"));
        }
        if materials.is_empty()
            || size
                .iter()
                .any(|v| *v > device.context.capabilities().max_texture_dimension / tiles)
        {
            return Err(invalid("invalid material grid or empty palette"));
        }
        let mut images = Vec::new();
        let mut data = vec![0; 16];
        for (i, m) in materials.iter().enumerate() {
            let row = atlas.query_material(i, m, &mut images)?;
            data[0..4].copy_from_slice(&(row.len() as u32).to_ne_bytes());
            data.extend_from_slice(bytemuck::cast_slice(&row));
        }
        data[4..8].copy_from_slice(&(materials.len() as u32).to_ne_bytes());
        if images.len() > 14 {
            return Err(invalid(
                "material evaluation supports 14 distinct atlas pages",
            ));
        }
        let output = if output.is_some() {
            let mut code = super::super::resident::prelude(concat!(
                "\n// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/packing.hlsli"),
                include_str!("../../../../shaders/sampling/scene/maps.hlsli"),
                "\n",
                include_str!("../../../../shaders/surface.hlsli"),
                "\n",
                include_str!("../../../../shaders/sampling/scene/evaluate.hlsli"),
                include_str!("../../../../shaders/sampling/scene/material.hlsli")
            ));
            let mut inputs = vec!["raw_data", "visibility", "geo", "objects"];
            if tiles == 2 {
                code.insert_str(0, "#define CORE_ONLY 1\n");
            }
            if mask.is_some() {
                inputs.push("demand");
                code.insert_str(0, "#define DEMAND 1\n");
            }
            if !images.is_empty() {
                inputs.push("opacity_maps");
            }
            let kernel = super::super::restir::program::indexed_kernel(
                size,
                &inputs,
                &code,
                "",
                "if(all(p<settings.region.xy))evaluate_material(p);}",
                Layout {
                    meshes: 0,
                    masks: images.len() as u32,
                    ..Default::default()
                },
            )?;
            Some(MaterialPass {
                mask: mask.cloned(),
                image: super::super::resident::texture(device, size.map(|n| n * tiles))?,
                kernel,
            })
        } else {
            None
        };
        // Keep the allocation, never the contents. The next batch uploads
        // the complete new encoding in queue order before using the table.
        // Only an accepted submission can mark it initialized again.
        let table = if let Some(old) = previous.filter(|v| v.data.len() == data.len()) {
            old.table.state.initialized.set(false);
            old.table.clone()
        } else {
            Buffer::new(&device.context.adapter, data.len()).map_err(NativeError::Recording)?
        };
        let base_map_only = !images.is_empty()
            && materials
                .iter()
                .all(|m| m.shader.is_none() && m.maps[1..].iter().all(Option::is_none));
        Ok(Self {
            output,
            table,
            data,
            images,
            // Independent of the atlas size. Normal and base color maps,
            // specular/gloss workflow, glass and emission are still evaluated.
            standard: materials.iter().all(|m| {
                m.shader.is_none()
                    && m.clearcoat == 0.
                    && m.sheen == [0.; 3]
                    && m.anisotropy == 0.
                    && m.iridescence == 0.
                    && (m.diffuse_transmission == 0. || base_map_only)
                    && m.scatter_distance == f32::INFINITY
                    && (m.thickness == 0. || m.attenuation_distance == f32::INFINITY)
            }),
            has_solids: materials.iter().any(|m| m.thickness > 0.),
            has_glass: materials.iter().any(|m| m.transmission != 0.),
            base_map_only,
            has_transmission: materials
                .iter()
                .any(|m| m.transmission != 0. || m.diffuse_transmission != 0.),
            solid_rows: materials.iter().map(|m| m.thickness > 0.).collect(),
        })
    }
    pub fn image(&self) -> Option<&NativeTexture> {
        self.output.as_ref().map(|p| &p.image)
    }
    fn table(&self, b: &mut NativeShaderBatch) -> Result<Res> {
        let init = if self.table.state.initialized.get() {
            vec![]
        } else {
            vec![(0, self.data.as_slice())]
        };
        Ok(Res(b
            .batch
            .import_buffer(&self.table, &init)
            .map_err(NativeError::Recording)?))
    }
    fn pages(&self, b: &mut NativeShaderBatch) -> Result<Res> {
        let pages = self
            .images
            .iter()
            .map(|t| b.import_texture(t))
            .collect::<Result<Vec<_>>>()?;
        b.texture_table(&pages)
    }
    pub const fn pages_count(&self) -> u32 {
        self.images.len() as u32
    }
    pub fn append(&self, b: &mut NativeShaderBatch, args: &mut Vec<Res>) -> Result<()> {
        args.push(self.table(b)?);
        if !self.images.is_empty() {
            args.push(self.pages(b)?);
        }
        Ok(())
    }
    pub fn record(
        &self,
        b: &mut NativeShaderBatch,
        config: Res,
        hits: Res,
        surface: Res,
        objects: Res,
    ) -> Result<()> {
        let Some(output) = &self.output else {
            return Ok(());
        };
        let table = self.table(b)?;
        let mut args = vec![config, table, hits, surface, objects];
        if let Some(m) = &output.mask {
            args.push(b.import_texture(m)?);
        }
        if !self.images.is_empty() {
            args.push(self.pages(b)?);
        }
        args.push(b.overwrite_texture(&output.image)?);
        b.record(&output.kernel, &args)
    }
}

pub(super) const PATH_SURFACE: &str = concat!(
    "\n#define TI_PATH_SURFACE 1\n",
    include_str!("../../../../shaders/sampling/scene/differentials.hlsli"),
    include_str!("../../../../shaders/sampling/scene/attributes.hlsli"),
    include_str!("../../../../shaders/sampling/scene/maps.hlsli"),
    include_str!("../../../../shaders/surface.hlsli"),
    "\n",
    include_str!("../../../../shaders/sampling/scene/evaluate.hlsli"),
    include_str!("../../../../shaders/sampling/scene/path_surface.hlsli")
);

#[test]
fn edited_palette_reuploads_even_when_reusing_its_table() -> Result<()> {
    use std::rc::Rc;
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mut rows = [pbr::Material::default(), pbr::Material::default()];
    let make = |materials: &[pbr::Material], old: Option<&Evaluation>| {
        Evaluation::new(&d, [1, 1], &atlas, materials, None, None, old)
    };
    let first = make(&rows, None)?;
    let mut batch = NativeShaderBatch::new(&ctx);
    first.table(&mut batch)?;
    batch.submit()?.wait()?;
    assert!(first.table.state.initialized.get());
    rows[0].color[0] = 0.25;
    let edited = make(&rows, Some(&first))?;
    assert_ne!(first.data, edited.data);
    assert!(Rc::ptr_eq(&first.table.state, &edited.table.state));
    assert!(!edited.table.state.initialized.get());
    let mut abandoned = NativeShaderBatch::new(&ctx);
    edited.table(&mut abandoned)?;
    drop(abandoned);
    assert!(!edited.table.state.initialized.get());
    let smaller = make(&rows[..1], Some(&edited))?;
    assert!(!Rc::ptr_eq(&edited.table.state, &smaller.table.state));
    Ok(())
}
