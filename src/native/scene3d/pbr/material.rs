//! GPU-independent surface parameters. Colors and scalar factors are linear.
//! Only color slots are decoded from sRGB, before filtering.
use super::{AddressMode, NativeError, invalid};

#[derive(Clone, Copy, Debug, Default)]
#[repr(u8)]
pub enum Minification {
    Nearest,
    Linear,
    NearestMipNearest,
    LinearMipNearest,
    NearestMipLinear,
    #[default]
    LinearMipLinear,
}

#[derive(Clone, Copy, Debug)]
pub struct Map {
    pub image: usize,
    pub uv: u8,
    pub address: [AddressMode; 2],
    pub nearest: bool,
    pub minification: Minification,
    pub offset: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
}

#[repr(usize)]
#[derive(Clone, Copy, Debug)]
pub enum Slot {
    Base,
    Surface,
    Normal,
    Occlusion,
    Emissive,
    Specular,
    SpecularColor,
    Coat,
    CoatRoughness,
    CoatNormal,
    SheenColor,
    SheenRoughness,
    Anisotropy,
    Iridescence,
    FilmThickness,
    Transmission,
    Thickness,
    Retroreflection,
    DiffuseTransmission,
    DiffuseTransmissionColor,
}
const SLOTS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Workflow {
    MetallicRoughness,
    SpecularGlossiness,
    /// Glass BSDF as authored in Cycles (D91). The IOR is relative
    /// across the face. The camera BSDF weights transmission by Fresnel
    /// without the radiance index-squared conversion. Set transmission
    /// and thickness as for other glass. The default workflow uses
    /// absolute medium indices and radiance transport.
    GlassBsdf,
    Unlit,
}

/// Which stable branch supplies depth and motion to RTXPT-style RR.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Deserialize))]
#[repr(u8)]
pub enum DominantBounce {
    /// Prefer transmission through glass and reflection on pure mirrors.
    #[default]
    Auto,
    /// Stay on the surface at a split. A unique ideal mirror can still
    /// replace the primary surface unless motion is blocked or excluded.
    Surface,
    Reflection,
    Transmission,
}

/// Stop virtual motion at a curved interface without changing its optical BSDF.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Deserialize))]
#[repr(u8)]
pub enum MotionBlock {
    #[default]
    Off,
    AutoLow,
    AutoHigh,
    Full,
}

/// Per-material path decomposition. Ignored by all other denoisers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Deserialize))]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), serde(default))]
pub struct RtxptGuides {
    pub dominant: DominantBounce,
    pub block_motion: MotionBlock,
    pub exclude: bool,
}

impl RtxptGuides {
    // Bits 5..9 only guide reconstruction. Bit 10 selects Glass BSDF.
    const fn flags(self) -> u16 {
        ((self.dominant as u16) << 5)
            | ((self.block_motion as u16) << 7)
            | ((self.exclude as u16) << 9)
    }
}

/// Which path segments can intersect instances of this material. This affects
/// managed path tracing, independently of rasterization and raw ray queries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RayVisibility {
    #[default]
    All,
    /// Hide the physical object from the lens while retaining it for
    /// reflection, transmission, indirect transport and shadows.
    Secondary,
    /// View-relative geometry visible to the lens alone. Emission is visible
    /// on the object without registering a light source in the world.
    CameraOnly,
}

