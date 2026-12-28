//! Linear packing lets every slot choose its own UV transform, wrap and LOD.
//! One shared base level and distinct sRGB and data mip chains preserve the
//! interpretation of an image used for both color and surface attributes.
use super::{
    BlockFormat, ComputeBatch, NativeContext, NativeError, NativeSubmission, NativeTexture,
    invalid, page::Page,
};
mod paging;
#[derive(Clone)]
pub(super) struct Image {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) alpha_bounds: Option<std::rc::Rc<crate::native::runtime::ray::opacity::AlphaBounds>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) point_coverage: Option<std::rc::Rc<crate::native::runtime::ray::opacity::Coverage>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) block_bounds: Option<std::rc::Rc<crate::native::runtime::ray::opacity::BlockBounds>>,
    pub(super) base: [u32; 4],
    pub(super) mips: [u32; 4],
}
type Segment = (std::ops::Range<usize>, std::rc::Rc<Atlas>);

/// Renderer-owned HLSL sources. See `docs/native/point-path.md` for the
/// functions to provide. Shader strings participate in the pipeline key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PointPathShader {
    /// Hit shading, ray segments, region transitions and sky radiance.
    pub path: &'static str,
    /// Optional shared lookup and emission modulation. This source also
    /// runs during construction of the mesh-light sampling distribution.
    pub emission: Option<&'static str>,
}

/// Optional, trusted host shader for a point-sampled color atlas. Applies to
/// path hits (including secondary hits), the environment and ray segments.
///
/// The material's transmission, masking and emission registry remain the
/// host's responsibility. Never load shader code from a scene or texture pack.
/// See `docs/native/point-path.md` for the shader contract.
pub struct PointPathProgram {
    pub(in crate::native::scene3d) source: PointPathShader,
    pub(in crate::native::scene3d) lookup: Option<NativeTexture>,
    parameters: std::cell::Cell<[[f32; 4]; 8]>,
    pub(in crate::native::scene3d) table: std::cell::RefCell<Vec<[u32; 4]>>,
}

impl PointPathProgram {
    /// Read back the current CPU-side parameter block for offline replay.
    pub const fn parameters(&self) -> [[f32; 4]; 8] {
        self.parameters.get()
    }

    /// Snapshot of the optional frame table for offline replay.
    pub fn table(&self) -> Vec<[u32; 4]> {
        self.table.borrow().clone()
    }

    /// Replace the point program's optional frame data. These rows are
    /// copied into each draw. Use an atlas texture for static material data.
    ///
    /// # Errors
    /// Rejects tables over 4 MiB without changing the current data.
    pub fn set_table(&self, rows: &[[u32; 4]]) -> Result<(), NativeError> {
        if rows.len() > 1 << 18 {
            return Err(invalid("point path table exceeds 4 MiB"));
        }
        let mut table = self.table.borrow_mut();
        table.clear();
        table.extend_from_slice(rows);
        Ok(())
    }

    /// The auxiliary image, if provided. Keep its contents fixed while in use.
    pub const fn lookup(&self) -> Option<&NativeTexture> {
        self.lookup.as_ref()
    }

    /// Update the next submission without changing the atlas or invalidating
    /// the compiled program. Previously recorded batches own their constants.
    ///
    /// # Errors
    /// Non-finite values leave the previous block unchanged.
    pub fn set_parameters(&self, parameters: [[f32; 4]; 8]) -> Result<(), NativeError> {
        if !parameters.iter().flatten().all(|v| v.is_finite()) {
            return Err(invalid("non-finite point path parameter"));
        }
        self.parameters.set(parameters);
        Ok(())
    }
}

