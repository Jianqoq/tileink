#![cfg(tileink_native_runtime)]
#[path = "support/graphics.rs"]
mod graphics;
use tileink::{
    NativeContext, NativeTexture,
    scene3d::{
        pbr::{self, Attributes, Material, Workflow},
        *,
    },
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const SIZE: u32 = 65;
struct Rig {
    ctx: NativeContext,
    renderer: Renderer3D,
    target: NativeTexture,
    sky: NativeTexture,
    atlas: pbr::Atlas,
}

#[test]
fn spatial_supersampling_preserves_fractional_alpha_and_releases_the_large_surface() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let radius = SIZE as f32 / (6. * std::f32::consts::FRAC_PI_6.tan());
    let materials = [Material {
        workflow: Workflow::Unlit,
        color: [1.; 4],
        ..Default::default()
    }];
    let draws = [pbr::Instance {
        motion_id: 1,
        geometry: &chain,
        model: Mat4::from_scale(Vec3::new(0.24 / radius, 1., 1.)),
        material: 0,
    }];
    for (mode, expected) in [
        (Supersampling::Four, 128),
        (Supersampling::Two, 0),
        (Supersampling::Off, 255),
    ] {
        r.renderer.set_supersampling(mode);
        let actual = rgba(&r.render(&materials, &draws, 0.)?, 32);
        assert!(
            actual.iter().all(|x| x.abs_diff(expected) <= 1),
            "{mode:?}: {actual:?}"
        );
    }
    assert_eq!(Supersampling::Four.extent([u32::MAX, 1], 16384), None);
    assert_eq!(Supersampling::Two.extent([64, 16], 128), Some([128, 32]));
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn moving_sun_updates_the_background_and_diffuse_ibl_without_stale_views() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let mut render = |light: Vec3, background: bool| -> Result<Vec<u32>> {
        let materials = [Material {
            metallic: 0.,
            ..Default::default()
        }];
        let instances = [pbr::Instance {
            motion_id: 1,
            geometry: &chain,
            model: Mat4::from_scale(Vec3::splat(0.4)),
            material: 0,
        }];
        let scene = pbr::Scene {
            atlas: &r.atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let primary = Lighting::new(&r.sky);
        let sky = pbr::Illumination {
            atmosphere: Some(pbr::Atmosphere::default()),
            background,
            ..primary.into()
        };
        scene
            .render(
                &mut r.renderer,
                &r.target,
                [SIZE; 2],
                View {
                    light,
                    ..Default::default()
                },
                sky,
            )?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let sun = Vec3::new(-0.2, 0.2, -1.);
    let a = render(sun, true)?;
    let b = render(Vec3::new(0.2, 0.95, -1.), true)?;
    assert_eq!(a[0] >> 24, 255);
    assert_ne!(a[0], b[0]);
    // Both lights are behind the receiver. This change must come from IBL.
    assert_ne!(a[a.len() / 2], b[b.len() / 2]);
    assert_eq!(render(sun, true)?, a);
    assert_eq!(render(sun, false)?[0], 0);
    r.ctx.check_validation()?;
    Ok(())
}
#[test]
fn cloud_background_tracks_the_view_and_releases_its_extra_attachment() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let mut render = |coverage, yaw, overlap| {
        r.renderer.set_async_sky(overlap);
        let primary = Lighting::new(&r.sky);
        r.renderer.set_clouds(pbr::CloudLayer {
            coverage,
            ..Default::default()
        })?;
        let view = View::default();
        let scene = pbr::Scene {
            atlas: &r.atlas,
            materials: &[Material::default()],
            instances: &[pbr::Instance {
                motion_id: 1,
                geometry: &chain,
                model: Mat4::from_scale(Vec3::splat(0.1)),
                material: 0,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let frame = scene.render(
            &mut r.renderer,
            &r.target,
            [SIZE; 2],
            View {
                camera: Mat4::from_rotation_y(yaw) * view.camera,
                light: Vec3::new(coverage, 0.65, 0.3),
                ..view
            },
            pbr::Illumination {
                atmosphere: Some(pbr::Atmosphere::default()),
                background: true,
                ..primary.into()
            },
        )?;
        let bytes = frame.stats.surface_bytes;
        frame.wait()?;
        Result::Ok((bytes, r.target.readback()?.readback()?.pixels))
    };
    let clear = render(0., 0., false)?;
    let cloud = render(0.62, 0., false)?;
    assert!(cloud.0 > clear.0);
    assert_ne!(cloud.1, clear.1);
    assert_ne!(cloud.1, render(0.62, 0.5, false)?.1);
    assert_eq!(cloud, render(0.62, 0., false)?);
    // Repeatedly change both jobs. Waiting for the presented image must
    // observe all sky writes, including after semaphore/allocator reuse.
    for _ in 0..3 {
        assert_eq!(clear, render(0., 0., true)?);
        assert_eq!(cloud, render(0.62, 0., true)?);
    }
    r.ctx.check_validation()?;
    Ok(())
}
#[test]
fn planar_water_reflects_above_water_geometry_only_and_turns_off_cleanly() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let geometry = LodChain::new(&mesh);
    let material = Material {
        workflow: Workflow::Unlit,
        color: [1., 0., 0., 1.],
        ..Default::default()
    };
    let mut render = |height, enabled| -> Result<Vec<u32>> {
        r.renderer.set_planar_reflections(enabled);
        let scene = pbr::Scene {
            atlas: &r.atlas,
            materials: std::slice::from_ref(&material),
            instances: &[pbr::Instance {
                motion_id: 1,
                geometry: &geometry,
                model: Mat4::from_translation(Vec3::new(0., height, -5.))
                    * Mat4::from_scale(Vec3::splat(0.48)),
                material: 0,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let rig = pbr::Illumination {
            ocean: pbr::Ocean {
                enabled: true,
                wind_speed: 0.,
                ..Default::default()
            },
            ..Lighting::new(&r.sky).into()
        };
        let view = View {
            camera: Mat4::from_translation(Vec3::NEG_Y),
            ..Default::default()
        };
        scene
            .render(&mut r.renderer, &r.target, [SIZE; 2], view, rig)?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let off = render(1., false)?;
    let on = render(1., true)?;
    let mid = (SIZE * SIZE / 2) as usize;
    assert_eq!(off[..mid], on[..mid]);
    let reflected = (SIZE * 55 + SIZE / 2) as usize;
    assert!(on[reflected].to_le_bytes()[0] > off[reflected].to_le_bytes()[0]);
    assert_eq!(off, render(1., false)?);
    assert_eq!(render(-0.7, false)?, render(-0.7, true)?);
    r.ctx.check_validation()?;
    Ok(())
}
// No camera-visible mesh writes depth here. A secondary-only red panel
// must still reflect on the water and block sunlight on the opposite side.
#[test]
fn ocean_receives_independent_ray_shadows_and_reflections_on_sky_pixels() -> Result<()> {
    use pbr::trace;
    let mut r = Rig::new()?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let mesh = trace::Mesh::build(&Rig::vertices(), &[0, 1, 2, 0, 2, 3])?;
    let mat = Material {
        emissive: [1., 0., 0.],
        emissive_strength: 8.,
        ..Default::default()
    };
    let m =
        Mat4::from_translation(Vec3::new(0., 1., -5.)) * Mat4::from_scale(Vec3::new(3., 0.9, 1.));
    let world = trace::Scene::new(vec![trace::Instance::new(&mesh, m, &mat).unwrap()]);
    let mut render = |shadows, reflections| -> Result<Vec<u32>> {
        r.renderer.set_ray_effects(
            &world,
            trace::RayEffects {
                shadows,
                reflections,
                ..Default::default()
            },
        )?;
        let view = View {
            light: Vec3::new(0., 1., -2.).normalize(),
            camera: Mat4::from_translation(Vec3::NEG_Y),
            ..Default::default()
        };
        let mut light = Lighting::new(&r.sky);
        light.environment_scale = 0.;
        let rig = pbr::Illumination {
            ocean: pbr::Ocean {
                enabled: true,
                wind_speed: 0.,
                ..Default::default()
            },
            ..light.into()
        };
        scene
            .render(&mut r.renderer, &r.target, [SIZE; 2], view, rig)?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let plain = render(false, false)?;
    let spec = render(false, true)?;
    let shade = render(true, false)?;
    let lower = (SIZE * SIZE / 2) as usize;
    assert_eq!(spec[..lower], plain[..lower]);
    assert!(
        spec[lower..]
            .iter()
            .zip(&plain[lower..])
            .filter(|(a, b)| (**a & 255) > (**b & 255) + 10)
            .count()
            > 10
    );
    assert!(
        shade[lower..]
            .iter()
            .zip(&plain[lower..])
            .filter(|(a, b)| ((**a >> 8) & 255) + 3 < ((**b >> 8) & 255))
            .count()
            > 10
    );
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn wake_foam_tracks_stern_speed_and_rejects_invalid_sources() -> Result<()> {
    let mut r = Rig::new()?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let mut render = |speed| -> Result<Vec<u32>> {
        let mut ocean = pbr::Ocean {
            enabled: true,
            wind_speed: 0.,
            ..Default::default()
        };
        ocean.wakes[0] = pbr::Wake {
            stern: [0., -10.],
            velocity: [0., speed],
        };
        let view = View {
            camera: Mat4::from_translation(Vec3::NEG_Y * 2.),
            ..Default::default()
        };
        scene
            .render(
                &mut r.renderer,
                &r.target,
                [SIZE; 2],
                view,
                pbr::Illumination {
                    ocean,
                    ..Lighting::new(&r.sky).into()
                },
            )?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let still = render(0.)?;
    let moving = render(-8.)?;
    assert!(moving.iter().zip(&still).filter(|(a, b)| a != b).count() > 10);
    assert_eq!(still, render(0.)?);
    assert!(render(f32::NAN).is_err());
    Ok(())
}

// A submerged camera has a water segment even on a sky miss. Deep views
// lose the bright sky and approach the scattered body colour.
#[test]
fn submerged_camera_attenuates_air_and_sees_the_surface() -> Result<()> {
    let mut r = Rig::new()?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    // Use constant radiance so sky elevation and the solar disc cannot
    // mask a regression in the water's optical depth.
    let (sky, upload) = pbr::EnvironmentMap::integrate([1, 1], &[[1.; 3]])?.upload(&r.ctx)?;
    upload.wait()?;
    let mut render = |depth: f32| -> Result<Vec<u32>> {
        let rig = pbr::Illumination {
            environment: Some(&sky),
            ocean: pbr::Ocean {
                enabled: true,
                wind_speed: 0.,
                ..Default::default()
            },
            ..Lighting::new(&r.sky).into()
        };
        let view = View {
            light: Vec3::new(1., 1., 0.).normalize(),
            camera: Mat4::from_rotation_x(-1.2) * Mat4::from_translation(Vec3::Y * depth),
            ..Default::default()
        };
        scene
            .render(&mut r.renderer, &r.target, [SIZE; 2], view, rig)?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let near = render(0.12)?;
    let far = render(80.)?;
    let energy = |p: &[u32]| {
        p.iter()
            .map(|x| u64::from((x & 255) + ((x >> 8) & 255) + ((x >> 16) & 255)))
            .sum::<u64>()
    };
    assert!(
        energy(&near) > energy(&far) + u64::from(SIZE * SIZE) * 10,
        "near {} far {}",
        energy(&near),
        energy(&far)
    );
    assert!(energy(&far) > 0);
    assert_eq!(near, render(0.12)?);
    r.ctx.check_validation()?;
    Ok(())
}

// Water occludes the plate by more than the optical search distance.
// Its presence must not change the temporal history of open sea.
#[test]
fn moving_water_ignores_the_silhouette_of_hidden_geometry() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let mat = [Material::default()];
    let items = [pbr::Instance {
        motion_id: 5,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::new(0., -60., -160.))
            * Mat4::from_scale(Vec3::new(110., 56., 1.)),
        material: 0,
    }];
    let mut render = |covered: bool| -> Result<Vec<u32>> {
        r.renderer = Renderer3D::new(&r.ctx);
        let scene = pbr::Scene {
            atlas: &r.atlas,
            materials: &mat,
            instances: if covered { &items } else { &[] },
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let rig = pbr::Illumination {
            ocean: pbr::Ocean {
                enabled: true,
                ..Default::default()
            },
            ..Lighting::new(&r.sky).into()
        };
        for i in 0..9 {
            let view = View {
                far: 500.,
                light: Vec3::new(1., 1., 0.).normalize(),
                camera: Mat4::from_translation(Vec3::new(i as f32 * 0.02, -3., 0.)),
                ..Default::default()
            };
            scene
                .render(&mut r.renderer, &r.target, [SIZE; 2], view, rig)?
                .wait()?;
        }
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let sea = render(false)?;
    let base = render(true)?;
    let region = (SIZE as usize * 42)..(SIZE as usize * 60);
    let changed = sea[region.clone()]
        .iter()
        .zip(&base[region])
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 0, "hidden plate changed the water history");
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn spectral_water_animates_below_the_horizon_and_seeks_back_exactly() -> Result<()> {
    let mut r = Rig::new()?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let mut render = |time, wind_speed| -> Result<Vec<u32>> {
        let primary = Lighting::new(&r.sky);
        let rig = pbr::Illumination {
            ocean: pbr::Ocean {
                enabled: true,
                time,
                wind_speed,
                ..Default::default()
            },
            ..primary.into()
        };
        let view = View {
            camera: Mat4::from_translation(Vec3::NEG_Y * 3.),
            ..Default::default()
        };
        scene
            .render(&mut r.renderer, &r.target, [SIZE; 2], view, rig)?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let mid = (SIZE * SIZE / 2) as usize;
    let a = render(0., 9.)?;
    let b = render(1., 9.)?;
    assert_eq!(a[..mid], b[..mid]);
    assert!(
        a[mid..]
            .iter()
            .zip(&b[mid..])
            .filter(|(x, y)| x != y)
            .count()
            > 100
    );
    assert_eq!(a, render(0., 9.)?);
    assert_eq!(render(0., 0.)?, render(2., 0.)?);
    assert!(render(1., f32::NAN).is_err());
    r.ctx.check_validation()?;
    Ok(())
}
impl Rig {
    fn new() -> Result<Self> {
        let ctx = graphics::context()?;
        let sky = ctx.create_texture(1, 1)?;
        sky.upload_rgba8(vec![255; 4])?.wait()?;
        let checker = (0..128 * 128)
            .flat_map(|i| {
                let c = if ((i / 128) + (i % 128)) % 2 == 0 {
                    0
                } else {
                    255
                };
                [c, c, c, 255]
            })
            .collect::<Vec<_>>();
        let (atlas, upload) = pbr::Atlas::upload(&ctx, [([128, 128], checker.as_slice())])?;
        upload.wait()?;
        Ok(Self {
            renderer: Renderer3D::new(&ctx),
            target: ctx.create_texture(SIZE, SIZE)?,
            sky,
            atlas,
            ctx,
        })
    }
    fn vertices() -> [Vertex; 4] {
        [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
            position: [x, y, 0.],
            normal: [0., 0., 1.],
            uv: [x * 0.5 + 0.5, y * 0.5 + 0.5],
        })
    }
    fn quad(&self) -> Result<Mesh> {
        let vertices = Self::vertices();
        Ok(Mesh::with_attributes(
            &self.ctx,
            &vertices,
            &[0, 1, 2, 0, 2, 3],
            &[Attributes::default(); 4],
        )?)
    }
    fn render(
        &mut self,
        materials: &[Material],
        instances: &[pbr::Instance<'_>],
        radius: f32,
    ) -> Result<Vec<u32>> {
        let scene = pbr::Scene {
            atlas: &self.atlas,
            materials,
            instances,
            msaa: tileink::scene3d::Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: radius,
            max_transparent_layers: 8,
        };
        let mut light = Lighting::new(&self.sky);
        light.samples = 64;
        light.irradiance = Vec3::ZERO;
        light.exposure = 0.5;
        for sub in scene
            .render(
                &mut self.renderer,
                &self.target,
                [SIZE; 2],
                View::default(),
                light,
            )?
            .submissions
        {
            sub.wait()?;
        }
        Ok(self.target.readback()?.readback()?.pixels)
    }
}
const fn rgba(p: &[u32], x: usize) -> [u8; 4] {
    p[32 * 65 + x].to_le_bytes()
}
#[test]
fn crossing_alpha_faces_reverse_order_per_pixel_and_ignore_submission_order() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let face = |i, a| pbr::Instance {
        motion_id: i as u64,
        geometry: &chain,
        model: Mat4::from_rotation_y(a),
        material: i,
    };
    let alpha = |color| Material {
        workflow: Workflow::Unlit,
        color,
        blend: true,
        ..Default::default()
    };
    let materials = [alpha([1., 0., 0., 0.5]), alpha([0., 0., 1., 0.5])];
    let mut instances = [face(0, 0.55), face(1, -0.55)];
    let first = r.render(&materials, &instances, 0.)?;
    instances.reverse();
    let second = r.render(&materials, &instances, 0.)?;
    for x in [25, 39] {
        let pixel = rgba(&first, x);
        assert_eq!(pixel, rgba(&second, x));
        assert_eq!(pixel[0] > pixel[2], x < 32, "{pixel:?}");
        assert!(pixel[3].abs_diff(191) <= 1, "{pixel:?}");
        // Two premultiplied half-alpha layers give 2/3 and 1/3 in
        // straight linear RGB, then encode and premultiply for Canvas.
        assert!(pixel[0].max(pixel[2]).abs_diff(160) <= 1, "{pixel:?}");
        assert!(pixel[0].min(pixel[2]).abs_diff(117) <= 1, "{pixel:?}");
    }
    Ok(())
}
#[test]
fn moving_blocker_updates_nearby_contact_and_leaves_flat_surface_unchanged() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let materials = [Material {
        metallic: 0.,
        roughness: 1.,
        ..Default::default()
    }];
    let mut instances = [
        Mat4::IDENTITY,
        Mat4::from_translation(Vec3::new(0.44, 0., 0.16)) * Mat4::from_scale(Vec3::splat(0.36)),
    ]
    .map(|model| pbr::Instance {
        motion_id: u64::from(model != Mat4::IDENTITY),
        geometry: &chain,
        model,
        material: 0,
    });
    let flat = r.render(&materials, &instances, 0.)?;
    let near = r.render(&materials, &instances, 0.8)?;
    instances[1].model = Mat4::from_translation(Vec3::X * 10.);
    let moved = r.render(&materials, &instances, 0.8)?;
    assert_eq!(rgba(&moved, 32), rgba(&flat, 32));
    assert!(
        rgba(&near, 32)[0] < rgba(&flat, 32)[0],
        "{:?} {:?}",
        rgba(&near, 32),
        rgba(&flat, 32)
    );
    Ok(())
}
#[test]
fn material_sampling_uses_the_authored_base_and_tail_on_mixed_pages() -> Result<()> {
    use pbr::{AtlasImage, BlockFormat};
    let mut r = Rig::new()?;
    let base = [255, 0, 0, 255].repeat(35);
    let mips = vec![[0, 255, 0, 255].repeat(6), vec![0, 0, 255, 255]];
    let size = [7, 5];
    let bc1 = vec![
        [0, 248, 0, 0, 0, 0, 0, 0].repeat(4),
        vec![224, 7, 0, 0, 0, 0, 0, 0],
        vec![31, 0, 0, 0, 0, 0, 0, 0],
    ];
    let bc3 = bc1
        .iter()
        .map(|level| {
            level
                .as_chunks::<8>()
                .0
                .iter()
                .flat_map(|b| {
                    [255, 255, 0, 0, 0, 0, 0, 0]
                        .into_iter()
                        .chain(b.iter().copied())
                })
                .collect()
        })
        .collect::<Vec<_>>();
    let mut images = vec![AtlasImage::Rgba {
        size,
        base: &base,
        mips: &mips,
    }];
    for (format, levels) in [
        (BlockFormat::Bc1Rgb, &bc1),
        (BlockFormat::Bc3, &bc3),
        (BlockFormat::Bc1Rgb, &bc1),
    ] {
        if format.supported(&r.ctx) {
            images.push(AtlasImage::Blocks {
                size,
                format,
                levels,
            });
        }
    }
    let (atlas, upload) = pbr::Atlas::upload_images(&r.ctx, &images)?;
    upload.wait()?;
    r.atlas = atlas;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let objects = [pbr::Instance {
        motion_id: 1,
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: 0,
    }];
    for image in 0..images.len() {
        for (scale, expected) in [(0.1, [255, 0, 0, 255]), (256., [0, 0, 255, 255])] {
            let mut material = Material {
                workflow: Workflow::Unlit,
                ..Default::default()
            };
            material.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
                image,
                uv: 0,
                address: [AddressMode::Repeat; 2],
                nearest: false,
                minification: pbr::Minification::LinearMipLinear,
                offset: [0.03, 0.09],
                scale: [scale; 2],
                rotation: 0.3,
            });
            let rendered = r.render(&[material], &objects, 0.)?;
            assert_eq!(
                rgba(&rendered, 32),
                expected,
                "image {image}, scale {scale}"
            );
        }
    }
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn mip_footprints_repeat_across_negative_uvs_and_odd_sized_tails() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let objects = [pbr::Instance {
        motion_id: 1,
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: 0,
    }];
    let data: Vec<u8> = (0..67 * 29)
        .flat_map(|i| {
            [
                (i % 67 * 3) as u8,
                (i / 67 * 8) as u8,
                (i % 11 * 19) as u8,
                255,
            ]
        })
        .collect();
    let (atlas, work) = pbr::Atlas::upload(&r.ctx, [([67, 29], data.as_slice())])?;
    work.wait()?;
    r.atlas = atlas;
    for method in [
        pbr::Minification::NearestMipLinear,
        pbr::Minification::LinearMipLinear,
    ] {
        let mut draw = |offset| {
            let mut m = Material {
                workflow: Workflow::Unlit,
                ..Default::default()
            };
            m.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
                image: 0,
                uv: 0,
                address: [AddressMode::Repeat, AddressMode::Mirror],
                nearest: false,
                minification: method,
                offset,
                scale: [5.2, 2.7],
                rotation: 0.149,
            });
            r.render(&[m], &objects, 0.)
        };
        let negative = draw([-8.375, -6.25])?;
        let positive = draw([1.625, 1.75])?;
        let mut compared = 0;
        for x in 17..48 {
            let a = rgba(&negative, x);
            let b = rgba(&positive, x);
            for (l, r) in a.into_iter().zip(b) {
                assert!(l.abs_diff(r) <= 1, "{method:?} at {x}: {a:?} {b:?}");
            }
            compared += usize::from(a[3] != 0);
        }
        assert!(compared > 24);
    }
    Ok(())
}

#[test]
fn filtered_checker_preserves_linear_average_and_rough_white_metal_preserves_energy() -> Result<()>
{
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let objects = [pbr::Instance {
        motion_id: 0,
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: 0,
    }];
    let mut m = Material {
        workflow: Workflow::Unlit,
        ..Default::default()
    };
    m.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::LinearMipLinear,
        offset: [0.036, 0.087],
        scale: [8., 1.],
        rotation: 0.5,
    });
    let filtered = r.render(&[m], &objects, 0.)?;
    for x in 19..45 {
        assert!(
            rgba(&filtered, x)[0].abs_diff(188) <= 1,
            "{:?}",
            rgba(&filtered, x)
        );
    }
    for roughness in [0., 0.01, 0.4, 0.75, 1.] {
        let metal = Material {
            roughness,
            ..Default::default()
        };
        let image = r.render(&[metal], &objects, 0.)?;
        // White furnace at half exposure passed through the display fit.
        assert!(
            rgba(&image, 32)[0].abs_diff(206) <= 4,
            "{roughness} {:?}",
            rgba(&image, 32)
        );
    }
    Ok(())
}

#[test]
fn hdr_depth_rejection_keeps_alpha_holes_and_is_order_independent() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    r.renderer.set_effects(pbr::Effects {
        reflections: 0.5,
        bloom: 0.05,
        ..Default::default()
    })?;
    let draw = |index, z| pbr::Instance {
        motion_id: index as u64 + 1,
        geometry: &chain,
        material: index,
        model: Mat4::from_translation(Vec3::new(0., 0., z)),
    };
    let mat = |color| Material {
        workflow: Workflow::Unlit,
        color,
        ..Default::default()
    };
    let mut materials = [mat([0., 1., 0., 1.]), mat([1., 0., 0., 1.])];
    let front = r.render(&materials, &[draw(0, 0.)], 0.)?;
    let back = r.render(&materials, &[draw(1, -0.5)], 0.)?;
    assert_ne!(front, back);
    for reversed in [true, false] {
        let mut instances = [draw(1, -0.5), draw(0, 0.)];
        if reversed {
            instances.reverse();
        }
        materials[0].color[3] = 1.;
        assert_eq!(front, r.render(&materials, &instances, 0.)?);
        materials[0].color[3] = 0.;
        materials[0].cutoff = Some(0.5);
        assert_eq!(back, r.render(&materials, &instances, 0.)?);
    }
    Ok(())
}
// A horizontal view through thick fog must converge to one radiance on
// both sides of the sea horizon. Extinction cannot create light at night.
#[test]
fn height_fog_connects_sky_to_water_and_tracks_incident_light() -> Result<()> {
    let mut r = Rig::new()?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let mut draw = |fog, energy, height, ocean, background, fog_quality| -> Result<Vec<u32>> {
        r.renderer.set_effects(pbr::Effects {
            fog,
            fog_quality,
            ..Default::default()
        })?;
        let mut primary = Lighting::new(&r.sky);
        primary.irradiance = Vec3::splat(energy);
        let rig = pbr::Illumination {
            atmosphere: Some(pbr::Atmosphere::default()),
            background,
            ocean: pbr::Ocean {
                enabled: ocean,
                wind_speed: 0.,
                ..Default::default()
            },
            ..primary.into()
        };
        let view = View {
            camera: Mat4::from_translation(Vec3::NEG_Y * height),
            light: Vec3::new(1., 1., 0.).normalize(),
            ..Default::default()
        };
        scene
            .render(&mut r.renderer, &r.target, [SIZE; 2], view, rig)?
            .wait()?;
        Ok(r.target.readback()?.readback()?.pixels)
    };
    let sample = |image: &[u32], y: usize| {
        let [r, g, b, _] = image[y * SIZE as usize + 32].to_le_bytes();
        [r, g, b]
    };
    let dark = draw(0.12, 0., 2., true, true, pbr::FogQuality::High)?;
    assert!(
        sample(&dark, 35).iter().all(|c| *c <= 1),
        "unlit fog emitted light: {:?}",
        sample(&dark, 35)
    );
    let clear = draw(0., 3., 2., true, true, pbr::FogQuality::High)?;
    let mist = draw(0.12, 3., 2., true, true, pbr::FogQuality::High)?;
    assert_ne!(sample(&clear, 29), sample(&mist, 29), "sky bypassed fog");
    // Without shadow occluders the analytic result does not depend on the
    // sample count. Changing quality cannot change visibility or horizon alpha.
    for quality in pbr::FogQuality::ALL {
        assert_eq!(mist, draw(0.12, 3., 2., true, true, quality)?);
    }
    let horizon = sample(&mist, 32);
    assert!(horizon.iter().any(|c| *c > 10));
    for row in 31..=34 {
        let other = sample(&mist, row);
        assert!(
            horizon.iter().zip(&other).all(|(a, b)| a.abs_diff(*b) <= 5),
            "fog seam at {row}: {horizon:?} {other:?}"
        );
    }
    let above = draw(0.12, 3., 80., true, true, pbr::FogQuality::High)?;
    assert_eq!(sample(&clear, 15), sample(&above, 15));
    assert_eq!(
        draw(0.12, 3., 2., false, false, pbr::FogQuality::High)?[0],
        0,
        "keep transparent sky"
    );
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn hdr_lens_and_atmosphere_affect_only_enabled_views() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let patch = |x| pbr::Instance {
        motion_id: 1,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::new(x, 0., 0.)) * Mat4::from_scale(Vec3::splat(0.4)),
        material: 0,
    };
    let backdrop = || pbr::Instance {
        motion_id: 2,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::new(0., 0., -0.35)) * Mat4::from_scale(Vec3::splat(3.)),
        material: 1,
    };
    let mut materials = [
        Material {
            emissive: [1., 0., 0.],
            emissive_strength: 12.,
            color: [0., 0., 0., 1.],
            ..Material::default()
        },
        Material {
            color: [0.02, 0.02, 0.02, 1.],
            roughness: 0.2,
            ..Material::default()
        },
    ];
    let scene = || [patch(0.), backdrop()];
    let original = r.render(&materials, &scene(), 0.)?;
    let off = pbr::Effects::default();
    assert!(
        r.renderer
            .set_effects(pbr::Effects {
                focus: f32::NAN,
                ..off
            })
            .is_err()
    );
    for effect in [
        pbr::Effects { bloom: 0.65, ..off },
        pbr::Effects {
            aperture: 15.,
            focus: 1.,
            ..off
        },
        pbr::Effects { fog: 0.5, ..off },
        pbr::Effects { gtao: 1., ..off },
    ] {
        r.renderer.set_effects(effect)?;
        let after = r.render(&materials, &scene(), 0.)?;
        assert_ne!(after, original, "{effect:?}");
        if effect.bloom > 0. {
            assert!(rgba(&after, 42)[0] > rgba(&original, 42)[0]);
        }
        if effect.gtao > 0. {
            assert!(
                after
                    .iter()
                    .zip(&original)
                    .any(|(a, b)| a.to_le_bytes()[1] < b.to_le_bytes()[1])
            );
        }
        assert!(after.iter().all(|p| p.to_le_bytes()[3] == 255));
    }
    r.renderer
        .set_effects(pbr::Effects { shutter: 1., ..off })?;
    let start = r.render(&materials, &scene(), 0.)?;
    assert_eq!(r.render(&materials, &scene(), 0.)?, start);
    let moved = r.render(&materials, &[patch(0.32), backdrop()], 0.)?;
    r.renderer.reset_history();
    let still = r.render(&materials, &[patch(0.32), backdrop()], 0.)?;
    assert_ne!(moved, still);
    r.renderer.set_effects(off)?;
    assert_eq!(r.render(&materials, &scene(), 0.)?, original);
    r.renderer.set_effects(pbr::Effects {
        shutter: 0.6,
        reflections: 0.6,
        gtao: 0.8,
        aperture: 1.5,
        bloom: 0.3,
        fog: 0.1,
        ..off
    })?;
    materials[0].blend = true;
    materials[0].color[3] = 0.35;
    for x in [0., 0.2] {
        let image = r.render(&materials, &[patch(x), backdrop()], 0.)?;
        assert!(rgba(&image, 32)[0] > rgba(&image, 32)[1]);
    }
    r.ctx.check_validation()?;
    Ok(())
}

// A uniform translation along the optical axis changes clip w. The previous
// projection must be identical whether that motion came from the object or its pose.
#[test]
fn shutter_matches_rigid_and_morph_depth_motion() -> Result<()> {
    use deform::{Deformer, MorphDelta, Pose};
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let (d, upload) = Deformer::upload(
        &r.ctx,
        &Rig::vertices(),
        &[Attributes::default(); 4],
        &[],
        &[MorphDelta {
            position: [0., 0., 1.2],
            ..Default::default()
        }; 4],
    )?;
    upload.wait()?;
    let prev = d.stream()?;
    let current = d.stream()?;
    for (stream, w) in [(&prev, 1.), (&current, 0.)] {
        d.evaluate(
            &Pose {
                weights: vec![w],
                ..Pose::default()
            },
            stream,
        )?
        .wait()?;
    }
    let old = LodChain::new(&mesh).with_stream(&prev, None)?;
    let new = LodChain::new(&mesh).with_stream(&current, Some(&prev))?;
    let fixed = LodChain::new(&mesh);
    let mat = Material {
        workflow: Workflow::Unlit,
        ..Default::default()
    };
    r.renderer.set_effects(pbr::Effects {
        shutter: 1.,
        ..Default::default()
    })?;
    let mut frame = |geometry: &LodChain<'_>, z| {
        r.render(
            std::slice::from_ref(&mat),
            &[pbr::Instance {
                motion_id: 7,
                geometry,
                material: 0,
                model: Mat4::from_translation(Vec3::Z * z),
            }],
            0.,
        )
    };
    frame(&fixed, 1.2)?;
    let rigid = frame(&fixed, 0.)?;
    let still = frame(&fixed, 0.)?;
    frame(&old, 0.)?;
    let pose = frame(&new, 0.)?;
    let error = |a: &[u32]| {
        a.iter()
            .zip(&rigid)
            .map(|(a, b)| u32::from(a.to_le_bytes()[3].abs_diff(b.to_le_bytes()[3])))
            .sum::<u32>()
    };
    assert!(error(&still) > 1000);
    assert!(
        error(&pose) * 10 < error(&still),
        "pose error {}, no motion {}",
        error(&pose),
        error(&still)
    );
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn reflections_hit_an_elevated_emitter_but_fade_on_a_rough_surface() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let floor = Mat4::from_translation(Vec3::new(0., -0.55, 0.))
        * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::splat(2.));
    let emitter =
        Mat4::from_translation(Vec3::new(0., 0.1, -0.4)) * Mat4::from_scale(Vec3::splat(0.45));
    let instances = [floor, emitter]
        .into_iter()
        .enumerate()
        .map(|(material, model)| pbr::Instance {
            geometry: &chain,
            motion_id: material as u64,
            model,
            material,
        })
        .collect::<Vec<_>>();
    let mut materials = [
        Material {
            color: [0.03, 0.03, 0.03, 1.],
            roughness: 0.04,
            ..Material::default()
        },
        Material {
            emissive: [1., 0., 0.],
            emissive_strength: 25.,
            ..Material::default()
        },
    ];
    let mut red = Vec::new();
    for rough in [0.04, 1.] {
        materials[0].roughness = rough;
        r.renderer.set_effects(pbr::Effects::default())?;
        let before = r.render(&materials, &instances, 0.)?;
        r.renderer.set_effects(pbr::Effects {
            reflections: 1.,
            ..Default::default()
        })?;
        let after = r.render(&materials, &instances, 0.)?;
        red.push(
            after
                .iter()
                .zip(before)
                .skip(43 * 65)
                .filter(|(a, b)| a.to_le_bytes()[0].saturating_sub(b.to_le_bytes()[0]) > 10)
                .count(),
        );
    }
    assert!(red[0] > 8 && red[1] == 0, "reflected footprint {red:?}");
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn custom_fragment_program_computes_both_checker_values_with_fanout() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let geometry = LodChain::new(&mesh);
    let material = Material {
        workflow: Workflow::Unlit,
        shader: Some(std::sync::Arc::new(
            "a=checker(mul(uv,6));color=mix(rgb(0,0,1),rgb(1,0,0),a);rough=a".parse()?,
        )),
        ..Default::default()
    };
    let image = r.render(
        &[material],
        &[pbr::Instance {
            geometry: &geometry,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        }],
        0.,
    )?;
    let mut colors = [0usize; 2];
    for y in 21..44 {
        for x in 21..44 {
            match image[y * 65 + x].to_le_bytes() {
                [255, 0, 0, 255] => colors[0] += 1,
                [0, 0, 255, 255] => colors[1] += 1,
                v => panic!("unexpected unlit result {v:?}"),
            }
        }
    }
    assert!(colors.iter().all(|&n| n > 120));
    r.ctx.check_validation()?;
    Ok(())
}
#[test]
fn occlusion_preserves_a_distant_plane_during_camera_translation() -> Result<()> {
    let mut r = Rig::new()?;
    let plane = r.quad()?;
    let size = [384, 256];
    let target = r.ctx.create_texture(size[0], size[1])?;
    let geometry = LodChain::new(&plane);
    let instances = [pbr::Instance {
        motion_id: 1,
        geometry: &geometry,
        material: 0,
        model: Mat4::from_translation(Vec3::new(9., 16., -35.))
            * Mat4::from_rotation_y(0.36)
            * Mat4::from_scale(Vec3::splat(40.)),
    }];
    let mut scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[Material::default()],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 8,
    };
    // On a tilted surface, neighboring texels have different camera Z but
    // never occlude each other. Compare to the same pose under ambient light.
    for z in [14., 14.052, 14.104] {
        let view = View {
            camera: Mat4::from_translation(Vec3::new(-9., -16., -z)),
            near: 0.0005,
            far: 300.,
            ..View::default()
        };
        let mut draw = |gtao, contact| -> Result<_> {
            scene.contact_radius = contact;
            r.renderer.set_effects(pbr::Effects {
                gtao,
                ..Default::default()
            })?;
            let mut light = Lighting::new(&r.sky);
            light.irradiance = Vec3::ZERO;
            let frame = scene.render(&mut r.renderer, &target, size, view, light)?;
            for work in frame.submissions {
                work.wait()?;
            }
            Ok(target.readback()?.readback()?.pixels)
        };
        let baseline = draw(0., 0.)?;
        assert!(baseline[128 * 384 + 192].to_le_bytes()[0] > 64);
        for (gtao, contact) in [(0.45, 0.), (0., 0.65)] {
            let result = draw(gtao, contact)?;
            let peak = baseline
                .iter()
                .zip(result)
                .map(|(a, b)| a.to_le_bytes()[0].abs_diff(b.to_le_bytes()[0]))
                .max()
                .unwrap();
            assert!(
                peak <= 2,
                "false occlusion {peak} at eye Z={z}, GTAO={gtao}, contact={contact}"
            );
        }
    }
    Ok(())
}

