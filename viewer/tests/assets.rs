use base64::{Engine, engine::general_purpose::STANDARD};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use tileink::scene3d::pbr::Workflow;
use tileink_runtime::asset::Model;

fn geometry() -> Vec<u8> {
    [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect()
}
fn model() -> Value {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([12, 34, 56, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"translation":[1,2,3],"children":[1,2]},{"mesh":0},{"mesh":0,"translation":[4,0,0]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"material":0}]}],
        "buffers":[{"byteLength":60}],
        "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteLength":24,"byteOffset":36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}],
        "materials":[{"alphaMode":"MASK","pbrMetallicRoughness":{"metallicFactor":0.3,"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":0}}}],
        "textures":[{"source":0}],"images":[{"uri": format!("data:image/png;base64,{}",STANDARD.encode(png.get_ref()))}]
    })
}
fn glb() -> Vec<u8> {
    let mut json = model().to_string().into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let blob = geometry();
    let mut data = b"glTF".to_vec();
    for n in [
        2,
        28 + json.len() as u32 + blob.len() as u32,
        json.len() as u32,
    ] {
        data.extend(n.to_le_bytes());
    }
    data.extend(b"JSON");
    data.extend(json);
    data.extend((blob.len() as u32).to_le_bytes());
    data.extend(b"BIN\0");
    data.extend(blob);
    data
}
fn embedded() -> Value {
    let mut doc = model();
    doc["buffers"][0]["uri"] = json!(format!(
        "data:application/octet-stream;base64,{}",
        STANDARD.encode(geometry())
    ));
    doc
}
#[test]
fn fallback_only_consumes_a_row_when_used() {
    let mut doc = embedded();
    let decode = |doc: &Value| {
        Model::decode(
            "Triangle".into(),
            doc.to_string().as_bytes(),
            std::path::Path::new("."),
        )
    };
    let explicit = decode(&doc).unwrap();
    assert_eq!(explicit.materials.len(), 1);
    doc["meshes"][0]["primitives"][0]
        .as_object_mut()
        .unwrap()
        .remove("material");
    let implicit = decode(&doc).unwrap();
    assert_eq!(implicit.material_names, ["Material 1", "Default"]);
    assert_eq!(implicit.primitives[0].material, 1);
    doc["materials"] = json!(vec![json!({}); 16383]);
    assert!(decode(&doc).is_err());
    doc["meshes"][0]["primitives"][0]["material"] = json!(16382);
    assert_eq!(decode(&doc).unwrap().materials.len(), 16383);
}