pub struct Atlas {
    pub(in crate::native::scene3d) program: Option<std::rc::Rc<PointPathProgram>>,
    pub(super) segments: Vec<Segment>,
    // Sorted source image IDs for sparse material pages. Dense uploads
    // address rects directly and need no auxiliary table.
    indices: Option<Vec<usize>>,
    pub(super) image: NativeTexture,
    pub(super) rects: Vec<Image>,
    pub(super) pages: Vec<NativeTexture>,
}
fn next([w, h]: [u32; 2]) -> [u32; 2] {
    [(w / 2).max(1), (h / 2).max(1)]
}
fn tail(mut size: [u32; 2]) -> u64 {
    let mut n = 0;
    while size != [1, 1] {
        size = next(size);
        n += u64::from(size[0]) * u64::from(size[1]);
    }
    n
}

struct Transfer {
    decode: [f32; 256],
    encode: Vec<u8>,
}
impl Transfer {
    fn new() -> Self {
        Self {
            decode: std::array::from_fn(|i| {
                let c = i as f32 / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            }),
            encode: (0..=65535)
                .map(|i| {
                    let x = i as f32 / 65535.;
                    let c = if x <= 0.003_130_8 {
                        x * 12.92
                    } else {
                        1.055 * x.powf(1. / 2.4) - 0.055
                    };
                    (c * 255.).round() as u8
                })
                .collect(),
        }
    }
}
static TRANSFER: std::sync::LazyLock<Transfer> = std::sync::LazyLock::new(Transfer::new);

/// Generate the next resident mip with the same footprint and transfer
/// function as atlas upload. Alpha and data channels always stay linear.
/// # Errors
/// Rejects empty or mismatched RGBA8 levels.
pub fn reduce_rgba8(src: &[u8], size: [u32; 2], color: bool) -> Result<Vec<u8>, NativeError> {
    if size.contains(&0)
        || u64::from(size[0]) * u64::from(size[1]) != src.len() as u64 / 4
        || !src.len().is_multiple_of(4)
    {
        return Err(invalid("invalid mip source"));
    }
    Ok(reduce(src, size, color.then(|| &*TRANSFER)))
}

// Exact box footprints include the last row and column in odd-sized levels.
fn reduce(src: &[u8], [w, h]: [u32; 2], srgb: Option<&Transfer>) -> Vec<u8> {
    let [nw, nh] = next([w, h]);
    let mut dst = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0.; 4];
            for j in y * h / nh..((y + 1) * h).div_ceil(nh) {
                let wy = ((j + 1) * nh).min((y + 1) * h) - (j * nh).max(y * h);
                for i in x * w / nw..((x + 1) * w).div_ceil(nw) {
                    let wx = ((i + 1) * nw).min((x + 1) * w) - (i * nw).max(x * w);
                    let weight = (wx * wy) as f32 / (w * h) as f32;
                    let start = ((j * w + i) * 4) as usize;
                    for (k, v) in sum.iter_mut().enumerate() {
                        let b = src[start + k];
                        let value = match srgb {
                            Some(t) if k < 3 => t.decode[usize::from(b)],
                            _ => f32::from(b) / 255.,
                        };
                        *v += weight * value;
                    }
                }
            }
            for (k, x) in sum.into_iter().enumerate() {
                dst.push(match srgb {
                    Some(t) if k < 3 => t.encode[(x.clamp(0., 1.) * 65535.).round() as usize],
                    _ => (x * 255.).round() as u8,
                });
            }
        }
    }
    dst
}

