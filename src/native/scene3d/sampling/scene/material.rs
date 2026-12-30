//! Material factors are retained independently from acceleration structures.
//! This pass evaluates parameters only. No rays, radiance or filtering history.
use super::{Layout, NativeError, Result, SamplingDevice, invalid};
use crate::native::runtime::buffer::Buffer;
use crate::{
    NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline, scene3d::pbr,
};
mod linear;
/// Full retains all 16 tiles. Core evaluates only base, metal/rough,
/// perturbed normal and identity. A positive red channel requests work.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum MaterialOutput {
    #[default]
    Full,
    Core,
}
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CausticMaterial {
    Off = 0,
    Rgb = 1,
    Abbe = 2,
    Clear = 4,
}
#[expect(
    clippy::struct_excessive_bools,
    reason = "Volume, transmission, lobe and texture specialization have independent proofs."
)]
pub(super) struct Evaluation {
    pub program: Option<std::rc::Rc<pbr::PointPathProgram>>,
    pub revision: std::rc::Rc<()>,
    // Changing emission invalidates light textures but leaves surface correspondence intact.
    pub surface_revision: std::rc::Rc<()>,
    output: Option<MaterialPass>,
    table: Buffer,
    data: Vec<u8>,
    images: Vec<NativeTexture>,
    linear: std::cell::OnceCell<Option<linear::Page>>,
    pub has_solids: bool,
    pub has_closed_volumes: bool,
    pub has_clear_glass: bool,
    pub rough_glass_rows: Vec<bool>,
    pub has_transmission: bool,
    pub has_glass: bool,
    pub has_dispersion: bool,
    pub has_thin_glass: bool,
    pub may_have_mirror: bool,
    pub may_have_delta_mirror: bool,
    pub standard: bool,
    pub simple_lobes: bool,
    pub no_scattering: bool,
    pub standard_linear: bool,
    pub base_map_only: bool,
    pub linear_maps: bool,
    pub point_maps: bool,
    pub point_color: bool,
    pub point_dielectric: bool,
    pub core_maps: bool,
    pub core_repeat: bool,
    pub linear_repeat: bool,
    /// No texture or material graph can turn the base into a delta.
    /// Only meaningful for standard, surface-only palettes.
    pub rough_base: bool,
    /// No graph or texture changes the white dielectric tint. Strength
    /// remains per material, as do base color and metalness.
    pub white_specular: bool,
    /// No hit can contribute local radiance, including unlit base color.
    pub dark_emission: bool,
    pub solid_rows: Vec<bool>,
    pub caustic_glass_rows: Vec<CausticMaterial>,
}
fn bind(b: &mut NativeShaderBatch, table: &Buffer, data: &[u8]) -> Result<Res> {
    let init = if table.state.initialized.get() {
        vec![]
    } else {
        vec![(0, data)]
    };
    Ok(Res(b
        .batch
        .import_buffer(table, &init)
        .map_err(NativeError::Recording)?))
}

// Path transport fetches its own per-hit attributes. Only consumers of
// screen-space material signals need this pass and the preceding surfaces.
struct MaterialPass {
    mask: Option<NativeTexture>,
    image: NativeTexture,
    kernel: ShaderPipeline,
}
// The base color and alpha paths share the same encoded atlas layout.
// The page pitch and each image's wrap period are independent.
pub(super) fn repeat_uv(rect: [f32; 4], tr: [f32; 4], cfg: [f32; 4]) -> bool {
    rect[0] < 16384. && tr == [0., 0., 1., 0.] && cfg[..3] == [1., 1., 0.]
}

// A mask and a color map store the page index in different fields.
// Both have to use the first UV set and an identity transform. The image
// dimensions need not be powers of two, even on a square block page.
pub(super) fn plain_repeat(tr: [f32; 4], cfg: [f32; 4]) -> bool {
    tr == [0., 0., 1., 0.] && cfg[..3] == [1., 1., 0.] && (cfg[3] as u32 & 255) % 18 == 4
}

fn repeated_core(row: &[[f32; 4]]) -> bool {
    [0, 1, 2, 4].into_iter().all(|slot| {
        let i = 16 + 4 * slot;
        let rect = row[i];
        let meta = row[i + 3];
        rect[2] == 0.
            || (plain_repeat(row[i + 1], row[i + 2])
                && (rect[0] < 16384.
                    || (meta[..2] == [4., 4.] && (meta[2] as u32).is_power_of_two())))
    })
}

