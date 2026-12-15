//! Optional prefiltered coverage proxies supplied by the asset author.
//! Topology simplifiers preserve open borders and cannot integrate narrow
//! gaps. The ordinary glTF primitive stays the exact, interoperable LOD 0.
use super::{Attributes, Material, Primitive, Vertex, mesh};
use anyhow::{Context, Result, ensure};

use tileink::scene3d::LodErrorAxis;

fn axis(value: &serde_json::Value) -> Result<LodErrorAxis> {
    if value.is_null() {
        return Ok(LodErrorAxis::Any);
    }
    match value.as_str() {
        Some("X") => Ok(LodErrorAxis::X),
        Some("Y") => Ok(LodErrorAxis::Y),
        Some("Z") => Ok(LodErrorAxis::Z),
        _ => anyhow::bail!("LOD axis must be X, Y or Z"),
    }
}

#[derive(Clone)]
pub struct FilteredLevel {
    pub error: f32,
    pub axis: LodErrorAxis,
    pub vertices: Vec<Vertex>,
    pub attributes: Vec<Attributes>,
    pub indices: Vec<u32>,
}

fn valid(last: usize, count: usize, previous: f32, error: f32) -> bool {
    count > 0 && count < last && error.is_finite() && error > previous
}

pub(super) fn read(
    base: &mut Primitive,
    entries: &serde_json::Value,
    doc: &gltf::Gltf,
    buffers: &[Vec<u8>],
    materials: &[Material],
) -> Result<()> {
    if entries.is_null() {
        return Ok(());
    }
    let entries = entries.as_array().context("tileinkLods must be an array")?;
    ensure!(entries.len() <= 8, "too many filtered LODs");
    let mut count = base.indices.len();
    let mut last = 0.;
    for entry in entries {
        let index = entry["mesh"]
            .as_u64()
            .and_then(|id| usize::try_from(id).ok())
            .context("invalid LOD mesh index")?;
        let error = entry["error"].as_f64().context("missing LOD error")? as f32;
        let axis = axis(&entry["axis"])?;
        ensure!(
            base.lods.first().is_none_or(|v| v.axis == axis),
            "inconsistent LOD error axes"
        );
        let mesh = doc.meshes().nth(index).context("missing LOD mesh")?;
        ensure!(
            mesh.primitives().len() == 1,
            "LOD mesh needs exactly one primitive"
        );
        let source = mesh.primitives().next().context("empty LOD mesh")?;
        ensure!(source.morph_targets().len() == 0, "LOD must be rigid");
        // Compare resolved slots, including glTF's implicit default material.
        let proxy = mesh::read(source, buffers, materials, Vec::new())?;
        ensure!(
            proxy.material == base.material,
            "LOD must be rigid and share the source material"
        );
        ensure!(
            valid(count, proxy.indices.len(), last, error),
            "invalid filtered LOD order"
        );
        count = proxy.indices.len();
        last = error;
        base.lods.push(FilteredLevel {
            error,
            axis,
            vertices: proxy.vertices,
            indices: proxy.indices,
            attributes: proxy.attributes,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn implicit_material_lod_uses_the_same_default_slot() {
        let primitive = |n| serde_json::json!({"attributes":{"POSITION":0},"indices":n});
        let doc=gltf::Gltf::from_slice(&serde_json::to_vec(&serde_json::json!({
            "asset":{"version":"2.0"},
            "buffers":[{"byteLength":60}],
            "bufferViews":[{"buffer":0,"byteLength":48},{"buffer":0,"byteOffset":48,"byteLength":12}],
            "accessors":[
            {"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5123,"count":6,"type":"SCALAR"},
            {"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],
            "meshes":[{"primitives":[primitive(1)]},{"primitives":[primitive(2)]}]
        })).unwrap()).unwrap();
        let mut bytes = vec![];
        for x in [0f32, 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0.] {
            bytes.extend(x.to_le_bytes());
        }
        for i in [0u16, 1, 2, 2, 3, 0] {
            bytes.extend(i.to_le_bytes());
        }
        let buffers = [bytes];
        let mats = [Material::default()];
        let mut base = mesh::read(
            doc.meshes().next().unwrap().primitives().next().unwrap(),
            &buffers,
            &mats,
            vec![],
        )
        .unwrap();
        read(
            &mut base,
            &serde_json::json!([{"mesh":1,"error":0.1}]),
            &doc,
            &buffers,
            &mats,
        )
        .unwrap();
        assert_eq!(base.lods[0].indices, [0, 1, 2]);
    }
    #[test]
    fn directional_bounds_are_explicit_and_validated() {
        assert_eq!(axis(&serde_json::Value::Null).unwrap(), LodErrorAxis::Any);
        assert_eq!(axis(&serde_json::json!("Z")).unwrap(), LodErrorAxis::Z);
        assert!(axis(&serde_json::json!("ZX")).is_err());
        assert!(axis(&serde_json::json!(1)).is_err());
    }
    #[test]
    fn filtered_lods_require_a_reduction_and_increasing_finite_error() {
        assert!(valid(300, 120, 0., 0.01));
        for error in [0., 0.01, f32::INFINITY, f32::NAN] {
            assert!(!valid(120, 60, 0.01, error));
        }
        assert!(!valid(120, 120, 0., 1.));
        assert!(!valid(120, 0, 0., 1.));
    }
}