/// A mip slice always follows the previous level, halving both dimensions
/// with a minimum of one. Compressed levels include level zero.
#[derive(Clone, Copy)]
pub enum AtlasImage<'a> {
    Rgba {
        size: [u32; 2],
        base: &'a [u8],
        mips: &'a [Vec<u8>],
    },
    Blocks {
        size: [u32; 2],
        format: BlockFormat,
        levels: &'a [Vec<u8>],
    },
}
impl AtlasImage<'_> {
    fn validate(self) -> Result<(), NativeError> {
        let (mut size, format, count) = match self {
            Self::Rgba { size, mips, .. } => (size, None, 1 + mips.len()),
            Self::Blocks {
                size,
                format,
                levels,
            } => (size, Some(format), levels.len()),
        };
        let side = size[0].max(size[1]);
        if size.contains(&0) || side > 16384 || count == 0 || count > 1 + side.ilog2() as usize {
            return Err(invalid("invalid material extent or level count"));
        }
        for i in 0..count {
            let len = match self {
                Self::Rgba { base, .. } if i == 0 => base.len(),
                Self::Rgba { mips, .. } => mips[i - 1].len(),
                Self::Blocks { levels, .. } => levels[i].len(),
            };
            let expected = format.map_or_else(
                || Some((size[0] * size[1] * 4) as usize),
                |f| f.level_bytes(size),
            );
            if expected != Some(len) {
                return Err(invalid("invalid material mip extent"));
            }
            size = next(size);
        }
        Ok(())
    }
}
impl Atlas {
    /// Attach a path-only shader and optionally one immutable RGBA8 lookup
    /// texture. Use the returned handle for frame parameters. No extra page
    /// or shader code is needed for an atlas without a program.
    /// # Errors
    /// Rejects empty programs, non-RGBA8 lookups, arrays and foreign devices.
    pub fn set_point_path_program(
        &mut self,
        source: PointPathShader,
        lookup: Option<NativeTexture>,
    ) -> Result<std::rc::Rc<PointPathProgram>, NativeError> {
        if source.emission.is_some() && lookup.is_none() {
            return Err(invalid("emission lookup missing from point path program"));
        }
        self.attach_point_path_program(source, lookup)
    }

    /// Attach a point program whose emission and hit hooks both use only
    /// the base atlas. No extra lookup page is bound. Use this when an
    /// emitter mask (for example, alpha) lives in the color texture itself.
    ///
    /// # Errors
    /// Rejects empty path or emission sources.
    pub fn set_point_path_base_program(
        &mut self,
        source: PointPathShader,
    ) -> Result<std::rc::Rc<PointPathProgram>, NativeError> {
        self.attach_point_path_program(source, None)
    }

    fn attach_point_path_program(
        &mut self,
        source: PointPathShader,
        lookup: Option<NativeTexture>,
    ) -> Result<std::rc::Rc<PointPathProgram>, NativeError> {
        if source.path.trim().is_empty()
            || source.emission.is_some_and(|s| s.trim().is_empty())
            || lookup.as_ref().is_some_and(|image| {
                image.array
                    || image.layers != 1
                    || image.format != crate::ShaderTextureFormat::Rgba8Unorm
                    || !self.image.context.shares_device(&image.context)
            })
        {
            return Err(invalid("invalid point path program or lookup"));
        }
        let program = std::rc::Rc::new(PointPathProgram {
            source,
            lookup,
            parameters: std::cell::Cell::default(),
            table: std::cell::RefCell::default(),
        });
        self.program = Some(std::rc::Rc::clone(&program));
        Ok(program)
    }

