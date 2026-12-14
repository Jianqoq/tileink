//! glTF required extensions are checked here before passing core geometry to
//! gltf-rs. Parsing raw extension objects also covers newer material schemas
//! that the crate does not expose as typed fields.
use super::Material;
use anyhow::{Context, Result, ensure};
use gltf::texture::{MagFilter, WrappingMode};
use serde_json::Value;
use tileink::scene3d::pbr::Workflow;
use tileink::scene3d::{
    AddressMode,
    pbr::{Map, Slot},
};
const EXTENSIONS: &[&str] = &[
    "KHR_materials_anisotropy",
    "KHR_materials_clearcoat",
    "KHR_materials_dispersion",
    "KHR_materials_emissive_strength",
    "KHR_materials_ior",
    "KHR_materials_iridescence",
    "KHR_materials_retroreflection",
    "KHR_materials_sheen",
    "KHR_materials_specular",
    "KHR_materials_transmission",
    "KHR_materials_unlit",
    "KHR_materials_variants",
    "KHR_materials_volume",
    "KHR_materials_diffuse_transmission",
    "KHR_materials_subsurface",
    "KHR_materials_pbrSpecularGlossiness",
    "KHR_texture_transform",
];
pub(super) fn document(
    bytes: &[u8],
    dir: &super::cache::Files<'_>,
) -> Result<(gltf::Gltf, Value, Vec<Vec<u8>>)> {
    let binary = bytes
        .starts_with(b"glTF")
        .then(|| gltf::binary::Glb::from_slice(bytes))
        .transpose()?;
    let mut json: Value =
        serde_json::from_slice(binary.as_ref().map_or(bytes, |b| b.json.as_ref()))?;
    let expanded = super::compression::expand(bytes, dir, &mut json)?;
    for t in json
        .get_mut("textures")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(ext) = t["extensions"].get("KHR_texture_basisu") {
            let image = index(&ext["source"])?;
            t["source"] = image.into();
        }
    }
    let root = json.as_object_mut().context("expected glTF object")?;
    if let Some(list) = root.remove("extensionsRequired") {
        for name in list.as_array().context("invalid required extension list")? {
            let name = name.as_str().context("invalid extension name")?;
            ensure!(
                EXTENSIONS.contains(&name)
                    || name == "KHR_texture_basisu"
                    || super::compression::GEOMETRY.contains(&name),
                "unsupported required extension {name}"
            );
        }
    }
    let document = gltf::Document::from_json(serde_json::from_value(json.clone())?)?;
    let blob = if expanded.is_none() {
        binary.and_then(|b| b.bin).map(|b| b.into_owned())
    } else {
        None
    };
    let g = gltf::Gltf { document, blob };
    let buffers = super::io::buffers(&g, dir, expanded)?;
    Ok((g, json, buffers))
}
fn index(v: &Value) -> Result<usize> {
    Ok(usize::try_from(
        v.as_u64().context("invalid resource index")?,
    )?)
}
fn scalar(obj: &Value, key: &str, default: f32) -> Result<f32> {
    let Some(v) = obj.get(key) else {
        return Ok(default);
    };
    let x = v
        .as_f64()
        .with_context(|| format!("expected number for {key}"))? as f32;
    ensure!(x.is_finite(), "non-finite {key}");
    Ok(x)
}
fn vector<const N: usize>(obj: &Value, key: &str, default: [f32; N]) -> Result<[f32; N]> {
    let Some(v) = obj.get(key) else {
        return Ok(default);
    };
    let src = v.as_array().with_context(|| format!("invalid {key}"))?;
    ensure!(src.len() == N, "invalid length of {key}");
    let mut dst = default;
    for (to, from) in dst.iter_mut().zip(src) {
        *to = from.as_f64().context("expected number")? as f32;
    }
    Ok(dst)
}

