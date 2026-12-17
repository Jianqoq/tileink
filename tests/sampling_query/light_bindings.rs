//! Exercise the full descriptor set including the opacity table.
use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences};
#[test]
fn light_sampling_full_bindings_keep_output_and_opacity_distinct() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    use tileink::scene3d::{Msaa, pbr};
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([1, 1], &[255; 4][..])])?;
    upload.wait()?;
    let mut cache = QueryCache::new(&d);
    let cutoff = Some(0.5);
    let opacity = 1.;
    let mut material = pbr::Material {
        cutoff,
        color: [1., 1., 1., opacity],
        ..Default::default()
    };
    material.maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: true,
        minification: pbr::Minification::default(),
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            motion_id: 1,
            material: 0,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.5),
        }],
        materials: &[material],
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [17, 11])?;
    hits.set_materials(&atlas, scene.materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lights = GpuLights::new(
        &d,
        &[Light::new(LightKind::Point { position: [0.; 3] }, [1.; 3])],
    )?;
    let mut s = GpuLightSampler::new(&hits)?;
    s.selection = LightSelection::ReGir(LightGrid {
        dimensions: [4; 3],
        origin: [-2.; 3],
        ..Default::default()
    });
    s.reuse = LightReuse::Restir(RestirLights {
        strategy: LightStrategy::Enhanced(EnhancedLights {
            prefix: PrefixProposal::Surface {
                fallback: Scatter::Lambert,
            },
            ..Default::default()
        }),
        budget: CandidateBudget::Split {
            direct: 2,
            indirect: 2,
        },
        neighbors: 1,
        ..Default::default()
    });
    for sequence in [Sequence::Pcg, Sequence::Stbn] {
        let draw = LightDraw {
            sampler: Sampler::new(31, Sequences::uniform(sequence), 4)?,
            index: 0,
            mask: 255,
        };
        s.run(view, &hits, &lights, draw)?.wait()?;
        let o = d.read_f32(s.output().unwrap())?;
        assert!(o.iter().flatten().all(|v| v.is_finite()));
        assert!(o[187..374].iter().any(|v| v[3] == 1.));
    }
    Ok(())
}