// A fixed palette has no graph. Reuse its instruction space for the
// four map descriptors, 16 mip offsets per map and a presence mask.
// The unmodified header remains authoritative for edits and other passes.
const _: () = assert!(pbr::MATERIAL_HEADER == 96);
fn map_directory(row: &mut [[f32; 4]], page_size: impl Fn(usize) -> (u32, u32)) -> bool {
    let (header, directory) = row.split_at_mut(pbr::MATERIAL_HEADER);
    let mut mask = 0u32;
    for (channel, slot) in [0, 1, 2, 4].into_iter().enumerate() {
        let i = 16 + 4 * slot;
        let [x, y, w, h] = header[i].map(|v| v as u32);
        if w == 0 {
            continue;
        }
        let flags = header[i + 2][3] as u32;
        let meta = header[i + 3].map(|v| v as u32);
        if [x, w, h, flags].into_iter().any(|v| v > 0xffff) || h == 0 {
            return false;
        }
        // The shader addresses both atlas types in units of blocks.
        // RGBA pages use one texel per block and separate linear/sRGB tails.
        let compressed = x >= 16384;
        let (pitch, last, side, start) = if compressed {
            (meta[2], meta[3], 4, y)
        } else {
            let Some(page) = (flags >> 8).checked_sub(1) else {
                return false;
            };
            let (width, height) = page_size(page as usize);
            // All valid offsets on a single row are smaller than width.
            let pitch = if height == 1 {
                width.next_power_of_two()
            } else {
                width
            };
            (pitch, w.max(h).ilog2(), 1, x + y * width)
        };
        if !pitch.is_power_of_two() || pitch > 0xffff || last >= 16 {
            return false;
        }
        mask |= 1 << channel;
        directory[channel] = [
            x | (flags << 16),
            start,
            w | (h << 16),
            pitch | (last << 16),
        ]
        .map(f32::from_bits);
        let mut offset = start;
        for level in 0..=last as usize {
            if !compressed && level == 1 {
                let spec_gloss = header[1][3] as u32 & 8 != 0;
                let srgb = slot == 0 || slot == 4 || (slot == 1 && spec_gloss);
                let k = 2 * usize::from(srgb);
                offset = meta[k] + meta[k + 1] * pitch;
            }
            directory[4 + 4 * channel + level / 4][level % 4] = f32::from_bits(offset);
            offset += (w >> level).max(1).div_ceil(side) * (h >> level).max(1).div_ceil(side);
        }
    }
    directory[20][0] = f32::from_bits(mask);
    true
}

#[test]
fn core_repeat_directory_preserves_channels_and_narrow_block_mips() {
    let mut row = [[0.; 4]; 120];
    row[20] = [16392., 25., 63., 5.];
    row[22][3] = 14. * 256. + 58.;
    row[23] = [4., 4., 1024., 5.];
    row[32] = [15., 3., 101., 92.];
    row[34][3] = 256. + 4.;
    let header = row[..96].to_vec();
    assert!(map_directory(&mut row, |_| (256, 128)));
    assert_eq!(&row[..96], &header);
    assert_eq!(row[116][0].to_bits(), 0b1010);
    assert_eq!(
        row[97].map(f32::to_bits),
        [16392 | (3642 << 16), 25, 63 | (5 << 16), 1024 | (5 << 16)]
    );
    assert_eq!(row[104].map(f32::to_bits), [25, 57, 65, 69]);
    assert_eq!(row[105].map(f32::to_bits), [71, 72, 0, 0]);
    assert_eq!(row[99][2].to_bits(), 101 | (92 << 16));
    row[23][3] = 16.;
    assert!(!map_directory(&mut row, |_| (256, 128)));
    row[23][3] = 5.;
    row[32][2] = 65536.;
    assert!(!map_directory(&mut row, |_| (256, 128)));
}