#[test]
fn horizon_occlusion_cannot_dim_an_emissive_receiver() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let patch = |motion_id, scale, z| pbr::Instance {
        motion_id,
        geometry: &chain,
        material: 0,
        model: Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::splat(scale)),
    };
    let objects = [patch(1, 0.4, 0.), patch(2, 3., -0.35)];
    let mats = [Material {
        color: [0., 0., 0., 1.],
        metallic: 1.,
        roughness: 0.,
        emissive: [0.4, 0.4, 0.4],
        ..Default::default()
    }];
    let reference = r.render(&mats, &objects, 0.)?;
    r.renderer.set_effects(pbr::Effects {
        gtao: 1.,
        ..Default::default()
    })?;
    let result = r.render(&mats, &objects, 0.)?;
    let difference = result
        .iter()
        .zip(&reference)
        .map(|(a, b)| a.to_le_bytes()[0].abs_diff(b.to_le_bytes()[0]))
        .max()
        .unwrap();
    assert!(difference <= 1, "GTAO modulated emission by {difference}");
    Ok(())
}

#[test]
fn independent_residents_keep_local_image_slots_and_shared_depth() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let upload = |pixel: [u8; 4]| -> Result<_> {
        let (a, receipt) = pbr::Atlas::upload(&r.ctx, [([1, 1], pixel.as_slice())])?;
        receipt.wait()?;
        Ok(std::rc::Rc::new(a))
    };
    let red = upload([255, 0, 0, 255])?;
    let blue = upload([0, 0, 255, 255])?;
    assert!(
        red.with_segments(vec![
            (0..2, std::rc::Rc::clone(&blue)),
            (1..3, std::rc::Rc::clone(&blue))
        ])
        .is_err()
    );
    r.atlas = red.with_segments(vec![(1..2, blue)])?;
    let mut m = Material {
        workflow: Workflow::Unlit,
        ..Default::default()
    };
    m.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: true,
        minification: pbr::Minification::Nearest,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let materials = [m.clone(), m];
    let pair = |index| pbr::Instance {
        motion_id: index as u64 + 1,
        geometry: &chain,
        model: Mat4::from_translation(if index == 1 {
            Vec3::new(0.5, 0., 0.2)
        } else {
            Vec3::new(-0.5, 0., 0.)
        }),
        material: index,
    };
    let frame = r.render(&materials, &[pair(1), pair(0)], 0.)?;
    assert_eq!(rgba(&frame, 32), [0, 0, 255, 255]);
    assert_eq!(rgba(&frame, 17), [255, 0, 0, 255]);
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn curve_filter_conserves_projected_width_and_respects_opaque_depth() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let m = [Material {
        color: [0., 0., 0., 1.],
        workflow: Workflow::Unlit,
        ..Default::default()
    }];
    let inst = [pbr::Instance {
        motion_id: 1,
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: 0,
    }];
    let before = r.render(&m, &inst, 0.)?;
    let mut strand = curves::Strand {
        start: Vec3::new(0., -1., -0.5),
        end: Vec3::new(0., 1., -0.5),
        diameter: 0.4 * 5. * std::f32::consts::FRAC_PI_6.tan() / SIZE as f32,
        color: [1., 0., 0., 1.],
    };
    r.renderer.set_curves(&[strand], 1.)?;
    assert_eq!(before, r.render(&m, &inst, 0.)?);
    strand.start.z = 0.5;
    strand.end.z = 0.5;
    for min in [0., 0.75, 1., 2.] {
        r.renderer.set_curves(&[strand], min)?;
        let image = r.render(&m, &inst, 0.)?;
        let sum: u32 = (29..=35).map(|x| u32::from(rgba(&image, x)[0])).sum();
        assert!(
            sum.abs_diff(102) <= 2,
            "projected 0.4 px, min {min}, got {sum}/255"
        );
        if min > 1. {
            assert!(rgba(&image, 31)[0] > 0);
        }
    }
    strand.start.z = 4.;
    strand.end.z = 5.;
    r.renderer.set_curves(&[strand], 1.)?;
    assert_eq!(before, r.render(&m, &inst, 0.)?);
    strand.diameter = f32::NAN;
    assert!(r.renderer.set_curves(&[strand], 1.).is_err());
    assert!(r.renderer.set_curves(&[], -1.).is_err());
    r.renderer.set_curves(&[], 0.)?;
    assert_eq!(before, r.render(&m, &inst, 0.)?);
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn gpu_particles_are_seekable_depth_tested_and_leave_no_surface_on_disable() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let m = [Material {
        color: [0., 0., 0., 1.],
        workflow: Workflow::Unlit,
        ..Default::default()
    }];
    let inst = [pbr::Instance {
        motion_id: 1,
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: 0,
    }];
    let before = r.render(&m, &inst, 0.)?;
    let mut e = particles::Emitter {
        count: 1,
        seconds: 0.,
        radius: [0.21; 4],
        opacity: [1.; 4],
        spread: 0.,
        gravity: 0.,
        velocity: Vec3::X,
        position: -Vec3::Z * 0.4,
        trail: 0.,
        ..Default::default()
    };
    r.renderer.set_emitters(&[e])?;
    assert_eq!(before, r.render(&m, &inst, 0.)?);
    e.position.z = 0.4;
    r.renderer.set_emitters(&[e])?;
    let front = r.render(&m, &inst, 0.)?;
    assert!(rgba(&front, 32)[0] > 180);
    assert_eq!(front, r.render(&m, &inst, 0.)?);
    e.seconds = 0.5;
    r.renderer.set_emitters(&[e])?;
    let later = r.render(&m, &inst, 0.)?;
    assert_ne!(rgba(&later, 32), rgba(&front, 32));
    e.trail = 0.49;
    r.renderer.set_emitters(&[e])?;
    let trail = r.render(&m, &inst, 0.)?;
    assert!(trail.iter().zip(later).any(|(a, b)| *a > b));
    e.radius[0] = f32::NAN;
    assert!(r.renderer.set_emitters(&[e]).is_err());
    r.renderer.set_emitters(&[])?;
    assert_eq!(r.render(&m, &inst, 0.)?, before);
    Ok(())
}

