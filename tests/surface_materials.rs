#![cfg(tileink_native_runtime)]
#[path = "support/graphics.rs"]
mod graphics;
use std::error::Error;
use tileink::{
    NativeContext, NativeTexture,
    scene3d::{
        pbr::{self, Attributes, Material, Slot},
        *,
    },
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Fixture {
    renderer: Renderer3D,
    target: NativeTexture,
    mesh: Mesh,
    atlas: pbr::Atlas,
    ctx: NativeContext,
}
impl Fixture {
    fn new() -> Result<Self> {
        let ctx = graphics::context()?;
        let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
            position: [x, y, 0.],
            normal: [0., 0., 1.],
            uv: [0.25, 0.],
        });
        let attrs = Attributes {
            extra_uv: [[0.75, 0.]; 3],
            tangent: [1., 0., 0., 1.],
            ..Default::default()
        };
        let mesh = Mesh::with_attributes(&ctx, &vertices, &[0, 1, 2, 0, 2, 3], &[attrs; 4])?;
        let (atlas, upload) =
            pbr::Atlas::upload(&ctx, [([2, 1], &[255, 0, 0, 128, 0, 255, 0, 255][..])])?;
        upload.wait()?;
        Ok(Self {
            renderer: Renderer3D::new(&ctx),
            target: ctx.create_texture(65, 65)?,
            mesh,
            atlas,
            ctx,
        })
    }
    fn center(&mut self, materials: &[Material], msaa4: bool) -> Result<[u8; 4]> {
        self.center_in(materials, msaa4, pbr::Scenery::default())
    }
    fn center_in(
        &mut self,
        materials: &[Material],
        msaa4: bool,
        scenery: pbr::Scenery,
    ) -> Result<[u8; 4]> {
        let chain = LodChain::new(&self.mesh);
        let instances = (0..materials.len())
            .rev()
            .map(|i| pbr::Instance {
                motion_id: i as u64,
                geometry: &chain,
                model: Mat4::from_translation(Vec3::Z * (i as f32 * 0.25)),
                material: i,
            })
            .collect::<Vec<_>>();
        let scene = pbr::Scene {
            atlas: &self.atlas,
            instances: &instances,
            materials,
            msaa: if msaa4 {
                tileink::scene3d::Msaa::X4
            } else {
                tileink::scene3d::Msaa::Off
            },
            max_error_pixels: 0.,
            max_transparent_layers: 8,
        };
        let view = View::default();
        for sub in scene
            .render(&mut self.renderer, &self.target, [65, 65], view, scenery)?
            .submissions
        {
            sub.wait()?;
        }
        Ok(self.target.readback()?.readback()?.pixels[32 * 65 + 32].to_le_bytes())
    }
}
#[test]
fn base_color_requires_only_one_pass() -> Result<()> {
    let mut f = Fixture::new()?;
    let chain = LodChain::new(&f.mesh);
    let instances = [pbr::Instance {
        motion_id: 3,
        geometry: &chain,
        material: 0,
        model: Mat4::IDENTITY,
    }];
    let materials = [Material {
        workflow: pbr::Workflow::Unlit,
        ..Material::default()
    }];
    let scene = pbr::Scene {
        atlas: &f.atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let frame = scene.render(
        &mut f.renderer,
        &f.target,
        [65, 65],
        View::default(),
        pbr::Scenery::default(),
    )?;
    assert_eq!(frame.submissions.len(), 1);
    frame.wait()?;
    f.ctx.check_validation()?;
    Ok(())
}
const fn map() -> pbr::Map {
    pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::LinearMipLinear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    }
}
#[test]
fn gpu_material_layers_share_live_texels() -> Result<()> {
    let mut f = Fixture::new()?;
    let image = f.ctx.create_texture(1, 2)?;
    assert!(pbr::Atlas::from_gpu_layers(&image, 0).is_err());
    assert!(pbr::Atlas::from_gpu_layers(&image, 3).is_err());
    f.atlas = pbr::Atlas::from_gpu_layers(&image, 2)?;
    let mut m = Material {
        workflow: pbr::Workflow::Unlit,
        ..Default::default()
    };
    let slot = Slot::Base as usize;
    m.maps[slot] = Some(map());
    assert!(f.center(std::slice::from_ref(&m), false).is_err());
    m.maps[slot] = Some(pbr::Map {
        image: 1,
        minification: pbr::Minification::Linear,
        ..map()
    });
    for color in [[0, 255, 0, 255], [0, 0, 255, 255]] {
        image
            .upload_rgba8([[255, 0, 0, 255], color].concat())?
            .wait()?;
        assert_eq!(f.center(std::slice::from_ref(&m), false)?, color);
    }
    f.ctx.check_validation()?;
    Ok(())
}

