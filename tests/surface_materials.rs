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
    sky: NativeTexture,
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
        let sky = ctx.create_texture(1, 1)?;
        sky.upload_rgba8(vec![255; 4])?.wait()?;
        let (atlas, upload) =
            pbr::Atlas::upload(&ctx, [([2, 1], &[255, 0, 0, 128, 0, 255, 0, 255][..])])?;
        upload.wait()?;
        Ok(Self {
            renderer: Renderer3D::new(&ctx),
            target: ctx.create_texture(65, 65)?,
            sky,
            mesh,
            atlas,
            ctx,
        })
    }
    fn center(&mut self, materials: &[Material], msaa4: bool) -> Result<[u8; 4]> {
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
            contact_radius: 0.,
            max_transparent_layers: 8,
        };
        let mut light = Lighting::new(&self.sky);
        light.environment_scale = 0.2;
        let view = View {
            light: Vec3::new(0.3, 0.1, 1.),
            ..View::default()
        };
        for sub in scene
            .render(&mut self.renderer, &self.target, [65, 65], view, light)?
            .submissions
        {
            sub.wait()?;
        }
        Ok(self.target.readback()?.readback()?.pixels[32 * 65 + 32].to_le_bytes())
    }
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
fn independent_uv_transform_mask_blend_and_temporal_resolve() -> Result<()> {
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
    f.renderer.set_anti_aliasing(AntiAliasing::Taa);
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
fn layered_lobes_change_the_shaded_radiance() -> Result<()> {
    let mut f = Fixture::new()?;
    let m = Material {
        color: [0.2, 0.25, 0.32, 1.],
        metallic: 0.1,
        roughness: 0.44,
        ..Default::default()
    };
    let reference = f.center(std::slice::from_ref(&m), false)?;
    assert_eq!(reference[3], 255);
    for (label, layer) in [
        (
            "coat",
            Material {
                clearcoat: 1.,
                coat_roughness: 0.37,
                ..m.clone()
            },
        ),
        (
            "unlit",
            Material {
                workflow: pbr::Workflow::Unlit,
                ..m.clone()
            },
        ),
        (
            "emissive",
            Material {
                emissive: [0.8, 0., 0.],
                emissive_strength: 3.,
                ..m.clone()
            },
        ),
        (
            "specular",
            Material {
                specular: 0.,
                ..m.clone()
            },
        ),
        (
            "ior",
            Material {
                ior: 2.4,
                ..m.clone()
            },
        ),
        (
            "film",
            Material {
                iridescence: 1.,
                film_ior: 1.8,
                ..m.clone()
            },
        ),
        (
            "anisotropy",
            Material {
                anisotropy: 0.9,
                ..m.clone()
            },
        ),
        (
            "diffuse transmission",
            Material {
                diffuse_transmission: 1.,
                ..m.clone()
            },
        ),
        (
            "legacy",
            Material {
                workflow: pbr::Workflow::SpecularGlossiness,
                specular_color: [0.1, 0.5, 0.3],
                ..m.clone()
            },
        ),
    ] {
        assert_ne!(f.center(&[layer], false)?, reference, "{label}");
    }
    let mut mapped = m;
    mapped.maps[Slot::Normal as usize] = Some(map());
    assert_ne!(f.center(&[mapped], false)?, reference);
    Ok(())
}

#[test]
fn transmission_samples_opaque_scene_and_attenuates_by_distance() -> Result<()> {
    let mut f = Fixture::new()?;
    let back = Material {
        workflow: pbr::Workflow::Unlit,
        color: [0., 1., 0., 1.],
        ..Default::default()
    };
    let mut glass = Material {
        metallic: 0.,
        transmission: 1.,
        ior: 1.,
        roughness: 0.,
        thickness: 1.,
        ..Default::default()
    };
    let clear = f.center(&[back.clone(), glass.clone()], false)?;
    assert!(clear[1] > 200 && clear[0] < 5 && clear[2] < 5, "{clear:?}");
    glass.attenuation_color = [1., 0.02, 1.];
    glass.attenuation_distance = 0.5;
    let dark = f.center(&[back, glass], false)?;
    assert!(dark[1] < clear[1] / 4, "{dark:?} {clear:?}");
    Ok(())
}

#[test]
fn glancing_response_scattering_and_occlusion_are_independent() -> Result<()> {
    let mut fixture = Fixture::new()?;
    let reference = Material {
        metallic: 0.,
        color: [0.15, 0.09, 0.06, 1.],
        roughness: 0.39,
        ..Default::default()
    };
    let mut sample = |m: &Material| -> Result<[u8; 4]> {
        fixture.center(std::slice::from_ref(m), false)?;
        Ok(fixture.target.readback()?.readback()?.pixels[32 * 65 + 48].to_le_bytes())
    };
    let plain = sample(&reference)?;
    let retro = sample(&Material {
        retroreflection: 1.,
        ..reference.clone()
    })?;
    assert_ne!(plain, retro);
    let velvet = sample(&Material {
        sheen: [0., 0., 1.],
        sheen_roughness: 1.,
        ..reference.clone()
    })?;
    assert!(velvet[2] > plain[2]);
    let scattering = sample(&Material {
        thickness: 1.,
        scatter_distance: 0.2,
        scatter_color: [1., 0., 0.],
        ..reference.clone()
    })?;
    assert!(scattering[0] > plain[0]);
    let mut occluded = reference;
    occluded.maps[Slot::Occlusion as usize] = Some(pbr::Map { uv: 1, ..map() });
    assert!(sample(&occluded)?[0] < plain[0]);
    occluded.occlusion = 0.;
    assert_eq!(plain, sample(&occluded)?);
    Ok(())
}

#[test]
fn unused_tangent_does_not_rotate_isotropic_environment_sampling() -> Result<()> {
    let mut f = Fixture::new()?;
    f.sky = f.ctx.create_texture(8, 1)?;
    let mut env = [0u8, 0, 0, 255].repeat(8);
    env[4 * 4] = 255;
    f.sky.upload_rgba8(env)?.wait()?;
    let m = Material {
        color: [1., 0.3, 0.3, 1.],
        metallic: 1.,
        roughness: 0.85,
        ..Default::default()
    };
    let before = f.center(std::slice::from_ref(&m), false)?;
    let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.25, 0.],
    });
    let attrs = Attributes {
        tangent: [0., 1., 0., 1.],
        ..Default::default()
    };
    f.mesh = Mesh::with_attributes(&f.ctx, &vertices, &[0, 1, 2, 0, 2, 3], &[attrs; 4])?;
    let after = f.center(&[m], false)?;
    assert_eq!(before, after);
    Ok(())
}
