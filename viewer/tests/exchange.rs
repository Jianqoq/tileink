use std::path::Path;
use tileink_runtime::asset::Model;

#[test]
fn ascii_binary_stl_ignore_unreliable_export_normals() {
    let ascii=b"solid plate\n facet normal 0 0 0\n outer loop\n vertex 0 0 0\n vertex 1 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid plate\n";
    let mut binary = vec![0; 80];
    binary.extend(1u32.to_le_bytes());
    for f in [0f32, 0., 0., 0., 0., 0., 1., 0., 0., 0., 1., 0.] {
        binary.extend(f.to_le_bytes());
    }
    binary.extend([0, 0]);
    for bytes in [ascii.as_slice(), binary.as_slice()] {
        let m = Model::decode("plate.STL".into(), bytes, Path::new(".")).unwrap();
        assert_eq!(m.primitives.len(), 1);
        assert_eq!(m.primitives[0].vertices[0].normal, [0., 0., 1.]);
    }
    assert!(Model::decode("plate.stl".into(), &binary[..100], Path::new(".")).is_err());
    assert!(Model::decode("empty.stl".into(), b"solid a\nendsolid a\n", Path::new(".")).is_err());
}

#[test]
fn wavefront_preserves_mtl_relative_paths_uvs_and_material_boundaries() {
    let root = std::env::temp_dir().join(format!("tileink-obj-{}", std::process::id()));
    let sub = root.join("colors");
    std::fs::create_dir_all(&sub).unwrap();
    let map = sub.join("sample.png");
    let lib = sub.join("sample.mtl");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([60, 80, 100, 255]))
        .save(&map)
        .unwrap();
    std::fs::write(
        &lib,
        "newmtl Blue\nKd 0.2 0.4 1\nNs 6\nmap_Kd sample.png\nnewmtl Red\nKd 1 0 0\n",
    )
    .unwrap();
    let bytes=b"mtllib colors/sample.mtl\no Quad\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl Blue\nf -4/1 -3/2 -2/3 -1/4\nusemtl Red\nf 1/1 2/2 3/3\n";
    let model = Model::decode("quad.obj".into(), bytes, &root).unwrap();
    assert_eq!(model.primitives.len(), 2);
    assert_eq!(model.primitives[0].indices.len(), 6);
    assert_eq!(model.primitives[0].vertices[0].uv, [0., 1.]);
    assert_eq!(
        model.images[0].rgba8(0).unwrap().as_raw(),
        &[60, 80, 100, 255]
    );
    assert_eq!(model.materials[0].roughness, 0.5);
    assert_eq!(model.material_names[model.primitives[1].material], "Red");
    assert!(Model::decode("bad.obj".into(), b"v 0 0 0\nf 1 2 3\n", &root).is_err());
    std::fs::remove_file(lib).unwrap();
    std::fs::remove_file(map).unwrap();
    std::fs::remove_dir(sub).unwrap();
    std::fs::remove_dir(root).unwrap();
}