fn texture(v: &Value, textures: &[gltf::Texture<'_>]) -> Result<Map> {
    let t = textures
        .get(index(&v["index"])?)
        .context("missing material texture")?;
    let sampler = t.sampler();
    let tr = &v["extensions"]["KHR_texture_transform"];
    ensure!(tr.is_null() || tr.is_object(), "invalid texture transform");
    let set = tr
        .get("texCoord")
        .or_else(|| v.get("texCoord"))
        .map(index)
        .transpose()?
        .unwrap_or(0);
    ensure!(set < 4, "TEXCOORD_{set} exceeds four supported UV sets");
    use gltf::texture::MinFilter as F;
    use tileink::scene3d::pbr::Minification as M;
    Ok(Map {
        image: t.source().index(),
        uv: set as u8,
        address: [sampler.wrap_s(), sampler.wrap_t()].map(|mode| match mode {
            WrappingMode::ClampToEdge => AddressMode::Clamp,
            WrappingMode::MirroredRepeat => AddressMode::Mirror,
            WrappingMode::Repeat => AddressMode::Repeat,
        }),
        nearest: sampler.mag_filter() == Some(MagFilter::Nearest),
        minification: match sampler.min_filter() {
            Some(F::Nearest) => M::Nearest,
            Some(F::Linear) => M::Linear,
            Some(F::NearestMipmapNearest) => M::NearestMipNearest,
            Some(F::LinearMipmapNearest) => M::LinearMipNearest,
            Some(F::NearestMipmapLinear) => M::NearestMipLinear,
            Some(F::LinearMipmapLinear) | None => M::LinearMipLinear,
        },
        scale: vector(tr, "scale", [1.; 2])?,
        offset: vector(tr, "offset", [0.; 2])?,
        rotation: scalar(tr, "rotation", 0.)?,
    })
}

pub(super) fn read(raw: &Value, textures: &[gltf::Texture<'_>]) -> Result<Material> {
    let e = &raw["extensions"];
    if let Some(fields) = e.as_object() {
        for (k, v) in fields {
            ensure!(
                !EXTENSIONS.contains(&k.as_str()) || v.is_object(),
                "invalid {k} object"
            );
        }
    }
    let sg = &e["KHR_materials_pbrSpecularGlossiness"];
    let legacy = sg.is_object();
    let p = if legacy {
        sg
    } else {
        &raw["pbrMetallicRoughness"]
    };
    let coat = &e["KHR_materials_clearcoat"];
    let sheen = &e["KHR_materials_sheen"];
    let film = &e["KHR_materials_iridescence"];
    let aniso = &e["KHR_materials_anisotropy"];
    let spec = &e["KHR_materials_specular"];
    let volume = &e["KHR_materials_volume"];
    let transmission = &e["KHR_materials_transmission"];
    let retro = &e["KHR_materials_retroreflection"];
    let diffuse = &e["KHR_materials_diffuse_transmission"];
    let scatter = &e["KHR_materials_subsurface"];
    let mut m = Material {
        color: vector(
            p,
            if legacy {
                "diffuseFactor"
            } else {
                "baseColorFactor"
            },
            [1.; 4],
        )?,
        metallic: if legacy {
            0.
        } else {
            scalar(p, "metallicFactor", 1.)?
        },
        roughness: if legacy {
            1. - scalar(p, "glossinessFactor", 1.)?
        } else {
            scalar(p, "roughnessFactor", 1.)?
        },
        cutoff: if raw["alphaMode"] == "MASK" {
            Some(scalar(raw, "alphaCutoff", 0.5)?)
        } else {
            None
        },
        blend: raw["alphaMode"] == "BLEND",
        double_sided: raw["doubleSided"] == true,
        ray_visible: raw["extras"]["tileinkRayVisible"] != false,
        workflow: if e["KHR_materials_unlit"].is_object() {
            Workflow::Unlit
        } else if legacy {
            Workflow::SpecularGlossiness
        } else {
            Workflow::MetallicRoughness
        },
        normal_scale: scalar(&raw["normalTexture"], "scale", 1.)?,
        occlusion: scalar(&raw["occlusionTexture"], "strength", 1.)?,
        emissive: vector(raw, "emissiveFactor", [0.; 3])?,
        emissive_strength: scalar(
            &e["KHR_materials_emissive_strength"],
            "emissiveStrength",
            1.,
        )?,
        ior: scalar(&e["KHR_materials_ior"], "ior", 1.5)?,
        specular: scalar(spec, "specularFactor", 1.)?,
        specular_color: if legacy {
            vector(sg, "specularFactor", [1.; 3])?
        } else {
            vector(spec, "specularColorFactor", [1.; 3])?
        },
        clearcoat: scalar(coat, "clearcoatFactor", 0.)?,
        coat_roughness: scalar(coat, "clearcoatRoughnessFactor", 0.)?,
        coat_normal_scale: scalar(&coat["clearcoatNormalTexture"], "scale", 1.)?,
        sheen: vector(sheen, "sheenColorFactor", [0.; 3])?,
        sheen_roughness: scalar(sheen, "sheenRoughnessFactor", 0.)?,
        anisotropy: scalar(aniso, "anisotropyStrength", 0.)?,
        rotation: scalar(aniso, "anisotropyRotation", 0.)?,
        iridescence: scalar(film, "iridescenceFactor", 0.)?,
        film_ior: scalar(film, "iridescenceIor", 1.3)?,
        film_nm: [
            scalar(film, "iridescenceThicknessMinimum", 100.)?,
            scalar(film, "iridescenceThicknessMaximum", 400.)?,
        ],
        transmission: scalar(transmission, "transmissionFactor", 0.)?,
        thickness: scalar(volume, "thicknessFactor", 0.)?,
        attenuation_color: vector(volume, "attenuationColor", [1.; 3])?,
        attenuation_distance: scalar(volume, "attenuationDistance", f32::INFINITY)?,
        dispersion: scalar(&e["KHR_materials_dispersion"], "dispersion", 0.)?,
        retroreflection: scalar(retro, "retroreflectionFactor", 0.)?,
        diffuse_transmission: scalar(diffuse, "diffuseTransmissionFactor", 0.)?,
        diffuse_color: vector(diffuse, "diffuseTransmissionColorFactor", [1.; 3])?,
        scatter_color: vector(scatter, "scatterColor", [0.; 3])?,
        scatter_distance: scalar(scatter, "scatterDistance", f32::INFINITY)?,
        ..Material::default()
    };
    for (slot, obj, key) in [
        (
            Slot::Base,
            p,
            if legacy {
                "diffuseTexture"
            } else {
                "baseColorTexture"
            },
        ),
        (
            Slot::Surface,
            p,
            if legacy {
                "specularGlossinessTexture"
            } else {
                "metallicRoughnessTexture"
            },
        ),
        (Slot::Normal, raw, "normalTexture"),
        (Slot::Occlusion, raw, "occlusionTexture"),
        (Slot::Emissive, raw, "emissiveTexture"),
        (Slot::Specular, spec, "specularTexture"),
        (Slot::SpecularColor, spec, "specularColorTexture"),
        (Slot::Coat, coat, "clearcoatTexture"),
        (Slot::CoatRoughness, coat, "clearcoatRoughnessTexture"),
        (Slot::CoatNormal, coat, "clearcoatNormalTexture"),
        (Slot::SheenColor, sheen, "sheenColorTexture"),
        (Slot::SheenRoughness, sheen, "sheenRoughnessTexture"),
        (Slot::Anisotropy, aniso, "anisotropyTexture"),
        (Slot::Iridescence, film, "iridescenceTexture"),
        (Slot::FilmThickness, film, "iridescenceThicknessTexture"),
        (Slot::Transmission, transmission, "transmissionTexture"),
        (Slot::Thickness, volume, "thicknessTexture"),
        (Slot::Retroreflection, retro, "retroreflectionTexture"),
        (
            Slot::DiffuseTransmission,
            diffuse,
            "diffuseTransmissionTexture",
        ),
        (
            Slot::DiffuseTransmissionColor,
            diffuse,
            "diffuseTransmissionColorTexture",
        ),
    ] {
        if let Some(info) = obj.get(key) {
            m.maps[slot as usize] =
                Some(texture(info, textures).with_context(|| format!("invalid {key}"))?);
        }
    }
    m.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(m)
}

pub(super) fn variants(root: &Value) -> Result<Vec<String>> {
    let v = &root["extensions"]["KHR_materials_variants"];
    if v.is_null() {
        return Ok(Vec::new());
    }
    v["variants"]
        .as_array()
        .context("missing variants")?
        .iter()
        .map(|item| {
            Ok(item["name"]
                .as_str()
                .context("missing variant name")?
                .to_owned())
        })
        .collect()
}

pub(super) fn mappings(p: &Value, variants: usize, count: usize) -> Result<Vec<(usize, usize)>> {
    let mut result = Vec::new();
    let v = &p["extensions"]["KHR_materials_variants"];
    if v.is_null() {
        return Ok(result);
    }
    let mut seen = std::collections::HashSet::new();
    for m in v["mappings"].as_array().context("missing mappings")? {
        let id = index(&m["material"])?;
        ensure!(id < count, "invalid variant material");
        for variant in m["variants"].as_array().context("invalid variant list")? {
            let key = index(variant)?;
            ensure!(
                key < variants && seen.insert(key),
                "unknown or duplicate variant"
            );
            result.push((key, id));
        }
    }
    Ok(result)
}
