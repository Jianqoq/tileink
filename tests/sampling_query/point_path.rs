//! The host extension must be consistent on path hits, light draws and resident frames.
use super::*;
use tileink::scene3d::{AddressMode, Msaa, Renderer3D, View, pbr};

const PROGRAM: pbr::PointPathShader = pbr::PointPathShader {
    emission: Some(
        "
        float3 ti_program_emission(uint row,uint2 texel,uint width,float2 pixel,float3 base) {
            return base*path_maps[1].Load(int3(0,0,0)).rgb;
        }
        ",
    ),
    path: "
        uint ti_program_camera() { return 5u; }
        uint ti_program_cross(uint id,uint row,bool front) { return id; }
        void ti_program_segment(uint id,bool primary,float3 origin,float3 direction,
          float distance,uint2 pixel,uint index,inout float3 beta,inout float3 light) {
            if (primary && id==5u) {
                light += TI_POINT_PARAM(7u).rgb;
                if (TI_POINT_COUNT>0u) light.r += asfloat(TI_POINT_WORD(2u));
                beta *= TI_POINT_PARAM(0u).w;
            }
        }
        float3 ti_program_sky(float3 direction,float3 base) {return base;}
        void ti_program_surface(float3 position,float2 uv,float4 tangent,uint row,inout float4 m[16]) {
            m[2].rgb=ti_program_emission(row,0,1,0,m[2].rgb);
        }
        ",
};

fn material() -> pbr::Material {
    let map = pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Clamp; 2],
        nearest: true,
        minification: pbr::Minification::Nearest,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    };
    let mut m = pbr::Material {
        double_sided: true,
        metallic: 0.,
        specular: 0.,
        emissive: [1.; 3],
        emissive_strength: 1.,
        ..Default::default()
    };
    m.maps[pbr::Slot::Base as usize] = Some(map);
    m.maps[pbr::Slot::Emissive as usize] = Some(map);
    m
}