    /// Declare immutable alpha texels of a producer-owned RGBA layer.
    /// The stream covers a prefix of complete rows, four texels per byte,
    /// least-significant pair first. 01 guarantees alpha zero, 10 guarantees
    /// alpha one. 00 and 11 (and any omitted rows) always require a live test.
    /// Mark every texel an animation or external update can touch unknown.
    /// Rebind after a resource reload. Empty input clears the guarantees.
    ///
    /// Returns whether the device retained transparent coverage hints.
    /// # Errors
    /// Invalid layer, row count, or incompatible packing.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn set_cutout_coverage(
        &mut self,
        image: usize,
        rows: u32,
        bits: &[u8],
    ) -> Result<bool, NativeError> {
        let entry = self
            .rects
            .get_mut(image)
            .ok_or_else(|| invalid("missing opacity layer"))?;
        let [x, _, width, height] = entry.base;
        if x >= 16384
            || rows > height
            || (u64::from(width) * u64::from(rows)).div_ceil(4) != bits.len() as u64
        {
            return Err(invalid("invalid static alpha coverage dimensions"));
        }
        entry.point_coverage = if self.image.context.adapter.opacity_micromaps() {
            crate::native::runtime::ray::opacity::Coverage::masked([width, height], rows, bits)
        } else {
            None
        };
        Ok(entry.point_coverage.is_some())
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::scene3d) fn point_coverage(
        &self,
        index: usize,
        m: &super::Material,
    ) -> Option<std::rc::Rc<crate::native::runtime::ray::opacity::Coverage>> {
        self.at(self.slot(index))
            .lookup(m.maps[0]?.image)?
            .point_coverage
            .clone()
    }

    /// Mount equal-height, vertically stacked GPU images without a CPU copy.
    /// Color layers contain sRGB bytes, data layers linear UNORM. The producer
    /// must submit writes on this device before the consuming render.
    ///
    /// # Errors
    /// Requires a single 2D RGBA8 texture with an integral number of rows per layer.
    pub fn from_gpu_layers(image: &NativeTexture, layers: u32) -> Result<Self, NativeError> {
        let [w, height] = image.size;
        if image.format != crate::ShaderTextureFormat::Rgba8Unorm
            || image.array
            || image.layers != 1
            || layers == 0
            || !height.is_multiple_of(layers)
        {
            return Err(invalid("invalid GPU material layers"));
        }
        let h = height / layers;
        let rects = (0..layers)
            .map(|i| Image {
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                alpha_bounds: None,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                block_bounds: None,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                point_coverage: None,
                base: [0, i * h, w, h],
                mips: [0; 4],
            })
            .collect();
        Ok(Self {
            program: None,
            image: image.clone(),
            rects,
            segments: vec![],
            indices: None,
            pages: vec![],
        })
    }

    /// Route material ranges to independently uploaded atlases. A streamed
    /// model keeps local image indices and shares the root depth and surface passes.
    /// # Errors
    /// Rejects overlapping, out-of-order, out-of-range or cross-device bindings.
    pub fn with_segments(&self, segments: Vec<Segment>) -> Result<Self, NativeError> {
        let mut flat = self.segments.clone();
        let mut end = flat.last().map_or(0, |(r, _)| r.end);
        for (span, page) in segments {
            if span.is_empty()
                || span.start < end
                || span.end > super::MAX_MATERIALS
                || !self.image.context.shares_device(&page.image.context)
            {
                return Err(invalid("invalid atlas segment"));
            }
            end = span.end;
            // A streamed asset may itself contain several texture pages.
            // Shift its local material spans once when mounting it.
            let mut cursor = span.start;
            for (r, child) in &page.segments {
                if r.end > span.len() {
                    return Err(invalid("material page outside segment"));
                }
                let start = span.start + r.start;
                if cursor < start {
                    flat.push((cursor..start, std::rc::Rc::clone(&page)));
                }
                cursor = span.start + r.end;
                flat.push((start..cursor, std::rc::Rc::clone(child)));
            }
            if cursor < end {
                flat.push((cursor..end, page));
            }
        }
        Ok(Self {
            program: self.program.clone(),
            image: self.image.clone(),
            rects: self.rects.clone(),
            pages: self.pages.clone(),
            indices: self.indices.clone(),
            segments: flat,
        })
    }
    pub(super) fn slot(&self, index: usize) -> usize {
        let slot = self
            .segments
            .partition_point(|(range, _)| range.end <= index);
        if self
            .segments
            .get(slot)
            .is_some_and(|(r, _)| r.contains(&index))
        {
            slot + 1
        } else {
            0
        }
    }
    pub(super) fn at(&self, slot: usize) -> &Self {
        if slot == 0 {
            self
        } else {
            &self.segments[slot - 1].1
        }
    }
    pub(super) fn has_blocks(&self) -> bool {
        !self.pages.is_empty() || self.segments.iter().any(|(_, a)| !a.pages.is_empty())
    }
    /// Upload straight RGBA8 pixels and filtered mipmaps, once per asset.
    /// # Errors
    /// Rejects invalid dimensions, incorrect byte counts or an oversized atlas.
    pub fn upload<'a>(
        ctx: &NativeContext,
        images: impl IntoIterator<Item = ([u32; 2], &'a [u8])>,
    ) -> Result<(Self, NativeSubmission), NativeError> {
        let images = images
            .into_iter()
            .map(|(size, base)| AtlasImage::Rgba {
                size,
                base,
                mips: &[],
            })
            .collect::<Vec<_>>();
        Self::upload_images(ctx, &images)
    }
    #[must_use]
    pub const fn compressed_pages(&self) -> usize {
        self.pages.len()
    }

    /// One queue receipt owns all pages through upload completion.
    /// # Errors
    /// Rejects missing, malformed or unsupported compressed levels and oversize atlases.
    pub fn upload_images(
        ctx: &NativeContext,
        images: &[AtlasImage<'_>],
    ) -> Result<(Self, NativeSubmission), NativeError> {
        // Reserve a valid texel for a scene with no color maps.
        let mut pixels = 1u64;
        let mut pages = Vec::new();
        let limit = ctx.capabilities().max_texture_dimension.min(16384);
        for &image in images {
            image.validate()?;
            match image {
                AtlasImage::Blocks { format, levels, .. } => {
                    Page::reserve(&mut pages, ctx, format, levels)?;
                }
                AtlasImage::Rgba { size, .. } => {
                    pixels += u64::from(size[0]) * u64::from(size[1]) + 2 * tail(size);
                }
            }
            if pixels > u64::from(limit).pow(2) {
                return Err(invalid("surface atlas exceeds device limits"));
            }
        }
        for page in &mut pages {
            page.prepare(limit);
        }
        let width = pixels.min(u64::from(limit)) as u32;
        let height = (pixels as u32).div_ceil(width);
        let capacity = (width * height * 4) as usize;
        let mut data = Vec::with_capacity(capacity);
        data.extend_from_slice(&[255; 4]);
        let mut rects = Vec::with_capacity(images.len());
        let origin = |size: usize| {
            let i = (size / 4) as u32;
            [i % width, i / width]
        };
        for &image in images {
            let ([w, h], base, authored) = match image {
                AtlasImage::Rgba { size, base, mips } => (size, base, mips),
                AtlasImage::Blocks {
                    size,
                    format,
                    levels,
                } => {
                    let rect = Page::append(&mut pages, format, levels, size)?;
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    let rect = if format == BlockFormat::Bc7 && ctx.adapter.opacity_micromaps() {
                        Image {
                            block_bounds: crate::native::runtime::ray::opacity::BlockBounds::new(
                                size, &levels[0],
                            ),
                            ..rect
                        }
                    } else {
                        rect
                    };
                    rects.push(rect);
                    continue;
                }
            };
            let [x, y] = origin(data.len());
            let first = data.len();
            data.extend_from_slice(base);
            let mut mips = [0; 4];
            for mode in 0..2 {
                mips[mode * 2..mode * 2 + 2].copy_from_slice(&origin(data.len()));
                let mut size = [w, h];
                let mut start = first;
                let mut supplied = authored.iter();
                while size != [1, 1] {
                    let begin = data.len();
                    if let Some(bytes) = supplied.next() {
                        data.extend_from_slice(bytes);
                    } else {
                        let src = &data[start..start + (size[0] * size[1] * 4) as usize];
                        let level = reduce(src, size, (mode == 1).then(|| &*TRANSFER));
                        data.extend_from_slice(&level);
                    }
                    start = begin;
                    size = next(size);
                }
            }
            rects.push(Image {
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                block_bounds: None,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                point_coverage: if ctx.adapter.opacity_micromaps() {
                    crate::native::runtime::ray::opacity::Coverage::rgba([w, h], base)
                } else {
                    None
                },
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                alpha_bounds: if ctx.adapter.opacity_micromaps() {
                    // Geometry is chosen after upload. Keep conservative partial
                    // maxima on devices that can use them at BLAS build time.
                    crate::native::runtime::ray::opacity::alpha_bounds(
                        [w, h],
                        base,
                        ctx.backend() == crate::NativeBackend::Dx12 || ctx.adapter.mega_geometry(),
                    )
                } else {
                    None
                },
                base: [x, y, w, h],
                mips,
            });
        }
        data.resize(capacity, 0);
        let image = ctx.create_texture(width, height)?;
        let mut batch =
            ComputeBatch::with_texture_upload(&image, data).map_err(NativeError::Recording)?;
        let pages = pages
            .into_iter()
            .map(|p| p.upload(ctx, &mut batch))
            .collect::<Result<Vec<_>, _>>()?;
        let receipt = ctx.submit_compute(&batch)?;
        Ok((
            Self {
                program: None,
                segments: Vec::new(),
                indices: None,
                image,
                rects,
                pages,
            },
            receipt,
        ))
    }
}
impl Atlas {
    /// Reuse the raster table layout, including transformed UV sets, mip
    /// rectangles, compressed pages and graph instructions.
    pub(in crate::native::scene3d) fn query_material(
        &self,
        index: usize,
        m: &super::Material,
        images: &mut Vec<NativeTexture>,
    ) -> Result<Vec<[f32; 4]>, NativeError> {
        let page = self.at(self.slot(index));
        let mut row = m.encode(page)?.to_vec();
        for i in 0..m.maps.len() {
            if m.maps[i].is_none() {
                continue;
            }
            let at = 16 + 4 * i;
            let x = row[at][0] as usize;
            let tex = if x < 16384 {
                &page.image
            } else {
                &page.pages[x & 7]
            };
            let slot = images
                .iter()
                .position(|v| std::rc::Rc::ptr_eq(&v.state, &tex.state))
                .unwrap_or_else(|| {
                    images.push(tex.clone());
                    images.len() - 1
                });
            // The low byte carries filtering flags. The high byte selects
            // a resident image independently for every material channel.
            row[at + 2][3] += 256. * (slot + 1) as f32;
        }
        Ok(row)
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::scene3d) fn alpha_bounds(
        &self,
        index: usize,
        m: &super::Material,
    ) -> Option<std::rc::Rc<crate::native::runtime::ray::opacity::AlphaBounds>> {
        self.at(self.slot(index))
            .lookup(m.maps[0]?.image)?
            .alpha_bounds
            .clone()
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::scene3d) fn block_bounds(
        &self,
        index: usize,
        m: &super::Material,
    ) -> Option<std::rc::Rc<crate::native::runtime::ray::opacity::BlockBounds>> {
        self.at(self.slot(index))
            .lookup(m.maps[0]?.image)?
            .block_bounds
            .clone()
    }
    /// Reuse the same UV encoding and resident texture as raster alpha tests.
    pub(in crate::native::scene3d) fn opacity(
        &self,
        index: usize,
        material: &super::Material,
    ) -> Result<([[f32; 4]; 4], Option<&NativeTexture>), NativeError> {
        if material.maps[0].is_none() {
            return Ok(([[0.; 4]; 4], None));
        }
        let page = self.at(self.slot(index));
        let row = material.encode(page)?;
        let x = row[16][0] as usize;
        let tex = if x < 16384 {
            Some(&page.image)
        } else if x >= 16392 {
            None
        } else {
            Some(&page.pages[x - 16384])
        };
        Ok(([row[16], row[17], row[18], row[19]], tex))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mip_filter_handles_odd_edges_and_decodes_color_only() {
        let data = [0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        assert_eq!(reduce(&data, [3, 1], None), [85; 4]);
        assert_eq!(
            reduce(&data, [3, 1], Some(&Transfer::new())),
            [156, 156, 156, 85]
        );
        assert_eq!(tail([7, 3]), 4);
    }
}