#[test]
fn core_repeat_directory_tracks_rgba_page_pitch_and_color_space() {
    let mut row = [[0.; 4]; 120];
    for slot in [0, 1, 2, 4] {
        let i = 16 + 4 * slot;
        row[i] = [13., 1., 9., 2.];
        row[i + 2][3] = 2. * 256. + 58.;
        row[i + 3] = [15., 3., 6., 4.];
    }
    let size = |page| {
        assert_eq!(page, 1);
        (16, 8)
    };
    assert!(map_directory(&mut row, size));
    assert_eq!(row[96][1].to_bits(), 29);
    assert_eq!(row[96][3].to_bits(), 16 | (3 << 16));
    assert_eq!(row[100].map(f32::to_bits), [29, 70, 74, 76]);
    assert_eq!(row[104].map(f32::to_bits), [29, 63, 67, 69]);
    assert_eq!(row[108], row[104]);
    assert_eq!(row[112], row[100]);
    row[1][3] = 8.;
    assert!(map_directory(&mut row, size));
    assert_eq!(row[104], row[100]);
    assert!(!map_directory(&mut row, |_| (17, 8)));
    row[16] = [10., 0., 1., 1.];
    for slot in [1, 2, 4] {
        row[16 + 4 * slot] = [0.; 4];
    }
    assert!(map_directory(&mut row, |_| (11, 1)));
    assert_eq!(row[96][3].to_bits(), 16);
    assert_eq!(row[100][0].to_bits(), 10);
}

#[test]
fn core_repeat_checks_each_bound_slot_and_block_layout() {
    let mut row = [[0.; 4]; 36];
    for slot in [0, 1, 2, 4] {
        let i = 16 + slot * 4;
        row[i] = [16384., 37., 333., 127.];
        row[i + 1] = [0., 0., 1., 0.];
        row[i + 2] = [1., 1., 0., 256. + 58.];
        row[i + 3] = [4., 4., 256., 4.];
        assert!(repeated_core(&row));
        for (field, axis, value) in [
            (1, 0, 0.25),
            (1, 2, -1.),
            (2, 2, 1.),
            (2, 3, 256. + 57.),
            (3, 0, 8.),
            (3, 1, 8.),
            (3, 2, 192.),
        ] {
            let mut altered = row;
            altered[i + field][axis] = value;
            assert!(!repeated_core(&altered));
        }
        row[i][0] = 100.;
        row[i + 3] = [13., 7., 88., 9.];
        assert!(repeated_core(&row));
    }
}

fn linear_base(row: &[[f32; 4]]) -> bool {
    // An absent map contributes white. Otherwise require atlas slot 1,
    // repeat in both axes (1 + 3), linear magnification and linear minification.
    row[16][2] == 0.
        || (repeat_uv(row[16], row[17], row[18])
            && row[18][3] == 256. + 4. + 18. * f32::from(pbr::Minification::Linear as u8))
}

// The compact decoder fetches only these four slots. Material maps
// with a mip filter still require continuation derivatives.
fn core_maps(m: &pbr::Material) -> bool {
    use pbr::{Minification, Slot};
    m.shader.is_none()
        && m.maps.iter().enumerate().all(|(i, map)| {
            let Some(texture) = map else { return true };
            if texture.nearest {
                return false;
            }
            match texture.minification {
                Minification::Linear => [Slot::Base, Slot::Surface, Slot::Normal, Slot::Emissive]
                    .iter()
                    .any(|&slot| i == slot as usize),
                Minification::LinearMipNearest => [Slot::Base, Slot::Surface, Slot::Normal]
                    .iter()
                    .any(|&slot| i == slot as usize),
                _ => false,
            }
        })
}
// No derivatives or mip offsets are consumed when both filters select
// the nearest texel at level zero. Validate every slot on both faces.
fn point_core(m: &pbr::Material) -> bool {
    use pbr::{Minification, Slot};
    m.shader.is_none()
        && m.maps.iter().enumerate().all(|(i, map)| {
            map.is_none_or(|texture| {
                texture.nearest
                    && matches!(texture.minification, Minification::Nearest)
                    && [Slot::Base, Slot::Surface, Slot::Normal, Slot::Emissive]
                        .iter()
                        .any(|&slot| i == slot as usize)
            })
        })
}

fn point_color(row: &[[f32; 4]], size: [u32; 2]) -> bool {
    // Both active colors use the same whole page and coordinates. The
    // material may still supply a constant emission without a texture.
    let base = &row[16..20];
    let emissive = &row[32..36];
    base[0] == [0., 0., size[0] as f32, size[1] as f32]
        && repeat_uv(base[0], base[1], base[2])
        && base[2][3] == 256. + 9.
        && row[20][2] == 0.
        && row[24][2] == 0.
        && (emissive[0][2] == 0. || emissive == base)
}