#[test]
fn point_path_keeps_resident_constants_and_rejects_invalid_inputs() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let image = ctx.create_texture(1, 1)?;
    image.upload_rgba8(vec![255; 4])?.wait()?;
    let mut atlas = pbr::Atlas::from_gpu_layers(&image, 1)?;
    assert!(atlas.set_point_path_program(PROGRAM, None).is_err());
    let lookup = ctx.create_texture(1, 1)?;
    lookup.upload_rgba8(vec![0, 255, 0, 255])?.wait()?;
    let handle = atlas.set_point_path_program(PROGRAM, Some(lookup))?;
    let mut params = [[0.; 4]; 8];
    params[0][3] = 1.;
    params[7][2] = 0.25;
    handle.set_parameters(params)?;
    let mut bad = params;
    bad[4][1] = f32::NAN;
    assert!(handle.set_parameters(bad).is_err());
    assert_eq!(handle.parameters(), params);
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let geometry = LodChain::new(&mesh);
    let instances = [pbr::Instance {
        geometry: &geometry,
        material: 0,
        motion_id: 1,
        model: Mat4::IDENTITY,
    }];
    let size = [16, 16];
    let target = ctx.create_texture(16, 16)?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut submit = |mat| -> Result<()> {
        let scene = pbr::Scene {
            instances: &instances,
            materials: &[mat],
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    samples: 1,
                    bounces: 0,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &[],
            )?
            .wait()?;
        Ok(())
    };
    let mut incompatible = material();
    incompatible.maps[0].as_mut().unwrap().nearest = false;
    assert!(submit(incompatible).is_err());
    submit(material())?;
    let first = d.read_f32(renderer.ray_transport_output().unwrap())?[136];
    assert!(
        (first[1] - 1.).abs() < 1e-5 && (first[2] - 0.25).abs() < 1e-5 && first[0] == 0.,
        "{first:?}"
    );
    params[0][3] = 0.5;
    params[7] = [0.25, 0., 0., 0.];
    handle.set_table(&[[0, 0, 0.5f32.to_bits(), 0]])?;
    assert!(handle.set_table(&vec![[0; 4]; (1 << 18) + 1]).is_err());
    assert_eq!(handle.table(), [[0, 0, 0.5f32.to_bits(), 0]]);
    handle.set_parameters(params)?;
    renderer
        .render_ray_poses(&target, View::default(), &[])?
        .wait()?;
    let next = d.read_f32(renderer.ray_transport_output().unwrap())?[136];
    assert!(
        (next[0] - 0.75).abs() < 1e-5 && (next[1] - 0.5).abs() < 1e-5 && next[2] == 0.,
        "{next:?}"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn point_path_emitter_uses_the_lookup_on_direct_light_samples() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let image = ctx.create_texture(1, 1)?;
    image.upload_rgba8(vec![255; 4])?.wait()?;
    let mut atlas = pbr::Atlas::from_gpu_layers(&image, 1)?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let geometry = LodChain::new(&mesh);
    let instances = [
        pbr::Instance {
            geometry: &geometry,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &geometry,
            material: 1,
            motion_id: 2,
            model: Mat4::from_translation(Vec3::new(2.5, 0., 1.5))
                * Mat4::from_scale(Vec3::splat(0.1)),
        },
    ];
    let mut materials = [material(), material()];
    materials[0].emissive_strength = 0.;
    materials[0].color = [1.; 4];
    materials[1].emissive_strength = 10.;
    let size = [35, 33];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    // The lamp is outside the view. No indirect paths or ambient light
    // can carry its color to the receiver.
    let mut render = |atlas: &pbr::Atlas| -> Result<_> {
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
            atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    samples: 4,
                    bounces: 0,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &[],
            )?
            .wait()?;
        let mut sum = [0.; 3];
        for pixel in d.read_f32(renderer.ray_transport_output().unwrap())? {
            for i in 0..3 {
                sum[i] += pixel[i];
            }
        }
        Ok(sum)
    };
    let white = render(&atlas)?;
    assert!(white.iter().all(|v| *v > 1.), "{white:?}");
    let lookup = ctx.create_texture(1, 1)?;
    lookup.upload_rgba8(vec![0, 255, 0, 255])?.wait()?;
    let handle = atlas.set_point_path_program(PROGRAM, Some(lookup))?;
    let mut params = [[0.; 4]; 8];
    params[0][3] = 1.;
    handle.set_parameters(params)?;
    let green = render(&atlas)?;
    assert!(
        green[1] > 1. && green[0] == 0. && green[2] == 0.,
        "{green:?}"
    );
    // A mask sharing the color texture needs no auxiliary page. Switching
    // back to one page must rebuild both the light distribution and shading.
    let rgba = ctx.create_texture(1, 1)?;
    rgba.upload_rgba8(vec![255, 255, 255, 128])?.wait()?;
    let mut single = pbr::Atlas::from_gpu_layers(&rgba, 1)?;
    let invalid = pbr::PointPathShader {
        emission: Some("  "),
        ..PROGRAM
    };
    assert!(single.set_point_path_base_program(invalid).is_err());
    let coverage = single.set_point_path_base_program(pbr::PointPathShader {
        emission: Some(
            "
            float3 ti_program_emission(uint row,uint2 texel,uint width,float2 pixel,float3 base) {
                float alpha=path_maps[0].Load(int3(texel,0)).a;
                return base*float3(alpha,1-alpha,0);
            }
            ",
        ),
        ..PROGRAM
    })?;
    assert!(coverage.lookup().is_none());
    coverage.set_parameters(params)?;
    let mixed = render(&single)?;
    assert!(
        mixed[0] > 1.
            && mixed[1] > 1.
            && mixed[2] == 0.
            && (mixed[0] / mixed[1] - 128. / 127.).abs() < 1e-4,
        "{mixed:?}"
    );
    ctx.check_validation()?;
    Ok(())
}