#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent surface and shadow properties"
)]
pub struct Material {
    pub rtxpt: RtxptGuides,
    /// Ignore this surface only for direct-light visibility queries.
    /// Opt-in artistic approximation for covers. It can bias glass lighting.
    pub exclude_from_nee: bool,
    pub ray_visibility: RayVisibility,
    pub color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub cutoff: Option<f32>,
    pub blend: bool,
    pub double_sided: bool,
    pub workflow: Workflow,
    /// Log2 LOD offset for minifying mipmapped material textures. Zero preserves the geometric footprint.
    pub texture_lod_bias: f32,
    pub normal_scale: f32,
    pub occlusion: f32,
    pub emissive: [f32; 3],
    pub emissive_strength: f32,
    /// Restrict path-traced emission to the front hemisphere, including
    /// for double-sided sheets. Does not cull the back of the surface.
    pub front_emission_only: bool,
    pub ior: f32,
    pub specular: f32,
    pub specular_color: [f32; 3],
    pub clearcoat: f32,
    pub coat_roughness: f32,
    pub coat_normal_scale: f32,
    pub sheen: [f32; 3],
    pub sheen_roughness: f32,
    pub anisotropy: f32,
    pub rotation: f32,
    pub iridescence: f32,
    pub film_ior: f32,
    pub film_nm: [f32; 2],
    pub transmission: f32,
    pub thickness: f32,
    /// A single oriented refractive boundary with no enclosed volume.
    /// Positive thickness enables refraction. The front faces the exterior.
    pub open_interface: bool,
    pub attenuation_color: [f32; 3],
    pub attenuation_distance: f32,
    /// Half the blue-to-red refractive index difference for solid
    /// transmission. Red, green and blue use IOR - spread, IOR, IOR + spread.
    /// Leave this zero when specifying a physical Abbe number.
    pub dispersion: f32,
    /// Effective Abbe number of a dispersive solid, with IOR specified
    /// at the Fraunhofer d line. Lower numbers separate the colors more.
    /// The renderer uses three D65-weighted Cauchy indices (D100).
    pub abbe_number: Option<f32>,
    pub retroreflection: f32,
    pub diffuse_transmission: f32,
    /// Linear tint multiplying the base color of the back-facing diffuse
    /// lobe. White preserves the front-side color (see D80 in research credits).
    pub diffuse_color: [f32; 3],
    /// Single-scattering albedo at a sampled medium collision. A white
    /// albedo scatters without absorption at collisions. Independent
    /// Beer absorption still uses attenuation_color and attenuation_distance.
    pub scatter_color: [f32; 3],
    /// Mean free path between collisions, in world metres.
    pub scatter_distance: f32,
    pub maps: [Option<Map>; SLOTS],
    pub shader: Option<std::sync::Arc<super::graph::Graph>>,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            rtxpt: RtxptGuides::default(),
            exclude_from_nee: false,
            ray_visibility: RayVisibility::All,
            color: [1.; 4],
            metallic: 1.,
            roughness: 1.,
            cutoff: None,
            blend: false,
            double_sided: false,
            workflow: Workflow::MetallicRoughness,
            texture_lod_bias: 0.,
            normal_scale: 1.,
            occlusion: 1.,
            emissive: [0.; 3],
            emissive_strength: 1.,
            front_emission_only: false,
            ior: 1.5,
            specular: 1.,
            specular_color: [1.; 3],
            clearcoat: 0.,
            coat_roughness: 0.,
            coat_normal_scale: 1.,
            sheen: [0.; 3],
            sheen_roughness: 0.,
            anisotropy: 0.,
            rotation: 0.,
            iridescence: 0.,
            film_ior: 1.3,
            film_nm: [100., 400.],
            transmission: 0.,
            thickness: 0.,
            open_interface: false,
            attenuation_color: [1.; 3],
            attenuation_distance: f32::INFINITY,
            dispersion: 0.,
            abbe_number: None,
            retroreflection: 0.,
            diffuse_transmission: 0.,
            diffuse_color: [1.; 3],
            scatter_color: [0.; 3],
            scatter_distance: f32::INFINITY,
            maps: [None; SLOTS],
            shader: None,
        }
    }
}

pub(super) const GRAPH_OFFSET: usize = 16 + 4 * SLOTS;
pub(super) const WIDTH: usize = GRAPH_OFFSET + super::graph::LIMIT;
pub(super) type Row = [[f32; 4]; WIDTH];