#[test]
fn point_atlas_requires_level_zero_and_matching_color_coordinates() {
    use crate::scene3d::AddressMode;
    use pbr::{Minification, Slot};
    let mut material = pbr::Material::default();
    let map = pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Clamp; 2],
        nearest: true,
        minification: Minification::Nearest,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    };
    material.maps[Slot::Base as usize] = Some(map);
    material.maps[Slot::Emissive as usize] = Some(map);
    assert!(point_core(&material));
    for altered in [
        pbr::Map {
            nearest: false,
            ..map
        },
        pbr::Map {
            minification: Minification::NearestMipNearest,
            ..map
        },
        pbr::Map {
            minification: Minification::Linear,
            ..map
        },
    ] {
        material.maps[Slot::Normal as usize] = Some(altered);
        assert!(!point_core(&material));
    }
    material.maps[Slot::Normal as usize] = Some(map);
    assert!(point_core(&material));
    material.maps[Slot::Occlusion as usize] = Some(map);
    assert!(!point_core(&material));

    let mut row = [[0.; 4]; pbr::MATERIAL_HEADER];
    row[16] = [0., 0., 19., 13.];
    row[17] = [0., 0., 1., 0.];
    row[18] = [1., 1., 0., 265.];
    assert!(point_color(&row, [19, 13]));
    row.copy_within(16..20, 32);
    assert!(point_color(&row, [19, 13]));
    assert!(!point_color(&row, [20, 13]));
    for (field, axis, value) in [
        (16, 0, 1.),
        (17, 1, 0.25),
        (18, 2, 1.),
        (18, 3, 269.),
        (20, 2, 19.),
        (24, 2, 19.),
        (32, 3, 12.),
        (33, 0, 0.5),
        (34, 2, 1.),
        (34, 3, 521.),
    ] {
        let mut changed = row;
        changed[field][axis] = value;
        assert!(!point_color(&changed, [19, 13]), "field {field}[{axis}]");
    }
}

fn linear_maps(m: &pbr::Material) -> bool {
    m.shader.is_none()
        && m.maps
            .iter()
            .flatten()
            .all(|map| !map.nearest && matches!(map.minification, pbr::Minification::Linear))
}

#[test]
fn linear_maps_require_matching_filters_on_every_slot() {
    use crate::scene3d::AddressMode;
    let mut m = pbr::Material::default();
    let map = pbr::Map {
        image: 0,
        uv: 1,
        address: [AddressMode::Repeat, AddressMode::Clamp],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.5, -0.25],
        scale: [2., 0.5],
        rotation: 0.25,
    };
    m.maps[pbr::Slot::Normal as usize] = Some(map);
    assert!(linear_maps(&m));
    m.maps[pbr::Slot::Emissive as usize] = Some(map);
    assert!(core_maps(&m));
    let mip = pbr::Map {
        minification: pbr::Minification::LinearMipNearest,
        ..map
    };
    let normal = pbr::Slot::Normal as usize;
    m.maps[normal] = Some(mip);
    assert!(core_maps(&m));
    assert!(!linear_maps(&m));
    for other in [pbr::Slot::Surface, pbr::Slot::Base, pbr::Slot::Emissive] {
        let saved = m.maps[other as usize].replace(mip);
        assert_eq!(
            core_maps(&m),
            other as usize != pbr::Slot::Emissive as usize
        );
        m.maps[other as usize] = saved;
    }
    m.maps[normal] = Some(pbr::Map {
        nearest: true,
        ..mip
    });
    assert!(!core_maps(&m));
    m.maps[normal] = Some(pbr::Map {
        minification: pbr::Minification::LinearMipLinear,
        ..mip
    });
    assert!(!core_maps(&m));
    m.maps[normal] = Some(map);
    let slot = pbr::Slot::Transmission as usize;
    m.maps[slot] = Some(pbr::Map {
        nearest: true,
        ..map
    });
    assert!(!linear_maps(&m));
    m.maps[slot] = Some(pbr::Map {
        minification: pbr::Minification::LinearMipLinear,
        ..map
    });
    assert!(!linear_maps(&m));
    m.maps[slot] = Some(map);
    assert!(!core_maps(&m));
    assert!(linear_maps(&m));
}

