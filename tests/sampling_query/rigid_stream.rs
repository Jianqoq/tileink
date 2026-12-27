//! Companion to `scripts/blender/rr_quality/rigid_stream.py`. Keep the
//! submission list dynamic while the ideal reflected image remains fixed.
use super::*;
use std::{fs::File, io::Write, path::PathBuf};
use tileink::scene3d::{Msaa, Renderer3D, View, pbr};

#[test]
fn capture_streamed_reflection() -> Result<()> {
    let Some(folder) = std::env::var_os("TILEINK_STREAM_CAPTURES").map(PathBuf::from) else {
        return Ok(());
    };
    let (ctx, device) = device()?.ok_or("expected ray queries")?;
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut materials = vec![pbr::Material {
        metallic: 1.,
        roughness: 0.,
        ..Default::default()
    }];
    let mut objects = vec![pbr::Instance {
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: 0,
        motion_id: 1,
    }];
    for line in include_str!("../../scripts/blender/rr_quality/rigid_stream.txt").lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let row = line
            .split_whitespace()
            .map(str::parse::<f32>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let &[x, y, z, w, h, a, r, g, b] = row.as_slice() else {
            return Err("bad patch".into());
        };
        objects.push(pbr::Instance {
            geometry: &chain,
            model: Mat4::from_translation(Vec3::new(x, y, z))
                * Mat4::from_rotation_z(a)
                * Mat4::from_scale(Vec3::new(w / 8., h / 8., 1.)),
            material: materials.len(),
            motion_id: materials.len() as u64 + 1,
        });
        materials.push(pbr::Material {
            color: [r, g, b, 1.],
            workflow: pbr::Workflow::Unlit,
            double_sided: true,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..Default::default()
        });
    }
    let api = if cfg!(feature = "dx12") {
        "dx12"
    } else {
        "vulkan"
    };
    let size = [1920, 1080];
    let target = ctx.create_texture(size[0], size[1])?;
    for samples in [1, 4] {
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_ray_streaming(true);
        let rays = pbr::RaySettings {
            filter: Some(RayFilter::Rtxpt(RayModel::F)),
            environment: [0.; 3],
            bounces: 6,
            samples,
            ..Default::default()
        };
        for frame in 1..=30 {
            // Repeated insertion before all survivors, not only at the tail.
            let edit = (8..=25).contains(&frame) && frame % 2 == 0;
            if edit {
                objects.insert(
                    0,
                    pbr::Instance {
                        geometry: &chain,
                        model: Mat4::from_translation(Vec3::X * 40.),
                        material: 0,
                        motion_id: 1000 + u64::from(frame),
                    },
                );
            }
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &objects,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            scene
                .render_rays(&mut renderer, &target, size, View::default(), rays, &[])?
                .wait()?;
            assert_eq!(
                renderer.ray_history_index(),
                Some(frame - 1),
                "unexpected reset at {frame}"
            );
            if matches!(frame, 1 | 8 | 24 | 25 | 30) {
                let image = renderer.ray_output().ok_or("RR output missing")?;
                assert_eq!(image.size(), (size[0], size[1]));
                let bytes = device.read_f32_bytes(image)?;
                let path = folder.join(format!("{api}-{samples}-{frame}.rgba"));
                File::create_new(path)?.write_all(&bytes)?;
            }
            if edit {
                objects.remove(0);
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}
