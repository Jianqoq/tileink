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
fn taa_reprojects_moving_detail_across_draw_reordering_and_rejects_new_surfaces() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let mut patterned = Material {
        workflow: Workflow::Unlit,
        ..Default::default()
    };
    // Deliberately undersample a checker. Integer object motion must carry
    // prior samples with it, even when two draws share the same mesh.
    patterned.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: true,
        minification: pbr::Minification::Nearest,
        offset: [0.031, 0.039],
        scale: [0.41, 0.33],
        rotation: 0.13,
    });
    let blue = Material {
        workflow: Workflow::Unlit,
        color: [0., 0., 1., 1.],
        ..Default::default()
    };
    let mats = [patterned, blue];
    let subject = |id, x| pbr::Instance {
        motion_id: id,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::X * x),
        material: 0,
    };
    let wall = || pbr::Instance {
        motion_id: 8,
        geometry: &chain,
        model: Mat4::from_translation(-Vec3::Z) * Mat4::from_scale(Vec3::splat(2.)),
        material: 1,
    };
    let step = 6. * (std::f32::consts::FRAC_PI_6).tan() / SIZE as f32;
    let id = u64::MAX - 3;
    r.renderer.set_anti_aliasing(AntiAliasing::Taa);
    assert!(
        r.render(&mats, &[subject(id, 0.), subject(id, step)], 0.)
            .is_err()
    );
    let first = r.render(&mats, &[subject(id, 0.), wall()], 0.)?;
    let moved = r.render(&mats, &[wall(), subject(id, 3. * step)], 0.)?;
    r.renderer.reset_history();
    r.render(&mats, &[subject(id, 0.), wall()], 0.)?;
    let fresh = r.render(&mats, &[wall(), subject(77, 3. * step)], 0.)?;
    let mut changed = 0;
    for y in 20..45 {
        for x in 24..44 {
            let i = y * 65 + x;
            let old = first[i - 3].to_le_bytes()[0];
            let now = fresh[i].to_le_bytes()[0];
            let history = moved[i].to_le_bytes()[0];
            assert!(now == 0 || now == 255, "new object retained stale color");
            if old == now {
                assert!(
                    history.abs_diff(now) <= 1,
                    "incorrect reprojected checker texel at {x} {y}"
                );
            } else {
                changed += 1;
                // Variance clipping may reduce the history weight below 1/2.
                // It must not omit the matching detail or outweigh the new sample.
                assert!(
                    (1..=128).contains(&history.abs_diff(now)),
                    "missed moving history at {x} {y}: {history}"
                );
            }
        }
    }
    assert!(changed > 50, "missing temporal signal");
    // Previously hidden wall appears where the object moved away.
    assert_eq!(rgba(&moved, 15), [0, 0, 255, 255]);
    assert_eq!(rgba(&r.render(&mats, &[wall()], 0.)?, 32), [0, 0, 255, 255]);
    r.ctx.check_validation()?;
    Ok(())
}

#[test]
fn smaa_diagonal_coverage_handles_both_slopes_and_clean_interiors() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let objects = [pbr::Instance {
        motion_id: 0,
        geometry: &chain,
        model: Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4),
        material: 0,
    }];
    let white = [Material {
        workflow: Workflow::Unlit,
        color: [1.; 4],
        ..Default::default()
    }];
    r.renderer.set_anti_aliasing(AntiAliasing::Smaa);
    let frame = r.render(&white, &objects, 0.)?;
    assert_eq!(rgba(&frame, 32), [255; 4]);
    assert_eq!(rgba(&frame, 0), [0; 4]);
    let mut quadrants = [0; 4];
    for (i, c) in frame.iter().enumerate() {
        let [red, _, _, a] = c.to_le_bytes();
        assert_eq!(red, a);
        if (1..255).contains(&a) {
            quadrants[usize::from(i % 65 > 32) + 2 * usize::from(i / 65 > 32)] += 1;
        }
    }
    assert!(quadrants.iter().all(|&n| n >= 12), "{quadrants:?}");
    r.ctx.check_validation()?;
    Ok(())
}
#[test]
fn subpixel_motion_accumulates_silhouette_coverage_instead_of_flickering() -> Result<()> {
    let mut r = Rig::new()?;
    let mesh = r.quad()?;
    let chain = LodChain::new(&mesh);
    let white = [Material {
        workflow: Workflow::Unlit,
        color: [1.; 4],
        ..Default::default()
    }];
    let radius = SIZE as f32 / (6. * std::f32::consts::FRAC_PI_6.tan());
    r.renderer.set_anti_aliasing(AntiAliasing::Taa);
    let mut filtered = 0.;
    let mut binary = 0.;
    for i in 0..24 {
        let shift = (i - 7_i32).max(0) as f32 * 0.375;
        let object = pbr::Instance {
            motion_id: 42,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::X * (shift / radius)),
            material: 0,
        };
        let frame = r.render(&white, &[object], 0.)?;
        if i < 8 {
            continue;
        }
        for x in 48..62 {
            let coverage = (SIZE as f32 * 0.5 + radius + shift - x as f32).clamp(0., 1.);
            let value = f32::from(rgba(&frame, x)[3]) / 255.;
            filtered += (value - coverage).powi(2);
            binary += (coverage.round() - coverage).powi(2);
        }
    }
    assert!(
        filtered < binary,
        "filtered edge error {filtered}, unfiltered {binary}"
    );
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
    fn quad(&self) -> Result<Mesh> {
        let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
            position: [x, y, 0.],
            normal: [0., 0., 1.],
            uv: [x * 0.5 + 0.5, y * 0.5 + 0.5],
        });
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