/// An image carried by a mirror chain is bounded by the closest hit,
/// including through a queue split. A diffuse first bounce cannot start
/// the image again by hitting a mirror behind the camera.
#[test]
fn point_path_reflection_reports_the_closest_segment_once() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let base = ctx.create_texture(1, 1)?;
    base.upload_rgba8(vec![255; 4])?.wait()?;
    let mut atlas = pbr::Atlas::from_gpu_layers(&base, 1)?;
    let program = atlas.set_point_path_base_program(pbr::PointPathShader {
        emission: None,
        path: "
            uint ti_program_camera(){return 37u;}
            uint ti_program_cross(uint id,uint row,bool front){return id;}
            void ti_program_segment(uint id,bool primary,float3 o,float3 d,float t,
                uint2 p,uint i,inout float3 b,inout float3 l){}
            float3 ti_program_sky(float3 d,float3 base){return base;}
            void ti_program_surface(float3 p,float2 uv,float4 tangent,uint row,inout float4 m[16]){}
            #define TI_POINT_REFLECTION (TI_POINT_COUNT!=0u)
            void ti_program_reflection(uint id,float3 o,float3 d,float t,inout float3 b,inout float3 l){
                if(abs(o.z)>0.01f || d.z<=0 || id!=37u)l.z+=1;
                else if(t>1e10f)l.x+=1;
                else if(abs(o.z+t*d.z-1.0f)<0.01f)l.y+=1;
                else l.z+=1;
                b=0;
            }
        ",
    })?;
    let mut mirror = material();
    mirror.specular = 1.;
    mirror.metallic = 1.;
    mirror.roughness = 0.;
    mirror.emissive = [0.; 3];
    mirror.emissive_strength = 0.;
    mirror.maps[pbr::Slot::Emissive as usize] = None;
    let mut diffuse = mirror.clone();
    diffuse.specular = 0.;
    diffuse.metallic = 0.;
    diffuse.roughness = 1.;
    let mut wall = mirror.clone();
    wall.ray_visibility = pbr::RayVisibility::Secondary;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let geometry = LodChain::new(&mesh);
    let instances = [0., 1., 2.].map(|z| pbr::Instance {
        geometry: &geometry,
        material: usize::from(z > 0.),
        motion_id: z as u64 + 1,
        model: Mat4::from_translation(Vec3::Z * z),
    });
    let target = ctx.create_texture(32, 32)?;
    for entry in [PathEntry::Compute, PathEntry::RayGeneration] {
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_path_entry(entry);
        for (count, enabled, first, expected) in [
            (1, true, &mirror, [1., 0., 0.]),
            (3, true, &mirror, [0., 1., 0.]),
            (3, false, &mirror, [0.; 3]),
            (3, true, &diffuse, [0.; 3]),
        ] {
            let scene = pbr::Scene {
                instances: &instances[..count],
                materials: &[first.clone(), wall.clone()],
                atlas: &atlas,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            program.set_table(if enabled { &[[0; 4]] } else { &[] })?;
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    [32, 32],
                    View::default(),
                    pbr::RaySettings {
                        mode: TransportMode::Path,
                        single_frame: true,
                        samples: 1,
                        bounces: 2,
                        environment: [0.; 3],
                        ..Default::default()
                    },
                    &[],
                )?
                .wait()?;
            let pixels = device.read_f32(
                renderer
                    .ray_transport_output()
                    .ok_or("missing reflection")?,
            )?;
            for y in 12..20 {
                for x in 12..20 {
                    let actual = &pixels[y * 32 + x][..3];
                    assert_eq!(
                        actual, expected,
                        "{entry:?} hit count={count} enabled={enabled} at {x},{y}"
                    );
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A ray that reflects at an open interface stays in the incident region.
/// A transmitted ray reaches the other side. Check both finite segments
/// and misses so that a dropped region in the continuation queue is visible.
#[test]
fn point_path_tracks_the_medium_only_across_transmission() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let base = ctx.create_texture(1, 1)?;
    base.upload_rgba8(vec![255; 4])?.wait()?;
    let mut atlas = pbr::Atlas::from_gpu_layers(&base, 1)?;
    let shader = pbr::PointPathShader {
        emission: None,
        path: "
            uint ti_program_camera() { return 241u; }
            uint ti_program_cross(uint id,uint row,bool front) {
                return front && row==0u && id==241u ? 177u : 42u;
            }
            void ti_program_segment(uint id,bool primary,float3 origin,float3 direction,
               float distance,uint2 pixel,uint index,inout float3 beta,inout float3 light) {
                if (primary) return;
                bool water=direction.z<0;
                bool valid=water ? id==177u : id==241u;
                light+=!valid ? float3(1,0,0) :
                        water ? float3(0, distance<1e10 ? 1 : 0.5f, 0) : float3(0,0,1);
                beta=0;
            }
            float3 ti_program_sky(float3 d,float3 base) {return base;}
            void ti_program_surface(float3 p,float2 uv,float4 tangent,uint row,inout float4 m[16]) {}
        ",
    };
    let _program = atlas.set_point_path_program(shader, None)?;
    let mut surface = material();
    surface.specular = 1.;
    surface.roughness = 0.;
    surface.emissive = [0.; 3];
    surface.emissive_strength = 0.;
    surface.maps[pbr::Slot::Emissive as usize] = None;
    let bed = surface.clone();
    surface.transmission = 1.;
    surface.open_interface = true;
    surface.thickness = 1.;
    surface.ior = 1.75;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let geometry = LodChain::new(&mesh);
    let instances = [0, 1].map(|i| pbr::Instance {
        geometry: &geometry,
        material: i,
        motion_id: i as u64 + 1,
        model: Mat4::from_translation(Vec3::Z * -(i as f32)),
    });
    let target = ctx.create_texture(32, 32)?;
    let mut renderer = Renderer3D::new(&ctx);
    for count in [1, 2] {
        let scene = pbr::Scene {
            instances: &instances[..count],
            materials: &[surface.clone(), bed.clone()],
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 2,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                [32, 32],
                View::default(),
                pbr::RaySettings {
                    samples: 1,
                    bounces: 2,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &[],
            )?
            .wait()?;
        let pixels = device.read_f32(renderer.ray_transport_output().unwrap())?;
        let mut sum = [0.; 3];
        for pixel in pixels {
            for i in 0..3 {
                sum[i] += pixel[i];
            }
        }
        assert!(
            sum[0] == 0. && sum[2] > 2.,
            "wrong medium or no reflection {count} {sum:?}"
        );
        let expected = if count == 1 { 0.5 } else { 1. };
        assert!(
            sum[1] > 600. * expected && sum[1] <= 1024. * expected,
            "transmission {count} {sum:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}