#[test]
fn rr_keeps_diagonal_edges_in_focus_after_a_full_jitter_cycle() -> Result<()> {
    use pbr::trace;
    let mut r = Rig::new()?;
    if !r.ctx.supports_dlss_ray_reconstruction() {
        assert!(std::env::var_os("TILEINK_REQUIRE_RR").is_none());
        return Ok(());
    }
    let plane = r.quad()?;
    let chain = LodChain::new(&plane);
    let mesh = trace::Mesh::build(&Rig::vertices(), &[0, 1, 2, 0, 2, 3])?;
    let dark = Material {
        workflow: Workflow::Unlit,
        color: [0., 0., 0., 1.],
        ..Default::default()
    };
    let materials = [Material::default(), dark];
    let size = [640, 360];
    let target = r.ctx.create_texture(size[0], size[1])?;
    // Slant both dark wires so the visible portion changes at every
    // jitter phase. Measure the edge on both axes over several periods.
    let half = 3. * std::f32::consts::FRAC_PI_6.tan() / size[1] as f32;
    let rotation = Mat4::from_rotation_z((1.0f32 / 8.0).atan());
    let models = [
        Mat4::from_translation(-Vec3::Z) * Mat4::from_scale(Vec3::splat(3.)),
        rotation * Mat4::from_scale(Vec3::new(half, 1., 1.)),
        rotation * Mat4::from_scale(Vec3::new(1., half, 1.)),
    ];
    let instances = [0, 1, 2].map(|i| pbr::Instance {
        motion_id: i as u64 + 1,
        geometry: &chain,
        model: models[i],
        material: i.min(1),
    });
    let traced = trace::Scene::new(
        instances
            .iter()
            .map(|i| trace::Instance::new(&mesh, i.model, &materials[i.material]).unwrap())
            .collect(),
    );
    r.renderer
        .set_ray_denoiser(trace::ReconstructionMode::Dlss(trace::RayPreset::F));
    r.renderer.set_ray_effects(
        &traced,
        trace::RayEffects {
            shadows: true,
            ..Default::default()
        },
    )?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 8,
    };
    for _ in 0..32 {
        let frame = scene.render(
            &mut r.renderer,
            &target,
            size,
            View::default(),
            Lighting::new(&r.sky),
        )?;
        for work in frame.submissions {
            work.wait()?;
        }
    }
    let data = target.readback()?.readback()?;
    for horizontal in [true, false] {
        let mut contrast = 0;
        let mut reference = 0;
        for i in 32..112 {
            let value = |j| {
                let (x, y) = if horizontal {
                    (320 + i, 180 - j)
                } else {
                    (320 + j, 180 + i)
                };
                u32::from(data.pixels[(y * 640 + x) as usize].to_le_bytes()[0])
            };
            let peak = (i / 8 - 3..=i / 8 + 3).map(value).min().unwrap();
            let background = value(i / 8 + 5);
            reference += background;
            contrast += background.saturating_sub(peak);
        }
        // A one-pixel wire needs visible contrast after tone mapping.
        // Reversed jitter mixes it into the bright wall on both axes.
        assert!(
            contrast * 6 > reference,
            "lost diagonal on axis {horizontal}: {contrast} / {reference}"
        );
    }
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn external_reconstruction_uses_native_output_and_one_temporal_pass() -> Result<()> {
    use tileink::scene3d::SuperResolution as Sr;
    let mut r = Rig::new()?;
    let supported = r.ctx.supports_dlss_super_resolution();
    if std::env::var_os("TILEINK_REQUIRE_SR").is_some() {
        assert!(supported);
    }
    let plane = r.quad()?;
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[Material {
            color: [1.; 4],
            workflow: Workflow::Unlit,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            motion_id: 1,
            geometry: &LodChain::new(&plane),
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 8,
    };
    for (size, mode) in [
        ([960, 540], Sr::FsrNative),
        ([961, 541], Sr::FsrQuality),
        ([960, 540], Sr::FsrPerformance),
        ([960, 540], Sr::Dlaa),
        ([960, 540], Sr::Quality),
        ([961, 541], Sr::Balanced),
        ([960, 540], Sr::Performance),
        ([960, 540], Sr::Off),
    ] {
        r.renderer.set_super_resolution(mode);
        let input = r.renderer.render_resolution(size);
        let active = if mode.fsr() {
            r.ctx.supports_fsr()
        } else if mode == Sr::Dlaa {
            r.ctx.supports_dlaa()
        } else {
            supported && mode != Sr::Off
        };
        if mode.fsr() && std::env::var_os("TILEINK_REQUIRE_FSR").is_some() {
            assert!(active);
        }
        assert_eq!(
            input[0] < size[0] && input[1] < size[1],
            active && !matches!(mode, Sr::Dlaa | Sr::FsrNative),
            "{input:?}"
        );
        let target = r.ctx.create_texture(size[0], size[1])?;
        for _ in 0..2 {
            let work = scene.render(
                &mut r.renderer,
                &target,
                size,
                View::default(),
                Lighting::new(&r.sky),
            )?;
            let has = |name| {
                work.submissions
                    .iter()
                    .any(|s| s.pass_info().is_some_and(|i| i.0 == name))
            };
            assert_eq!(has("DLSS Super Resolution"), active && !mode.fsr());
            assert_eq!(has("FSR"), active && mode.fsr());
            work.wait()?;
        }
        let img = target.readback()?.readback()?;
        assert_eq!(img.pixels.len(), (size[0] * size[1]) as usize);
        assert_eq!(img.pixels[0], 0);
        assert!(img.pixels[(size[1] / 2 * size[0] + size[0] / 2) as usize].to_le_bytes()[0] > 10);
        // A uniform white surface against transparent black must retain
        // white straight RGB at the silhouette, even with 2x upscaling.
        if active {
            let dark = img
                .pixels
                .iter()
                .filter(|&&p| {
                    let [r, _, _, a] = p.to_le_bytes();
                    a >= 32 && u16::from(r) * 2 < u16::from(a)
                })
                .count();
            assert!(dark < 4, "{mode:?}: {dark} dark edge pixels");
        }
        r.renderer.reset_history();
    }
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn reconstruction_resolves_per_device_and_resets_for_each_model() -> Result<()> {
    use pbr::trace::{self, RayPreset as P, ReconstructionMode as Mode};
    let mut r = Rig::new()?;
    let supported = r.ctx.supports_dlss_ray_reconstruction();
    if std::env::var_os("TILEINK_REQUIRE_RR").is_some() {
        assert!(supported, "NGX availability failed");
    }
    let plane = r.quad()?;
    let mesh = trace::Mesh::build(&Rig::vertices(), &[0, 1, 2, 0, 2, 3])?;
    let mat = Material::default();
    let traced = trace::Scene::new(vec![
        trace::Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap(),
    ]);
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: std::slice::from_ref(&mat),
        instances: &[pbr::Instance {
            motion_id: 1,
            geometry: &LodChain::new(&plane),
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 8,
    };
    let size = [640, 360];
    let target = r.ctx.create_texture(size[0], size[1])?;
    for preset in [Some(P::Auto), Some(P::D), Some(P::E), Some(P::F), None] {
        r.renderer
            .set_ray_denoiser(preset.map_or(Mode::Nrd, Mode::Dlss));
        r.renderer.set_ray_effects(
            &traced,
            trace::RayEffects {
                shadows: true,
                indirect: true,
                reflections: true,
                ..Default::default()
            },
        )?;
        let upscale = matches!(preset, Some(P::F) | None);
        r.renderer.set_super_resolution(if upscale {
            tileink::scene3d::SuperResolution::Quality
        } else {
            tileink::scene3d::SuperResolution::Off
        });
        let expected = if supported && let Some(model) = preset {
            Mode::Dlss(model)
        } else if r.ctx.supports_nrd() {
            Mode::Nrd
        } else {
            Mode::Raw
        };
        for _ in 0..2 {
            let frame = scene.render(
                &mut r.renderer,
                &target,
                size,
                View::default(),
                Lighting::new(&r.sky),
            )?;
            let names: Vec<_> = frame
                .submissions
                .iter()
                .filter_map(|work| work.pass_info().map(|v| v.0))
                .collect();
            assert_eq!(
                names.contains(&"DLSS Super Resolution"),
                upscale
                    && r.ctx.supports_dlss_super_resolution()
                    && !matches!(expected, Mode::Dlss(_))
            );
            assert_eq!(
                names
                    .iter()
                    .filter(|&&name| name == "Reconstruction guides")
                    .count(),
                usize::from(matches!(expected, Mode::Dlss(_))),
                "{names:?}"
            );
            assert!(
                !names
                    .iter()
                    .any(|&name| matches!(name, "Diffuse albedo" | "Specular albedo"))
            );
            for work in frame.submissions {
                work.wait()?;
            }
            assert_eq!(r.renderer.ray_reconstruction(), Some(expected));
        }
        let image = target.readback()?.readback()?;
        assert_eq!(
            image.pixels[0], 0,
            "reconstruction replaced transparent background with black for {preset:?}"
        );
        assert!(
            image.pixels[180 * 640 + 320].to_le_bytes()[0] > 10,
            "blank output for {preset:?}"
        );
    }
    r.ctx.check_validation()?;
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn virtual_surface_ray_origin_matches_the_original_without_skipping_a_blocker() -> Result<()> {
    use pbr::trace;
    let mut r = Rig::new()?;
    let indices = [0, 1, 2, 0, 2, 3];
    let plane = Mesh::virtualized(
        &r.ctx,
        &Rig::vertices(),
        &indices,
        &[Attributes::default(); 4],
    )?;
    let source = trace::Mesh::build(&Rig::vertices(), &indices)?;
    let mat = Material::default();
    let chain = LodChain::new(&plane);
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: std::slice::from_ref(&mat),
        instances: &[pbr::Instance {
            motion_id: 1,
            geometry: &chain,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        contact_radius: 0.,
        max_transparent_layers: 8,
    };
    let mut light = Lighting::new(&r.sky);
    light.environment_scale = 0.;
    let mut check = |gap: f32| -> Result<u8> {
        let model = Mat4::from_translation(Vec3::Z * gap);
        let traced = trace::Scene::new(vec![trace::Instance::new(&source, model, &mat).unwrap()]);
        r.renderer.set_ray_effects(
            &traced,
            trace::RayEffects {
                shadows: true,
                ..Default::default()
            },
        )?;
        let stats = scene
            .render(
                &mut r.renderer,
                &r.target,
                [SIZE; 2],
                View {
                    light: Vec3::Z,
                    ..Default::default()
                },
                light,
            )?
            .wait()?;
        assert!(stats.meshlets > 0 && stats.gpu_visibility);
        let pixels = r.target.readback()?.readback()?.pixels;
        Ok(rgba(&pixels, 32)[0])
    };
    let reference = check(0.)?;
    assert!(reference > 50);
    assert!(
        check(0.002)?.abs_diff(reference) < 3,
        "a subpixel proxy offset caused self-shadowing"
    );
    assert!(check(0.3)? < reference / 2, "distant blocker lost");
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn live_camera_paths_are_gpu_resident_and_reset_on_scene_changes() -> Result<()> {
    use pbr::trace;
    let mut r = Rig::new()?;
    let vertices = [[-3., -3.], [3., -3.], [3., 3.], [-3., 3.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5; 2],
    });
    let mesh = trace::Mesh::build_shaded(&vertices, &[0, 1, 2, 0, 2, 3])?;
    // The raster list is empty. Only primary camera rays can see this emitter.
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    for color in [[1., 0., 0., 1.], [1., 0., 0., 1.], [0., 1., 0., 1.]] {
        let material = Material {
            workflow: Workflow::Unlit,
            color,
            ..Default::default()
        };
        let paths = trace::Scene::new(vec![
            trace::Instance::optical(&mesh, Mat4::IDENTITY, &material).unwrap(),
        ]);
        let light = pbr::Illumination {
            paths: Some(&paths),
            ..Lighting::new(&r.sky).into()
        };
        let frame = scene.render(
            &mut r.renderer,
            &r.target,
            [SIZE; 2],
            View::default(),
            light,
        )?;
        assert!(frame.stats.shadows);
        frame.wait()?;
        let p = rgba(&r.target.readback()?.readback()?.pixels, 32);
        let channel = usize::from(color[1] > 0.);
        assert!(p[channel] > 100 && p[1 - channel] < 10, "{p:?}");
    }
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn path_fog_uses_the_camera_hit_instead_of_the_raster_proxy() -> Result<()> {
    use pbr::trace;
    let mut r = Rig::new()?;
    r.renderer.set_effects(pbr::Effects {
        fog: 0.4,
        ..Default::default()
    })?;
    let vertices = [[-3., -3.], [3., -3.], [3., 3.], [-3., 3.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5; 2],
    });
    let mesh = trace::Mesh::build_shaded(&vertices, &[0, 1, 2, 0, 2, 3])?;
    let materials = [Material {
        workflow: Workflow::Unlit,
        color: [1., 0., 0., 1.],
        ..Default::default()
    }];
    let paths = trace::Scene::new(vec![
        trace::Instance::optical(&mesh, Mat4::IDENTITY, &materials[0]).unwrap(),
    ]);
    let proxy = r.quad()?;
    let geometry = LodChain::new(&proxy);
    let instances = [pbr::Instance {
        motion_id: 1,
        model: Mat4::from_translation(Vec3::NEG_Z),
        geometry: &geometry,
        material: 0,
    }];
    let mut render = |count| -> Result<_> {
        let scene = pbr::Scene {
            atlas: &r.atlas,
            materials: &materials,
            instances: &instances[..count],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let light = pbr::Illumination {
            paths: Some(&paths),
            ..Lighting::new(&r.sky).into()
        };
        scene
            .render(
                &mut r.renderer,
                &r.target,
                [SIZE; 2],
                View::default(),
                light,
            )?
            .wait()?;
        Ok(rgba(&r.target.readback()?.readback()?.pixels, 32))
    };
    let clear = render(0)?;
    let behind = render(1)?;
    assert!(
        clear[0].abs_diff(behind[0]) < 3 && clear[0] < 200,
        "{clear:?} {behind:?}"
    );
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn point_shadow_stops_at_the_light_and_does_not_depend_on_a_sun_map() -> Result<()> {
    use pbr::trace;
    let mut r = Rig::new()?;
    let receiver = r.quad()?;
    let geometry = LodChain::new(&receiver);
    let instances = [pbr::Instance {
        motion_id: 1,
        model: Mat4::IDENTITY,
        geometry: &geometry,
        material: 0,
    }];
    let materials = [Material {
        metallic: 0.,
        ..Default::default()
    }];
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5; 2],
    });
    let blocker = trace::Mesh::build(&vertices, &[0, 1, 2, 0, 2, 3])?;
    let mut primary = Lighting::new(&r.sky);
    primary.irradiance = Vec3::ZERO;
    primary.environment_scale = 0.;
    let lamps = [pbr::Light::Point {
        position: Vec3::Z,
        intensity: Vec3::splat(5.),
        range: 3.,
    }];
    let mut sample = |distance| -> Result<u8> {
        let rays = trace::Scene::new(vec![
            trace::Instance::new(
                &blocker,
                Mat4::from_translation(Vec3::Z * distance),
                &materials[0],
            )
            .unwrap(),
        ]);
        r.renderer.set_ray_effects(
            &rays,
            trace::RayEffects {
                shadows: true,
                ..Default::default()
            },
        )?;
        scene
            .render(
                &mut r.renderer,
                &r.target,
                [SIZE; 2],
                View::default(),
                pbr::Illumination {
                    lights: &lamps,
                    ..primary.into()
                },
            )?
            .wait()?;
        Ok(rgba(&r.target.readback()?.readback()?.pixels, 32)[0])
    };
    let blocked = sample(0.5)?;
    let lit = sample(1.5)?;
    assert!(blocked < 15 && lit > 100, "{blocked} {lit}");
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn camera_paths_filter_noise_during_camera_motion_and_switch_providers() -> Result<()> {
    use pbr::trace::{self, ReconstructionMode as Mode};
    let mut r = Rig::new()?;
    let size = [640, 360];
    let target = r.ctx.create_texture(size[0], size[1])?;
    let vertices = [[-9., -9.], [9., -9.], [9., 9.], [-9., 9.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5; 2],
    });
    let mesh = trace::Mesh::build_shaded(&vertices, &[0, 1, 2, 0, 2, 3])?;
    let material = Material {
        roughness: 0.6,
        ..Default::default()
    };
    let paths = trace::Scene::new(vec![
        trace::Instance::optical(&mesh, Mat4::IDENTITY, &material).unwrap(),
    ]);
    let scene = pbr::Scene {
        atlas: &r.atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let mut modes = vec![Mode::Raw];
    if r.ctx.supports_nrd() {
        modes.push(Mode::Nrd);
    }
    if r.ctx.supports_dlss_ray_reconstruction() {
        modes.push(Mode::Dlss(trace::RayPreset::Auto));
    }
    modes.push(Mode::Raw);
    let mut baseline = None;
    for mode in modes {
        r.renderer.set_ray_denoiser(mode);
        let mut view = View::default();
        for _ in 0..8 {
            view.camera.w_axis.x += 0.01;
            let mut light = Lighting::new(&r.sky);
            light.irradiance = Vec3::ZERO;
            let rig = pbr::Illumination {
                paths: Some(&paths),
                ..light.into()
            };
            scene
                .render(&mut r.renderer, &target, size, view, rig)?
                .wait()?;
            assert_eq!(r.renderer.ray_reconstruction(), Some(mode));
        }
        let pixels = target.readback()?.readback()?.pixels;
        let mut delta = 0.;
        let mut sum = 0.;
        for y in 120..240 {
            for x in 240..400 {
                let i = y * 640 + x;
                let value = |j: usize| f64::from(pixels[j].to_le_bytes()[1]);
                delta += (value(i) - value(i + 1)).abs();
                sum += value(i);
            }
        }
        let (raw_delta, raw_sum) = *baseline.get_or_insert((delta, sum));
        assert!(
            sum > 0. && (sum / raw_sum - 1.).abs() < 0.15,
            "{mode:?} {sum} vs {raw_sum}"
        );
        if mode != Mode::Raw {
            assert!(delta < raw_delta * 0.6, "{mode:?} {delta} vs {raw_delta}");
        }
    }
    r.ctx.check_validation()?;
    Ok(())
}