impl Material {
    /// # Errors
    /// Rejects invalid scalar domains before submitting a model to the GPU.
    pub fn validate(&self) -> Result<(), NativeError> {
        if let Some(program) = &self.shader {
            program.validate().map_err(invalid)?;
        }
        let unit = [
            self.metallic,
            self.roughness,
            self.occlusion,
            self.specular,
            self.clearcoat,
            self.coat_roughness,
            self.sheen_roughness,
            self.anisotropy,
            self.iridescence,
            self.transmission,
            self.retroreflection,
            self.diffuse_transmission,
        ];
        if !unit
            .iter()
            .chain(&self.color)
            .chain(&self.emissive)
            .chain(&self.sheen)
            .chain(&self.attenuation_color)
            .chain(&self.scatter_color)
            .chain(&self.diffuse_color)
            .all(|v| (0.0..=1.).contains(v))
            || ![
                self.emissive_strength,
                self.thickness,
                self.dispersion,
                self.film_nm[0],
                self.film_nm[1],
                self.cutoff.unwrap_or(0.),
            ]
            .iter()
            .chain(&self.specular_color)
            .all(|x| x.is_finite() && *x >= 0.)
            || self.film_nm[0] > self.film_nm[1]
            || self.film_ior < 1.
            || self.abbe_number.is_some_and(|v| {
                self.dispersion != 0.
                    || self.ior < 1.
                    || !v.is_finite()
                    || v <= 0.
                    || !(self.ior + 2. * ((self.ior - 1.) / v)).is_finite()
            })
            || (self.ior != 0. && self.ior < 1.)
            || !(self.attenuation_distance > 0. && self.scatter_distance > 0.)
            || ![
                self.texture_lod_bias,
                self.normal_scale,
                self.coat_normal_scale,
                self.rotation,
                self.ior,
                self.film_ior,
            ]
            .iter()
            .all(|v| v.is_finite())
            || (self.open_interface
                && (self.thickness == 0.
                    || self.attenuation_distance.is_finite()
                    || self.scatter_distance.is_finite()))
            || (self.blend && self.cutoff.is_some())
            || self.maps.iter().flatten().any(|m| {
                m.uv >= 4
                    || !m.rotation.is_finite()
                    || !m.scale.iter().chain(&m.offset).all(|v| v.is_finite())
            })
        {
            return Err(invalid("invalid surface material or texture transform"));
        }
        Ok(())
    }
    // Preserve the material row layout and existing RGB values. Physical
    // dispersion is encoded as the negative F-C span (OpenPBR, D100).
    pub(in crate::native::scene3d) fn dispersion_code(&self) -> f32 {
        self.abbe_number
            .map_or(self.dispersion, |v| (1. - self.ior) / v)
    }
    pub(super) fn encode(&self, atlas: &super::Atlas) -> Result<Row, NativeError> {
        self.validate()?;
        let mut row = [[0.; 4]; WIDTH];
        let flags = u8::from(self.double_sided)
            + 2 * u8::from(self.workflow == Workflow::Unlit)
            + 4 * u8::from(self.blend)
            + 8 * u8::from(self.workflow == Workflow::SpecularGlossiness)
            + 16 * u8::from(self.open_interface);
        let color = |[r, g, b]: [f32; 3], w| [r, g, b, w];
        if let Some(shader) = &self.shader {
            shader.encode(&mut row);
        }
        row[0] = self.color;
        row[1] = [
            self.metallic,
            self.roughness,
            self.cutoff.unwrap_or(-1.),
            f32::from(
                u16::from(flags)
                    | self.rtxpt.flags()
                    | (u16::from(self.workflow == Workflow::GlassBsdf) << 10),
            ),
        ];
        row[super::EMISSION_ROW] = color(self.emissive, self.emissive_strength);
        row[3] = [
            self.normal_scale,
            self.occlusion,
            self.ior,
            self.dispersion_code(),
        ];
        row[4] = color(self.specular_color, self.specular);
        row[5] = [
            self.clearcoat,
            self.coat_roughness,
            self.coat_normal_scale,
            self.retroreflection,
        ];
        row[6] = color(self.sheen, self.sheen_roughness);
        row[7] = [
            self.iridescence,
            self.film_ior,
            self.film_nm[0],
            self.film_nm[1],
        ];
        row[8] = [
            self.anisotropy,
            self.rotation,
            self.transmission,
            self.thickness,
        ];
        row[9] = color(self.attenuation_color, self.attenuation_distance.recip());
        row[10] = color(self.diffuse_color, self.diffuse_transmission);
        row[11] = color(self.scatter_color, self.scatter_distance.recip());
        for (slot, map) in self.maps.iter().enumerate() {
            let Some(m) = map else { continue };
            let image = atlas
                .lookup(m.image)
                .ok_or_else(|| invalid("surface image outside atlas"))?;
            let at = 16 + slot * 4;
            row[at] = image.base.map(|v| v as f32);
            if image.mips == [0; 4]
                && !matches!(m.minification, Minification::Nearest | Minification::Linear)
            {
                return Err(invalid("GPU material layers have no mip chain"));
            }
            row[at + 3] = image.mips.map(|v| v as f32);
            let [u, v] = m.address.map(|a| a as u8);
            let (s, c) = m.rotation.sin_cos();
            row[at + 1] = [m.offset[0], m.offset[1], c, s];
            row[at + 2] = [
                m.scale[0],
                m.scale[1],
                m.uv.into(),
                f32::from(u + 3 * v + 9 * u8::from(m.nearest) + 18 * (m.minification as u8)),
            ];
        }
        // Work units for a heat map, not milliseconds. Account for a lit
        // base, enabled texture slots, graph instructions and extra lobes.
        let maps = self.maps.iter().flatten().count();
        let lobes = [
            self.clearcoat,
            self.sheen_roughness,
            self.anisotropy,
            self.iridescence,
            self.transmission,
            self.diffuse_transmission,
            self.retroreflection,
        ]
        .iter()
        .filter(|v| **v > 0.)
        .count();
        let base = if self.workflow == Workflow::Unlit {
            1.
        } else {
            4.
        };
        row[12][1] = ((base + 2. * maps as f32 + lobes as f32 + row[12][0]) / 32.).min(1.);
        row[12][2] = self.texture_lod_bias;
        // Sidedness is consumed when registering mesh lights. Include it
        // in palette identity so a live edit invalidates accumulated color.
        row[12][3] = f32::from(self.front_emission_only);
        Ok(row)
    }
}

#[cfg(test)]
mod tests {
    use super::Material;

    #[test]
    fn abbe_number_keeps_the_authored_rgb_spread_unambiguous() {
        let mut m = Material {
            ior: 1.5,
            abbe_number: Some(50.),
            ..Default::default()
        };
        assert!(m.validate().is_ok());
        assert_eq!(m.dispersion_code(), -0.01);
        for invalid in [0., -1., f32::NAN, f32::INFINITY] {
            m.abbe_number = Some(invalid);
            assert!(m.validate().is_err());
        }
        m.abbe_number = Some(50.);
        m.dispersion = 0.1;
        assert!(m.validate().is_err());
        m.abbe_number = None;
        assert!(m.validate().is_ok());
        assert_eq!(m.dispersion_code(), 0.1);
    }
}
