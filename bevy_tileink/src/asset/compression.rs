//! Normalize compressed geometry before gltf-rs validates accessor storage.
//! Keep the decoded buffers in memory so external resources cannot be
//! reopened by an unrestricted decoder or replaced mid-import.
use super::cache::Files;
use super::io;
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde_json::Value;

const DRACO: &str = "KHR_draco_mesh_compression";
pub(super) const GEOMETRY: [&str; 3] =
    [DRACO, "EXT_meshopt_compression", "KHR_meshopt_compression"];

pub(super) fn expand(
    bytes: &[u8],
    dir: &Files<'_>,
    json: &mut Value,
) -> Result<Option<Vec<Vec<u8>>>> {
    let used = |key: &str| {
        json[key]
            .as_array()
            .into_iter()
            .flatten()
            .any(|name| name.as_str().is_some_and(|n| GEOMETRY.contains(&n)))
    };
    if !used("extensionsUsed") && !used("extensionsRequired") {
        return Ok(None);
    }
    let resolve = |uri: &str| {
        io::uri(dir, uri).map_err(|e| draco_gltf::GltfError::InvalidGltf(e.to_string()))
    };
    let options = draco_gltf::ImportOptions {
        resolver: Some(&resolve),
        profile: draco_gltf::ValidationProfile::Gltf20,
        ..Default::default()
    };
    let mut scene = draco_gltf::import_slice_with_options(bytes, &options)?;
    scene.materialize_meshopt_in_place()?;
    if scene.draco_primitives().next().is_some() {
        scene.decompress_in_place()?;
    }
    let mut expanded: Value = serde_json::from_slice(&scene.document().to_json_bytes()?)?;
    // Draco's lossless writer appends accessors, retaining the original
    // storage-less descriptors. Alias those slots to their decoded versions
    // so all indices stay stable, including animation and morph references.
    for (m, mesh) in json["meshes"].as_array().into_iter().flatten().enumerate() {
        for (p, prim) in mesh["primitives"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if prim["extensions"].get(DRACO).is_none() {
                continue;
            }
            for (key, old) in prim["attributes"]
                .as_object()
                .into_iter()
                .flatten()
                .chain(prim.as_object().and_then(|o| o.get_key_value("indices")))
            {
                let next = &expanded["meshes"][m]["primitives"][p];
                let id = if key == "indices" {
                    &next["indices"]
                } else {
                    &next["attributes"][key]
                };
                let old = old.as_u64().context("invalid Draco attribute")? as usize;
                if expanded["accessors"][old].get("bufferView").is_none() {
                    let new = id.as_u64().context("missing decoded attribute")? as usize;
                    let accessors = expanded["accessors"]
                        .as_array_mut()
                        .context("missing accessors")?;
                    let replacement = accessors
                        .get(new)
                        .context("invalid decoded accessor")?
                        .clone();
                    *accessors.get_mut(old).context("invalid Draco accessor")? = replacement;
                }
            }
        }
    }
    *json = expanded;
    Ok(Some(scene.resources.buffers))
}

fn dimensions(w: u32, h: u32) -> Result<()> {
    ensure!(
        (1..=8192).contains(&w) && (1..=8192).contains(&h),
        "invalid material image size"
    );
    Ok(())
}
/// The atlas owns colour-space conversion and normal-aware mip generation.
/// Supply straight RGBA texels here, including when a source has its own mips.
pub(super) fn texture(bytes: &[u8]) -> Result<RgbaImage> {
    use basisu::{DecodeFlags, TargetFormat, Transcoder};
    if !bytes.starts_with(b"sB") {
        let k = ktx2::Reader::new(bytes).map_err(|e| anyhow::anyhow!("KTX2 header: {e:?}"))?;
        let h = k.header();
        dimensions(h.pixel_width, h.pixel_height)?;
        ensure!(
            h.face_count == 1 && h.layer_count == 0 && h.pixel_depth == 0,
            "expected single 2D texture"
        );
        if let Some(f) = h.format {
            ensure!(
                matches!(
                    f,
                    ktx2::Format::R8G8B8A8_UNORM | ktx2::Format::R8G8B8A8_SRGB
                ) && h.supercompression_scheme.is_none(),
                "expected RGBA8 or Basis Universal KTX2"
            );
            let level = k.levels().next().context("missing mip 0")?;
            ensure!(
                level.data.len() == (4 * h.pixel_width * h.pixel_height) as usize,
                "invalid KTX2 level"
            );
            return RgbaImage::from_raw(h.pixel_width, h.pixel_height, level.data.to_vec())
                .context("invalid KTX2");
        }
    }
    let tex = Transcoder::new(bytes).map_err(|e| anyhow::anyhow!("Basis header: {e:?}"))?;
    let (w, h) = tex.base_dimensions();
    dimensions(w, h)?;
    ensure!(
        tex.layer_count() <= 1 && tex.face_count() == 1 && !tex.is_video(),
        "expected single Basis texture"
    );
    let rgba = tex
        .transcode(0, TargetFormat::Rgba32, DecodeFlags::NONE)
        .map_err(|e| anyhow::anyhow!("Basis mip 0: {e:?}"))?;
    RgbaImage::from_raw(w, h, rgba).context("invalid Basis level")
}