#[test]
fn gltf_glb_and_external_files_share_mesh_hierarchy_and_materials() {
    let root = std::env::temp_dir().join(format!("tileink-viewer-test-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut local = model();
    local["buffers"][0]["uri"] = json!("a%20b.bin");
    let bin = root.join("a b.bin");
    std::fs::write(&bin, geometry()).unwrap();
    for data in [
        glb(),
        embedded().to_string().into_bytes(),
        local.to_string().into_bytes(),
    ] {
        let asset = Model::decode("Triangle".into(), &data, &root.canonicalize().unwrap()).unwrap();
        let world = asset.world(&[Mat4::from_translation(Vec3::Y)]);
        assert_eq!(world[2].transform_point3(Vec3::ZERO), Vec3::new(5., 3., 3.));
        assert_eq!(asset.primitives.len(), 1);
        assert_eq!(asset.primitives[0].vertices[0].normal, [0., 0., 1.]);
        assert_eq!(asset.materials[0].cutoff, Some(0.5));
        assert_eq!(asset.materials[0].metallic, 0.3);
        assert_eq!(
            asset.images[0].rgba8(0).unwrap().as_raw(),
            &[12, 34, 56, 255]
        );
        assert_eq!(
            asset.bounds(&world, Some(1)).unwrap().0,
            Vec3::new(1.5, 3.5, 3.)
        );
    }
    std::fs::remove_file(bin).unwrap();
    std::fs::remove_dir(root).unwrap();
}
#[test]
fn rejects_broken_views_cycles_and_external_schemes() {
    let root = std::env::current_dir().unwrap();
    for (pointer, value) in [
        ("/bufferViews/0/byteLength", json!(999)),
        ("/nodes/0/children", json!([0])),
        ("/accessors/1/count", json!(999)),
        ("/buffers/0/uri", json!("https://example.com/a")),
        ("/buffers/0/uri", json!("%2e%2e/Cargo.toml")),
    ] {
        let mut data = embedded();
        *data.pointer_mut(pointer).unwrap() = value;
        assert!(Model::decode("".into(), data.to_string().as_bytes(), &root).is_err());
    }
    assert!(Model::decode("".into(), &glb()[..28], &root).is_err());
}

fn decode(doc: &Value) -> anyhow::Result<Model> {
    Model::decode(
        "Layers.gltf".into(),
        doc.to_string().as_bytes(),
        &std::env::current_dir()?,
    )
}
#[test]
fn surface_channels_transforms_and_variant_selection() {
    use tileink::scene3d::pbr::Slot;
    let mut doc = embedded();
    doc["extensionsRequired"] = json!([
        "KHR_materials_clearcoat",
        "KHR_texture_transform",
        "KHR_materials_variants"
    ]);
    doc["extensions"] =
        json!({"KHR_materials_variants":{"variants":[{"name":"Red"},{"name":"Original"}]}});
    let p = &mut doc["meshes"][0]["primitives"][0];
    p["extensions"] =
        json!({"KHR_materials_variants":{"mappings":[{"material":1,"variants":[0]}]}});
    p["attributes"]["TEXCOORD_1"] = json!(1);
    doc["materials"][0]["normalTexture"] = json!({"index":0,"scale":0.3,"extensions":{"KHR_texture_transform":{"texCoord":1,"offset":[0.2,-0.1],"scale":[1,2],"rotation":1.57}}});
    doc["materials"][0]["occlusionTexture"] = json!({"index":0,"strength":0.6});
    doc["materials"][0]["emissiveFactor"] = json!([1, 0, 0]);
    doc["materials"][0]["emissiveTexture"] = json!({"index":0});
    doc["materials"][0]["extensions"] = json!({
        "KHR_materials_clearcoat":{"clearcoatFactor":0.5,"clearcoatRoughnessFactor":0.2,"clearcoatNormalTexture":{"index":0,"scale":0.8}},
        "KHR_materials_sheen":{"sheenColorFactor":[0.3,0.5,0.9],"sheenRoughnessTexture":{"index":0}},
        "KHR_materials_emissive_strength":{"emissiveStrength":8},
        "KHR_materials_ior":{"ior":1.7},
        "KHR_materials_volume":{"thicknessFactor":0.3,"attenuationDistance":0.4},
        "KHR_materials_transmission":{"transmissionFactor":0.7,"transmissionTexture":{"index":0}},
        "KHR_materials_dispersion":{"dispersion":4},
        "KHR_materials_iridescence":{"iridescenceFactor":0.9,"iridescenceThicknessMaximum":510},
        "KHR_materials_anisotropy":{"anisotropyStrength":0.4,"anisotropyTexture":{"index":0}},
        "KHR_materials_specular":{"specularFactor":0.5,"specularColorTexture":{"index":0}},
        "KHR_materials_retroreflection":{"retroreflectionFactor":0.1},
        "KHR_materials_diffuse_transmission":{"diffuseTransmissionFactor":0.2},
        "KHR_materials_subsurface":{"scatterDistance":0.05,"scatterColor":[0.2,0.1,0.1]}
    });
    doc["materials"].as_array_mut().unwrap().push(
        json!({"alphaMode":"BLEND","doubleSided":true,"extensions":{"KHR_materials_unlit":{}}}),
    );
    let asset = decode(&doc).unwrap();
    let m = &asset.materials[0];
    let normal = m.maps[Slot::Normal as usize].unwrap();
    assert_eq!(
        (normal.uv, normal.offset, normal.scale),
        (1, [0.2, -0.1], [1., 2.])
    );
    assert_eq!(
        [
            m.normal_scale,
            m.occlusion,
            m.emissive_strength,
            m.clearcoat,
            m.coat_normal_scale,
            m.ior
        ],
        [0.3, 0.6, 8., 0.5, 0.8, 1.7]
    );
    assert_eq!(
        [
            m.transmission,
            m.thickness,
            m.dispersion,
            m.film_nm[1],
            m.anisotropy,
            m.specular
        ],
        [0.7, 0.3, 4., 510., 0.4, 0.5]
    );
    assert_eq!(
        [
            m.sheen[1],
            m.retroreflection,
            m.diffuse_transmission,
            m.scatter_distance
        ],
        [0.5, 0.1, 0.2, 0.05]
    );
    assert_eq!(asset.variants, ["Red", "Original"]);
    assert_eq!(asset.primitives[0].selected(Some(0)), 1);
    assert_eq!(asset.primitives[0].selected(Some(1)), 0);
    assert!(
        asset.materials[1].workflow == Workflow::Unlit
            && asset.materials[1].blend
            && asset.materials[1].double_sided
    );
    assert_eq!(asset.primitives[0].attributes[1].extra_uv[0], [1., 0.]);
    let mapping = &mut doc["meshes"][0]["primitives"][0]["extensions"]["KHR_materials_variants"]["mappings"]
        [0];
    mapping["variants"] = json!([0, 0]);
    assert!(decode(&doc).is_err());
}

#[test]
fn archived_workflow_and_invalid_extension_inputs() {
    let mut doc = embedded();
    doc["materials"][0]["extensions"] = json!({"KHR_materials_pbrSpecularGlossiness":{
        "diffuseFactor":[0.5,0.5,1,1],"specularFactor":[1,0,1],"glossinessFactor":0.75,"specularGlossinessTexture":{"index":0}
    }});
    let asset = decode(&doc).unwrap();
    let m = &asset.materials[0];
    assert_eq!(m.workflow, Workflow::SpecularGlossiness);
    assert_eq!(m.roughness, 0.25);
    assert_eq!(m.specular_color, [1., 0., 1.]);
    for ext in [
        json!({"KHR_materials_ior":{"ior":0.5}}),
        json!({"KHR_materials_volume":{"attenuationDistance":0}}),
        json!({"KHR_materials_iridescence":{"iridescenceThicknessMaximum":10}}),
        json!({"KHR_materials_clearcoat":{"clearcoatTexture":{"index":88}}}),
        json!({"KHR_materials_sheen":{"sheenColorTexture":{"index":0,"texCoord":2}}}),
        json!({"KHR_materials_anisotropy":{"anisotropyStrength":-1}}),
    ] {
        doc["materials"][0]["extensions"] = ext;
        assert!(decode(&doc).is_err());
    }
    let mut doc = embedded();
    doc["extensionsRequired"] = json!(["KHR_nonexistent"]);
    assert!(decode(&doc).is_err());
}

#[test]
fn multiple_vertex_color_sets_survive_flat_normals_and_use_explicit_sampler_modes() {
    use tileink::scene3d::pbr::{Minification, Slot};
    let mut doc = embedded();
    let mut bytes = geometry();
    bytes.extend([255, 0, 0, 255].repeat(3));
    bytes.extend([0, 255, 0, 255].repeat(3));
    doc["buffers"][0] = json!({"byteLength":bytes.len(),"uri":format!("data:application/octet-stream;base64,{}",STANDARD.encode(bytes))});
    for i in 0..2 {
        doc["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(json!({"buffer":0,"byteOffset":60+i*12,"byteLength":12}));
        doc["accessors"].as_array_mut().unwrap().push(json!({"bufferView":2+i,"componentType":5121,"count":3,"normalized":true,"type":"VEC4"}));
        doc["meshes"][0]["primitives"][0]["attributes"][format!("COLOR_{i}")] = json!(2 + i);
    }
    doc["samplers"] = json!([{"magFilter":9728,"minFilter":9985}]);
    doc["textures"][0]["sampler"] = json!(0);
    let scene = decode(&doc).unwrap();
    let p = &scene.primitives[0];
    assert_eq!(p.attributes[0].color, [1., 0., 0., 1.]);
    assert_eq!(p.colors[0][0], [0., 1., 0., 1.]);
    let map = scene.materials[0].maps[Slot::Base as usize].unwrap();
    assert!(map.nearest && matches!(map.minification, Minification::LinearMipNearest));
    doc["accessors"][3]["count"] = json!(1);
    assert!(decode(&doc).is_err());
}