#[test]
fn fixed_base_rejects_mips_transforms_and_other_pages() {
    let mut row = [[0.; 4]; 19];
    assert!(linear_base(&row));
    row[16] = [3., 7., 250., 127.];
    row[17] = [0., 0., 1., 0.];
    row[18] = [1., 1., 0., 278.];
    assert!(linear_base(&row));
    for (i, j, value) in [
        (16, 0, 16384.), // block compression
        (17, 0, 1.),
        (18, 0, 2.),
        (18, 2, 1.),   // UV1
        (18, 3, 277.), // clamp
        (18, 3, 287.), // nearest magnification
        (18, 3, 260.), // nearest minification
        (18, 3, 350.), // mip filtering
        (18, 3, 534.), // different atlas
    ] {
        let mut edited = row;
        edited[i][j] = value;
        assert!(!linear_base(&edited));
    }
}

// ti_evaluate consumes the specular/glossiness tint when reconstructing
// base color and metallic weight. Only the residual dielectric RGB is white.
// The intensity in the fourth component is independent of this proof.
fn white_specular_factor(m: &pbr::Material) -> bool {
    m.shader.is_none()
        && m.maps[pbr::Slot::SpecularColor as usize].is_none()
        && (m.workflow == pbr::Workflow::SpecularGlossiness || m.specular_color == [1.; 3])
}

// A zero factor alone does not rule out a reassignment from a graph
// or the specular/gloss conversion. Check both sides of the palette.
fn plain_dielectric(m: &pbr::Material) -> bool {
    m.workflow == pbr::Workflow::MetallicRoughness && m.metallic == 0. && white_specular_factor(m)
}

#[test]
fn point_atlas_requires_uniform_dielectric_workflow() {
    let mut m = pbr::Material {
        metallic: 0.,
        transmission: 1.,
        ..Default::default()
    };
    assert!(plain_dielectric(&m));
    m.metallic = f32::MIN_POSITIVE;
    assert!(!plain_dielectric(&m));
    m.metallic = 0.;
    m.specular_color[0] = 0.5;
    assert!(!plain_dielectric(&m));
    m.specular_color = [1.; 3];
    m.workflow = pbr::Workflow::SpecularGlossiness;
    assert!(!plain_dielectric(&m));
    m.workflow = pbr::Workflow::Unlit;
    assert!(!plain_dielectric(&m));
}

