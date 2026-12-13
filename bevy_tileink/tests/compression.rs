use base64::{Engine, engine::general_purpose::STANDARD};
use bevy_tileink::asset::Model;
use serde_json::{Value, json};
use std::path::Path;
const POS: [[f32; 3]; 3] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
fn buffer(bytes: &[u8]) -> Value {
    json!({"byteLength":bytes.len(),"uri":format!("data:application/octet-stream;base64,{}", STANDARD.encode(bytes))})
}
fn triangle() -> Value {
    json!({"asset":{"version":"2.0"},"nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],
    "buffers":[buffer(bytemuck::cast_slice(&POS))],"bufferViews":[{"buffer":0,"byteLength":36}],
    "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
    "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]})
}
#[test]
fn data_uris_do_not_require_a_filesystem_root() -> anyhow::Result<()> {
    let missing = std::env::temp_dir()
        .join("tileink-virtual-root")
        .join("no-file");
    check(Model::decode(
        "memory.gltf".into(),
        &serde_json::to_vec(&triangle())?,
        &missing,
    )?);
    Ok(())
}

#[test]
fn queued_assets_share_data_and_track_external_buffers() -> anyhow::Result<()> {
    use bevy_tileink::asset::ModelCache;
    use std::fs;
    let dir = std::env::temp_dir().join(format!("tileink-assets-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let path = dir.join("a.gltf");
    let bin = dir.join("mesh.bin");
    let mut g = triangle();
    g["buffers"][0]["uri"] = json!("mesh.bin");
    fs::write(&path, serde_json::to_vec(&g)?)?;
    fs::write(&bin, bytemuck::cast_slice(&POS))?;
    let cache = ModelCache::new(1 << 20)?;
    let first = cache.request(&path)?;
    let second = cache.request(&path)?;
    let a = first.recv()??;
    let mut b = second.recv()??;
    assert!(std::ptr::eq(&*a, &*b));
    b.nodes[0].name = "changed".into();
    assert_ne!(a.nodes[0].name, b.nodes[0].name);
    let mut p = POS;
    p[1][0] = 0.5;
    fs::write(&bin, bytemuck::cast_slice(&p))?;
    let c = cache.request(&path)?.recv()??;
    assert_eq!(c.primitives[0].vertices[1].position[0], 0.5);
    fs::write(&bin, [])?;
    assert!(cache.request(&path)?.recv()?.is_err());
    fs::write(&bin, bytemuck::cast_slice(&POS))?;
    let tiny = ModelCache::new(1)?;
    let d = tiny.request(&path)?.recv()??;
    assert!(!std::ptr::eq(&*d, &*tiny.request(&path)?.recv()??));
    fs::remove_file(bin)?;
    fs::remove_file(path)?;
    fs::remove_dir(dir)?;
    Ok(())
}
fn load(v: &Value) -> anyhow::Result<Model> {
    Model::decode("a.gltf".into(), &serde_json::to_vec(v)?, Path::new("."))
}
fn check(m: Model) {
    let p = &m.primitives[0];
    assert_eq!(p.indices.len(), 3);
    for v in POS {
        assert!(
            p.indices
                .iter()
                .any(|i| p.vertices[*i as usize].position == v)
        );
    }
}
#[test]
fn meshopt_without_fallback_and_corrupt_stream() -> anyhow::Result<()> {
    let mut g = triangle();
    let stream = meshopt::encode_vertex_buffer(&POS).unwrap();
    let name = "EXT_meshopt_compression";
    g["extensionsUsed"] = json!([name]);
    g["extensionsRequired"] = json!([name]);
    g["buffers"] =
        json!([buffer(&stream),{"byteLength":36,"extensions":{(name):{"fallback":true}}}]);
    let view = &mut g["bufferViews"][0];
    view["buffer"] = json!(1);
    view["extensions"][name] =
        json!({"buffer":0,"byteLength":stream.len(),"byteStride":12,"count":3,"mode":"ATTRIBUTES"});
    check(load(&g)?);
    g["bufferViews"][0]["extensions"][name]["byteLength"] = json!(1);
    assert!(load(&g).is_err());
    Ok(())
}
#[test]
fn draco_only_glb_roundtrip() -> anyhow::Result<()> {
    use draco_gltf::*;
    let mut g = import_slice(&serde_json::to_vec(&triangle())?, None)?;
    g.compress_primitive(MeshIndex(0), 0, CompressionOptions::default())?;
    assert_eq!(g.draco_primitives().count(), 1);
    let glb = g.to_bytes(OutputFormat::GlbV2)?;
    check(Model::decode("a.glb".into(), &glb, Path::new("."))?);
    Ok(())
}
#[test]
fn rgba8_ktx2_keeps_alpha_and_basis_takes_precedence_over_a_core_source() -> anyhow::Result<()> {
    // A 1x1 RGBA8 level with four DFD samples, followed by its texel.
    let mut b = vec![0; 200];
    b[..12].copy_from_slice(b"\xabKTX 20\xbb\r\n\x1a\n");
    for (p, n) in [
        (12, 37u32),
        (16, 1),
        (20, 1),
        (24, 1),
        (36, 1),
        (40, 1),
        (48, 104),
        (52, 92),
        (80, 196),
        (88, 4),
        (96, 4),
        (104, 92),
        (112, 88 << 16 | 2),
        (116, 0x010101),
        (124, 4),
    ] {
        b[p..p + 4].copy_from_slice(&n.to_le_bytes());
    }
    for (i, channel) in [0, 1, 2, 15].into_iter().enumerate() {
        let at = 132 + 16 * i;
        b[at] = 8 * i as u8;
        b[at + 2] = 7;
        b[at + 3] = channel;
        b[at + 12] = 255;
    }
    b[196..].copy_from_slice(&[8, 16, 32, 64]);
    let mut g = triangle();
    let image = |b: &[u8]| json!({"mimeType":"image/ktx2","uri":format!("data:image/ktx2;base64,{}",STANDARD.encode(b))});
    g["images"] = json!([image(&b), image(&block())]);
    g["textures"] = json!([{"source":0,"extensions":{"KHR_texture_basisu":{"source":1}}}]);
    g["extensionsUsed"] = json!(["KHR_texture_basisu"]);
    g["materials"] = json!([{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}]);
    let m = load(&g)?;
    assert_eq!(m.images[0].rgba8(0)?.as_raw(), &[8, 16, 32, 64]);
    assert_eq!(
        m.materials[0].maps.iter().flatten().next().unwrap().image,
        1
    );
    b[24..28].copy_from_slice(&8193u32.to_le_bytes());
    g["images"][0] = image(&b);
    assert!(load(&g).is_err());
    Ok(())
}

#[test]
fn compressed_level_sizes_include_edge_blocks_and_validate_the_tail() -> anyhow::Result<()> {
    use bevy_tileink::asset::MaterialImage;
    use tileink::scene3d::pbr::BlockFormat;
    let mut bytes = block();
    // Extend the index with one independent mip. Levels are stored smallest first.
    bytes.splice(104..104, [0; 24]);
    bytes.resize(232, 0);
    for (off, n) in [
        (12, 133u32),
        (20, 7),
        (24, 5),
        (40, 2),
        (48, 128),
        (80, 200),
        (88, 32),
        (96, 32),
        (104, 192),
        (112, 8),
        (120, 8),
        (140, 0x020180),
        (148, 8),
    ] {
        bytes[off..off + 4].copy_from_slice(&n.to_le_bytes());
    }
    bytes[192..200].copy_from_slice(&[224, 7, 0, 0, 0, 0, 0, 0]);
    bytes[200..].copy_from_slice(&[0, 248, 0, 0, 0, 0, 0, 0].repeat(4));
    let image = MaterialImage::decode(&bytes)?;
    assert_eq!(image.block_format(), Some(BlockFormat::Bc1Rgba));
    assert_eq!(image.level_count(), 2);
    assert_eq!(image.rgba8(0)?.as_raw(), &[255, 0, 0, 255].repeat(35));
    assert_eq!(image.rgba8(1)?.as_raw(), &[0, 255, 0, 255].repeat(6));
    assert!(image.rgba8(2).is_err());
    let fallback = image.for_target(|_| false)?;
    assert_eq!(fallback.block_format(), None);
    assert_eq!(fallback.rgba8(1)?, image.rgba8(1)?);
    bytes[112] = 7;
    assert!(MaterialImage::decode(&bytes).is_err());
    Ok(())
}

// KTX2 with a single UASTC solid-colour block (mode 8). Distinct channels
// detect swizzling, lost alpha and accidental transfer-function conversion.
fn block() -> Vec<u8> {
    let mut b = vec![0; 176];
    b[..12].copy_from_slice(b"\xabKTX 20\xbb\r\n\x1a\n");
    for (p, n) in [
        (16, 1u32),
        (20, 4),
        (24, 4),
        (36, 1),
        (40, 1),
        (48, 104),
        (52, 44),
        (80, 160),
        (88, 16),
        (96, 16),
        (104, 44),
        (112, 40 << 16 | 2),
        (116, 0x0201a6),
        (120, 0x0303),
        (124, 16),
        (132, 0x037f0000),
        (144, u32::MAX),
    ] {
        b[p..p + 4].copy_from_slice(&n.to_le_bytes());
    }
    b[160..168].copy_from_slice(&(0x17u64 | (0x88332211 << 5)).to_le_bytes());
    b
}
#[test]
fn basis_selects_an_available_format_and_retains_its_source() -> anyhow::Result<()> {
    use tileink::scene3d::pbr::BlockFormat as F;
    let image = bevy_tileink::asset::MaterialImage::decode(&block())?;
    assert_eq!(image.block_format(), Some(F::Bc7));
    for format in [Some(F::Bc7), Some(F::Astc4x4), Some(F::Etc2Rgba), None] {
        let adapted = image.for_target(|f| Some(f) == format)?;
        assert_eq!(adapted.block_format(), format);
        assert_eq!(adapted.rgba8(0)?.as_raw(), &[17, 34, 51, 136u8].repeat(16));
    }
    Ok(())
}

#[test]
fn basis_required_without_fallback_rejects_short_images() -> anyhow::Result<()> {
    let mut g = triangle();
    let name = "KHR_texture_basisu";
    g["textures"] = json!([{"extensions":{(name):{"source":0}}}]);
    g["extensionsUsed"] = json!([name]);
    g["extensionsRequired"] = json!([name]);
    let mut bytes = block();
    let image = |b: &[u8]| json!([{"mimeType":"image/ktx2","uri":format!("data:image/ktx2;base64,{}",STANDARD.encode(b))}]);
    g["images"] = image(&bytes);
    let m = load(&g)?;
    assert_eq!(
        m.images[0].rgba8(0)?.as_raw(),
        &[17, 34, 51, 136u8].repeat(16)
    );
    bytes.pop();
    g["images"] = image(&bytes);
    assert!(load(&g).is_err());
    Ok(())
}