#[test]
fn independent_uv_transform_mask_blend_and_repeat() -> Result<()> {
    let mut f = Fixture::new()?;
    let mut m = Material {
        workflow: pbr::Workflow::Unlit,
        ..Default::default()
    };
    let base = Slot::Base as usize;
    m.maps[base] = Some(map());
    assert_eq!(f.center(std::slice::from_ref(&m), false)?, [255, 0, 0, 255]);
    m.cutoff = Some(0.6);
    assert_eq!(f.center(std::slice::from_ref(&m), false)?, [0; 4]);
    m.maps[base] = Some(pbr::Map { uv: 1, ..map() });
    assert_eq!(f.center(std::slice::from_ref(&m), true)?, [0, 255, 0, 255]);
    m.maps[base] = Some(pbr::Map {
        offset: [-0.5, 0.],
        ..map()
    });
    let mut front = Material {
        workflow: pbr::Workflow::Unlit,
        blend: true,
        // An exact RGBA8 value isolates reconstruction from halfway rounding.
        color: [1., 0., 0., 128. / 255.],
        ..Default::default()
    };
    let rgba = f.center(&[m, front.clone()], false)?;
    assert!(
        rgba[0].abs_diff(188) <= 1 && rgba[1].abs_diff(187) <= 1 && rgba[2] == 0 && rgba[3] == 255,
        "{rgba:?}"
    );
    for _ in 0..3 {
        assert_eq!(
            f.center(std::slice::from_ref(&front), false)?,
            [128, 0, 0, 128]
        );
    }
    front.maps[base] = Some(pbr::Map { image: 1, ..map() });
    assert!(f.center(&[front], false).is_err());
    assert!(pbr::Atlas::upload(&f.ctx, [([2, 3], &[0; 4][..])]).is_err());
    Ok(())
}

#[test]
fn base_color_is_independent_of_optical_material_parameters() -> Result<()> {
    let mut f = Fixture::new()?;
    let mut material = Material {
        color: [0.25, 0.5, 1., 1.],
        ..Default::default()
    };
    let expected = f.center(std::slice::from_ref(&material), false)?;
    assert_eq!(expected, [137, 188, 255, 255]);
    material.roughness = 0.;
    material.metallic = 1.;
    material.emissive_strength = 12.;
    material.emissive = [1.; 3];
    assert_eq!(expected, f.center(&[material], false)?);
    f.ctx.check_validation()?;
    Ok(())
}

#[test]
fn independent_sky_does_not_regrade_opaque_materials() -> Result<()> {
    let mut f = Fixture::new()?;
    let materials = [Material {
        color: [0.12, 0.35, 0.7, 1.],
        ..Default::default()
    }];
    let reference = f.center(&materials, false)?;
    let with_sky = f.center_in(
        &materials,
        false,
        pbr::Scenery {
            atmosphere: Some(pbr::Atmosphere::default()),
            ..Default::default()
        },
    )?;
    assert!(
        reference
            .iter()
            .zip(with_sky)
            .all(|(&a, b)| a.abs_diff(b) <= 1),
        "{reference:?} vs {with_sky:?}"
    );
    f.ctx.check_validation()?;
    Ok(())
}