#[test]
fn white_specular_depends_on_the_evaluated_workflow() {
    let mut m = pbr::Material {
        specular: 0.3,
        ..Default::default()
    };
    assert!(white_specular_factor(&m));
    m.specular_color = [0.45, 0.6, 1.];
    assert!(!white_specular_factor(&m));
    m.workflow = pbr::Workflow::SpecularGlossiness;
    assert!(white_specular_factor(&m));
    m.maps[pbr::Slot::SpecularColor as usize] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [crate::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    assert!(!white_specular_factor(&m));
}

fn dark_surface(m: &pbr::Material) -> bool {
    m.workflow != pbr::Workflow::Unlit && m.emissive == [0.; 3] && m.shader.is_none()
}

#[test]
fn unlit_bases_and_emitters_are_not_terminal_blockers() {
    let mut m = pbr::Material {
        transmission: 1.,
        ..Default::default()
    };
    assert!(dark_surface(&m));
    m.workflow = pbr::Workflow::Unlit;
    assert!(!dark_surface(&m));
    m.workflow = pbr::Workflow::MetallicRoughness;
    m.emissive = [0., f32::MIN_POSITIVE, 0.];
    assert!(!dark_surface(&m));
}

fn rough_reflector(m: &pbr::Material) -> bool {
    m.workflow == pbr::Workflow::MetallicRoughness
        && m.roughness >= f32::MIN_POSITIVE
        && m.transmission == 0.
}

#[test]
fn rough_reflector_allows_diffuse_transmission_but_not_specular_events() {
    let mut m = pbr::Material {
        diffuse_transmission: 0.6,
        ..Default::default()
    };
    assert!(rough_reflector(&m));
    m.roughness = 0.;
    assert!(!rough_reflector(&m));
    m.roughness = 0.5;
    m.transmission = 1.;
    assert!(!rough_reflector(&m));
    m.transmission = 0.;
    m.workflow = pbr::Workflow::SpecularGlossiness;
    assert!(!rough_reflector(&m));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native::scene3d) enum PaletteChange {
    Unchanged,
    Emission,
    Surface,
}

impl Evaluation {
    /// Compare the actual encoded palette and texture identities. An atlas can
    /// retain its first page across an edit to a different streamed segment.
    pub(super) fn change(
        &self,
        atlas: &pbr::Atlas,
        materials: &[pbr::Material],
    ) -> Result<PaletteChange> {
        match (&atlas.program, &self.program) {
            (None, None) => {}
            (Some(a), Some(b)) if std::rc::Rc::ptr_eq(a, b) => {}
            _ => return Ok(PaletteChange::Surface),
        }
        let mut images = Vec::new();
        let mut data = &self.data[16..];
        let mut change = PaletteChange::Unchanged;
        for (i, m) in materials.iter().enumerate() {
            let row = atlas.query_material(i, m, &mut images)?;
            let Some((cached, rest)) = data.split_at_checked(std::mem::size_of_val(row.as_slice()))
            else {
                return Ok(PaletteChange::Surface);
            };
            // The directory is derived entirely from the fixed header.
            // Graph materials additionally compare every instruction.
            let count = if m.shader.is_none() {
                pbr::MATERIAL_HEADER
            } else {
                row.len()
            };
            let current: &[u8] = bytemuck::cast_slice(&row[..count]);
            if !cached.starts_with(current) {
                // Only RGB and strength may differ. UVs, maps, graph code and
                // all BSDF parameters remain part of the compatibility check.
                let start = pbr::EMISSION_ROW * size_of::<[f32; 4]>();
                let end = start + size_of::<[f32; 4]>();
                if cached[..start] != current[..start]
                    || cached[end..current.len()] != current[end..]
                {
                    return Ok(PaletteChange::Surface);
                }
                change = PaletteChange::Emission;
            }
            data = rest;
        }
        if let Some(page) = atlas.program.as_ref().and_then(|p| p.lookup.as_ref()) {
            images.push(page.clone());
        }
        if data.is_empty()
            && images.len() == self.images.len()
            && images
                .iter()
                .zip(&self.images)
                .all(|(a, b)| std::rc::Rc::ptr_eq(&a.state, &b.state))
        {
            Ok(change)
        } else {
            Ok(PaletteChange::Surface)
        }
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
        let mut linear_repeat = true;
        let core_palette = materials.iter().all(core_maps);
        let mut core_repeat = core_palette;
        let mut shared_color = materials.iter().all(point_core);
        let point_palette = shared_color;
        let mut white_specular = true;
        for (i, m) in materials.iter().enumerate() {
            let mut row = atlas.query_material(i, m, &mut images)?;
            shared_color &= images.len() == 1 && point_color(&row, images[0].size);
            linear_repeat &= linear_base(&row);
            core_repeat = core_repeat
                && repeated_core(&row)
                && map_directory(&mut row, |page| images[page].size());
            white_specular &= white_specular_factor(m);
            data[0..4].copy_from_slice(&(row.len() as u32).to_ne_bytes());
            data.extend_from_slice(bytemuck::cast_slice(&row));
        }
        data[4..8].copy_from_slice(&(materials.len() as u32).to_ne_bytes());
        if let Some(program) = &atlas.program {
            if !shared_color
                || materials
                    .iter()
                    .any(|m| m.thickness > 0. && !m.open_interface)
            {
                return Err(invalid(
                    "point path programs require a shared point color atlas without closed media",
                ));
            }
            if let Some(page) = &program.lookup {
                images.push(page.clone());
            }
        }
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
            let kernel = super::super::program::indexed_kernel(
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
        let base_map_only = atlas.program.is_none()
            && !images.is_empty()
            && materials
                .iter()
                .all(|m| m.shader.is_none() && m.maps[1..].iter().all(Option::is_none));
        let linear_repeat = base_map_only
            && linear_repeat
            && images.len() == 1
            && images[0].size[0].is_power_of_two();
        let dark_emission =
            (images.is_empty() || base_map_only) && materials.iter().all(dark_surface);
        let point_maps = !images.is_empty() && !base_map_only && point_palette;
        let core_maps = (!images.is_empty() && !base_map_only && core_palette) || point_maps;
        let linear_maps = !images.is_empty() && !base_map_only && materials.iter().all(linear_maps);
        // Maps modulate these lobes but cannot turn on a zero factor.
        // The linear-map and base-map kernels both retain diffuse transmission.
        let simple_lobes = materials.iter().all(|m| {
            m.shader.is_none()
                && m.clearcoat == 0.
                && m.sheen == [0.; 3]
                && m.anisotropy == 0.
                && m.iridescence == 0.
        });
        // A clear absorbing solid can still refract, attenuate and nest.
        // Do not use the surface-only or standard proof for this case.
        let no_scattering = materials
            .iter()
            .all(|m| m.scatter_distance == f32::INFINITY);
        let simple = simple_lobes
            && no_scattering
            && materials
                .iter()
                .all(|m| m.thickness == 0. || m.attenuation_distance == f32::INFINITY);
        let clear_glass = |m: &pbr::Material| {
            m.thickness > 0.
                && !m.open_interface
                && m.transmission > 0.
                && m.scatter_distance == f32::INFINITY
                && (m.roughness == 0.
                    || m.maps[pbr::Slot::Surface as usize].is_some()
                    || m.shader.is_some())
        };
        Ok(Self {
            program: atlas.program.clone(),
            revision: std::rc::Rc::new(()),
            surface_revision: std::rc::Rc::new(()),
            output,
            linear_repeat,
            linear: std::cell::OnceCell::new(),
            table,
            data,
            images,
            // Independent of the atlas size. Normal and base color maps,
            // specular/gloss workflow, glass and emission are still evaluated.
            standard: simple
                && (base_map_only || materials.iter().all(|m| m.diffuse_transmission == 0.)),
            standard_linear: simple && linear_maps,
            simple_lobes,
            no_scattering,
            has_solids: materials.iter().any(|m| m.thickness > 0.),
            has_closed_volumes: materials
                .iter()
                .any(|m| m.thickness > 0. && !m.open_interface),
            has_clear_glass: materials.iter().any(clear_glass),
            rough_glass_rows: materials
                .iter()
                .map(|m| {
                    m.thickness > 0.
                        && !m.open_interface
                        && m.transmission > 0.
                        && (m.roughness > 0.
                            || m.maps[pbr::Slot::Surface as usize].is_some()
                            || m.shader.is_some())
                })
                .collect(),
            has_glass: materials.iter().any(|m| m.transmission != 0.),
            has_dispersion: materials
                .iter()
                .any(|m| m.dispersion_code() != 0. && m.thickness > 0.),
            // Textures may lower roughness. Only rule out a surface if
            // its metalness cannot reach one after material evaluation.
            may_have_mirror: materials
                .iter()
                .any(|m| m.metallic >= 1. || m.shader.is_some()),
            may_have_delta_mirror: materials.iter().any(|m| {
                m.shader.is_some()
                    || m.metallic >= 1.
                        && (m.roughness == 0. || m.maps[pbr::Slot::Surface as usize].is_some())
            }),
            has_thin_glass: materials
                .iter()
                .any(|m| m.transmission > 0. && m.thickness == 0.),
            rough_base: base_map_only && materials.iter().all(rough_reflector),
            white_specular: atlas.program.is_none()
                && (base_map_only || core_maps)
                && white_specular,
            dark_emission,
            base_map_only,
            linear_maps,
            point_maps,
            point_color: point_maps && shared_color,
            // Applies to the input atlas before the optional hit program.
            // The program can still supply a metallic factor per texel.
            point_dielectric: point_maps && shared_color && materials.iter().all(plain_dielectric),
            core_maps,
            core_repeat: core_maps && core_repeat,
            has_transmission: materials
                .iter()
                .any(|m| m.transmission != 0. || m.diffuse_transmission != 0.),
            solid_rows: materials.iter().map(|m| m.thickness > 0.).collect(),
            caustic_glass_rows: materials
                .iter()
                .map(|m| {
                    if !clear_glass(m) {
                        CausticMaterial::Off
                    } else {
                        let code = m.dispersion_code();
                        if code < 0. {
                            CausticMaterial::Abbe
                        } else if code > 0. {
                            CausticMaterial::Rgb
                        } else {
                            CausticMaterial::Clear
                        }
                    }
                })
                .collect(),
        })
    }
    pub fn image(&self) -> Option<&NativeTexture> {
        self.output.as_ref().map(|p| &p.image)
    }
    fn table(&self, b: &mut NativeShaderBatch) -> Result<Res> {
        bind(b, &self.table, &self.data)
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
