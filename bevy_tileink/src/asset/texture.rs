//! A CPU material image owns immutable source levels. Retain the Basis stream
//! for devices needing another target and avoid re-encoding prebuilt blocks.
mod decode;
mod residency;
use anyhow::{Context, Result, ensure};
use basisu::{DecodeFlags, TargetFormat as Target, Transcoder};
use image::RgbaImage;
use std::{borrow::Cow, io::Read, sync::Arc};
use tileink::{
    NativeContext,
    scene3d::pbr::{self, AtlasImage, BlockFormat as F},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialImage {
    size: [u32; 2],
    format: Option<F>,
    levels: Arc<[Vec<u8>]>,
    basis: Option<Arc<[u8]>>,
}

impl From<RgbaImage> for MaterialImage {
    fn from(value: RgbaImage) -> Self {
        Self {
            size: [value.width(), value.height()],
            format: None,
            levels: Arc::from([value.into_raw()]),
            basis: None,
        }
    }
}

fn validate([w, h]: [u32; 2], count: usize) -> Result<()> {
    ensure!(
        (1..=8192).contains(&w) && (1..=8192).contains(&h),
        "invalid material image size"
    );
    ensure!(
        (1..=1 + w.max(h).ilog2() as usize).contains(&count),
        "invalid mip count"
    );
    Ok(())
}
fn extent(size: [u32; 2], index: usize) -> [u32; 2] {
    size.map(|v| (v >> index).max(1))
}
fn level_len([w, h]: [u32; 2], format: Option<F>) -> Result<usize> {
    match format {
        None => Ok((4 * w * h) as usize),
        Some(f) => f.level_bytes([w, h]).context("mip extent overflow"),
    }
}
fn inflate(reader: impl Read, expected: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader.take(expected as u64 + 1).read_to_end(&mut out)?;
    ensure!(out.len() == expected, "incorrect decompressed mip size");
    Ok(out)
}
fn transcode(tex: &Transcoder<'_>, index: u32, target: Target) -> Result<Vec<u8>> {
    tex.transcode(index, target, DecodeFlags::NONE)
        .map_err(|e| anyhow::anyhow!("Basis mip {index}: {e:?}"))
}
fn basis(bytes: &[u8]) -> Result<Transcoder<'_>> {
    Transcoder::new(bytes).map_err(|e| anyhow::anyhow!("Basis header: {e:?}"))
}
impl MaterialImage {
    /// PNG, JPEG, single-face KTX2 or Basis. Validate every level before the
    /// model is published, even if the object currently fills the viewport.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.starts_with(b"sB") {
            return Self::from_basis(bytes, |_| true);
        }
        if !bytes.starts_with(b"\xabKTX 20") {
            return Ok(super::io::raster(bytes)?.into());
        }
        let reader = ktx2::Reader::new(bytes).map_err(|e| anyhow::anyhow!("KTX2 header: {e:?}"))?;
        let h = reader.header();
        let size = [h.pixel_width, h.pixel_height];
        validate(size, reader.levels().len())?;
        ensure!(
            h.face_count == 1 && h.layer_count == 0 && h.pixel_depth == 0,
            "expected single 2D texture"
        );
        let Some(fmt) = h.format else {
            return Self::from_basis(bytes, |_| true);
        };
        let format = match fmt {
            ktx2::Format::R8G8B8A8_UNORM | ktx2::Format::R8G8B8A8_SRGB => None,
            f => Some(F::from_ktx(f.value()).context("unsupported KTX2 storage")?),
        };
        let mut levels = Vec::new();
        for (i, level) in reader.levels().enumerate() {
            let expected = level_len(extent(size, i), format)?;
            ensure!(
                level.uncompressed_byte_length == expected as u64,
                "incorrect KTX2 mip {i} extent"
            );
            let data = match h.supercompression_scheme {
                None => {
                    ensure!(level.data.len() == expected, "invalid KTX2 mip {i}");
                    level.data.to_vec()
                }
                Some(ktx2::SupercompressionScheme::Zstandard) => inflate(
                    ruzstd::decoding::StreamingDecoder::new(level.data)
                        .map_err(|e| anyhow::anyhow!("KTX2 zstd: {e:?}"))?,
                    expected,
                )?,
                Some(ktx2::SupercompressionScheme::ZLIB) => {
                    inflate(flate2::read::ZlibDecoder::new(level.data), expected)?
                }
                _ => anyhow::bail!("unsupported KTX2 level compression"),
            };
            levels.push(data);
        }
        Ok(Self {
            size,
            format,
            levels: levels.into(),
            basis: None,
        })
    }
    fn from_basis(bytes: &[u8], accept: impl Fn(F) -> bool) -> Result<Self> {
        let tex = basis(bytes)?;
        let (w, h) = tex.base_dimensions();
        let size = [w, h];
        validate(size, tex.level_count() as usize)?;
        ensure!(
            tex.layer_count() <= 1 && tex.face_count() == 1 && !tex.is_video(),
            "expected single Basis texture"
        );
        // Decode once on the model worker for the preferred desktop target.
        // Keep the original source so other devices never transcode from BC7.
        let (format, target) = [
            (F::Bc6h, Target::Bc6h),
            (F::Bc7, Target::Bc7Rgba),
            (F::Astc4x4, Target::Astc4x4Rgba),
            (F::Etc2Rgba, Target::Etc2Rgba),
            (F::Bc3, Target::Bc3Rgba),
        ]
        .into_iter()
        .find(|&(f, t)| tex.supports(t) && accept(f))
        .map_or((None, Target::Rgba32), |(f, t)| (Some(f), t));
        let mut levels = Vec::new();
        for i in 0..tex.level_count() {
            let data = transcode(&tex, i, target)?;
            ensure!(
                data.len() == level_len(extent(size, i as usize), format)?,
                "invalid Basis mip extent"
            );
            levels.push(data);
        }
        Ok(Self {
            size,
            format,
            levels: levels.into(),
            basis: Some(bytes.into()),
        })
    }
    pub fn block_format(&self) -> Option<F> {
        self.format
    }
    pub fn level_count(&self) -> usize {
        self.levels.len()
    }
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    pub(crate) fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum::<usize>() + self.basis.as_ref().map_or(0, |v| v.len())
    }
    /// Explicit CPU read for thumbnail generation or unsupported formats.
    pub fn rgba8(&self, index: usize) -> Result<RgbaImage> {
        let data = self.levels.get(index).context("invalid mip index")?;
        let [w, h] = extent(self.size, index);
        let rgba = if let Some(b) = &self.basis
            && let tex = basis(b)?
            && tex.supports(Target::Rgba32)
        {
            transcode(&tex, index as u32, Target::Rgba32)?
        } else if let Some(f) = self.format {
            decode::rgba(f, data, [w, h])?
        } else {
            data.clone()
        };
        RgbaImage::from_raw(w, h, rgba).context("invalid material mip")
    }
    /// Prepare on a worker using a snapshot of the destination's supported formats.
    /// Already supported image data is borrowed without a copy.
    pub fn for_target(&self, accept: impl Fn(F) -> bool) -> Result<Cow<'_, Self>> {
        if self.format.is_none_or(&accept) {
            return Ok(Cow::Borrowed(self));
        }
        if let Some(bytes) = &self.basis {
            return Ok(Cow::Owned(Self::from_basis(bytes, accept)?));
        }
        let levels = (0..self.level_count())
            .map(|i| Ok(self.rgba8(i)?.into_raw()))
            .collect::<Result<Vec<_>>>()?;
        Ok(Cow::Owned(Self {
            size: self.size,
            format: None,
            levels: levels.into(),
            basis: None,
        }))
    }
    fn view(&self) -> AtlasImage<'_> {
        match self.format {
            Some(format) => AtlasImage::Blocks {
                size: self.size,
                format,
                levels: &self.levels,
            },
            None => AtlasImage::Rgba {
                size: self.size,
                base: &self.levels[0],
                mips: &self.levels[1..],
            },
        }
    }
}

pub(crate) fn upload(
    ctx: &NativeContext,
    model: &super::Model,
) -> std::result::Result<(pbr::Atlas, tileink::NativeSubmission), tileink::NativeError> {
    let images = &model.images;
    let mut pages = Vec::new();
    let mut prepared = Vec::with_capacity(images.len());
    for image in images {
        let target = image
            .for_target(|f| {
                pages.contains(&f) || (pages.len() < pbr::MAX_BLOCK_PAGES && f.supported(ctx))
            })
            .map_err(|e| tileink::NativeError::Recording(e.to_string().into()))?;
        if let Some(format) = target.format
            && !pages.contains(&format)
        {
            pages.push(format);
        }
        prepared.push(target);
    }
    let views = prepared.iter().map(|m| m.view()).collect::<Vec<_>>();
    pbr::Atlas::upload_materials(ctx, &views, &model.materials)
}
