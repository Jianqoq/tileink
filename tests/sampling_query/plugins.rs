use super::*;
use std::{cell::Cell, rc::Rc};
use tileink::scene3d::{
    Msaa, Renderer3D, View,
    pbr::{self, plugins::*},
};
use tileink::{
    NativeError, NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch,
    ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderSources, ShaderTextureFormat as F,
};

struct Effect(&'static str, Rc<Cell<i32>>);
struct Active(ShaderPipeline, Rc<Cell<i32>>);
impl RayPlugin for Effect {
    fn name(&self) -> &'static str {
        self.0
    }
    fn stage(&self) -> RayStage {
        RayStage::LinearEffect
    }
    fn create(
        &self,
        _: &NativeContext,
        [w, h]: [u32; 2],
    ) -> std::result::Result<Box<dyn RayPass>, NativeError> {
        let source = "
Texture2D<float4> color:register(t0);
RWTexture2D<float4> result:register(u1);
[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID){
    uint w,h;color.GetDimensions(w,h);
    if(p.x<w && p.y<h)result[p]=color[p]*float4(0.5,1,1,1);
}";
        let kernel = ShaderKernel::new(
            ShaderSources {
                hlsl: Some(source.into()),
                metal: None,
            },
            "main",
            [8, 8, 1],
            vec![
                ShaderBinding {
                    slot: 0,
                    name: "color".into(),
                    kind: B::Texture,
                },
                ShaderBinding {
                    slot: 1,
                    name: "result".into(),
                    kind: B::WriteTexture(F::Rgba32Float),
                },
            ],
        )
        .map_err(|e| NativeError::Recording(e.into()))?;
        let pipeline = ShaderPipeline::new(
            (0..2)
                .map(|index| ShaderResource::External {
                    index,
                    kind: R::Texture(F::Rgba32Float),
                })
                .collect(),
            vec![ShaderPass {
                kernel,
                bindings: vec![(0, 0), (1, 1)],
                dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
            }],
        )
        .map_err(|e| NativeError::Recording(e.into()))?;
        Ok(Box::new(Active(pipeline, Rc::clone(&self.1))))
    }
}
impl RayPass for Active {
    fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        frame: RayFrame<'_>,
    ) -> std::result::Result<(), NativeError> {
        if self.1.get() < 0 {
            return Ok(());
        }
        let (width, height) = frame.color.size();
        assert_eq!(frame.primary.hits().size(), (width, height * 4));
        let input = b.import_texture(frame.color)?;
        b.record(&self.0, &[input, frame.output])
    }
    fn accepted(&mut self) {
        self.1.set(self.1.get() + 1);
    }
    fn reset(&mut self) {
        self.1.set(0);
    }
}

// Inspect the actual producer output before any vendor SDK. A custom
// reconstruction filter still has access to the full material contract.
#[derive(Clone, Default)]
struct Probe {
    split: Rc<std::cell::RefCell<Option<NativeTexture>>>,
    share_surface: bool,
}
struct ProbePass {
    probe: Probe,
    effect: Box<dyn RayPass>,
    surface: Option<[NativeTexture; 3]>,
}

impl RayPlugin for Probe {
    fn needs_split_radiance(&self) -> bool {
        !self.share_surface
    }
    fn name(&self) -> &'static str {
        "Probe"
    }
    fn stage(&self) -> RayStage {
        RayStage::Filter {
            secondary_motion: false,
            jitter: false,
        }
    }
    fn create(
        &self,
        ctx: &NativeContext,
        size: [u32; 2],
    ) -> std::result::Result<Box<dyn RayPass>, NativeError> {
        let effect = Effect("copy", Rc::default()).create(ctx, size)?;
        let surface = if self.share_surface {
            let plane = || create_surface_target(ctx, size);
            Some([plane()?, plane()?, plane()?])
        } else {
            None
        };
        Ok(Box::new(ProbePass {
            probe: self.clone(),
            effect,
            surface,
        }))
    }
}

impl RayPass for ProbePass {
    fn surface_targets(&self) -> Option<[&NativeTexture; 3]> {
        self.surface.as_ref().map(<[_; 3]>::each_ref)
    }
    fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        frame: RayFrame<'_>,
    ) -> std::result::Result<(), NativeError> {
        let signals = frame
            .transport
            .signals(frame.primary)
            .ok_or_else(|| NativeError::Recording("missing custom filter materials".into()))?;
        self.probe.split.replace(signals.split.cloned());
        self.effect.record(b, frame)
    }
}

#[test]
fn shared_ray_guides_keep_cutout_shadows_and_backlighting() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // Both sheets belong to one instance. A shadow ray may legitimately
    // hit the other sheet, even when both share the same cutout material.
    let pixels = [
        255, 255, 255, 0, 255, 255, 255, 255, 255, 255, 255, 0, 255, 255, 255, 255,
    ];
    let (atlas, upload) =
        pbr::Atlas::upload(&ctx, [([2, 2], &pixels[..]), ([1, 1], &pixels[..4])])?;
    upload.wait()?;
    let floor = vertices().map(|v| Vertex {
        uv: [v.position[0] / 8. + 0.5, v.position[1] / 8. + 0.5],
        ..v
    });
    let sheet = floor.map(|v| Vertex {
        position: [3. + v.position[0] * 0.25, v.position[1], 1.],
        uv: [v.uv[1], v.uv[0]],
        ..v
    });
    let mesh = Mesh::new(
        &ctx,
        &[floor, sheet].concat(),
        &[0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4],
    )?;
    let geometry = LodChain::new(&mesh);
    let mut material = pbr::Material {
        double_sided: true,
        cutoff: Some(0.5),
        metallic: 0.,
        roughness: 0.75,
        diffuse_transmission: 0.5,
        ..Default::default()
    };
    material.maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[material],
        instances: &[pbr::Instance {
            geometry: &geometry,
            material: 0,
            model: Mat4::IDENTITY,
            motion_id: 1,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let size = [64, 32];
    let target = ctx.create_texture(size[0], size[1])?;
    let sky = GpuEnvironment::from_latlong(&d, [1, 1], &[[0., 0., 0.01]])?;
    let sun = Light::lux([-1., 0., -1.], [4., 0., 0.]);
    let back = Light::lux([0., 0., 1.], [0., 4., 0.]);
    let render = |share_surface: bool, secondary_motion: bool| -> Result<_> {
        let probe = Probe {
            share_surface,
            ..Default::default()
        };
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_ray_plugins(vec![Box::new(probe.clone())])?;
        renderer.set_ray_environment(Some(sky.clone()))?;
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            schedule: PathSchedule::Local,
            secondary_motion: Some(secondary_motion),
            samples: 1,
            bounces: 6,
            ..Default::default()
        };
        let mut frames = Vec::new();
        let mut split = Vec::new();
        // The second lamp invalidates the single-sun specialization.
        for lights in [&[sun][..], &[sun, back][..], &[back][..]] {
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    settings,
                    lights,
                )?
                .wait()?;
            let guides = probe.split.take().unwrap();
            assert_eq!(
                guides.size().1 == size[1],
                share_surface && lights.len() == 1
            );
            if !share_surface {
                assert_eq!(guides.size().1, size[1] * 6);
                split.push(d.read_f32(&guides)?);
            }
            frames.push(d.read_f32(renderer.ray_output().unwrap())?);
        }
        Ok((frames, split))
    };
    // Both full-atlas consumers see rough sheets without a virtual specular
    // target. Opting out of secondary motion enables the optimized split
    // path. Compare every guide across both changes of the light set.
    let (reference, expected) = render(false, true)?;
    let (filtered, split) = render(false, false)?;
    for (index, (a, b)) in expected
        .iter()
        .flatten()
        .zip(split.iter().flatten())
        .enumerate()
    {
        assert_eq!(a, b, "split guide {index}");
    }
    for (index, (a, b)) in reference
        .iter()
        .flatten()
        .zip(filtered.iter().flatten())
        .enumerate()
    {
        assert_eq!(a, b, "split radiance {index}");
    }
    let (shared, _) = render(true, true)?;
    for (i, (a, b)) in shared
        .iter()
        .flatten()
        .zip(reference.iter().flatten())
        .enumerate()
    {
        assert!(
            a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5),
            "sample {i} {a:?} vs {b:?}"
        );
    }
    let a = shared[0][10 * 64 + 46][0];
    let b = shared[0][21 * 64 + 46][0];
    assert!(a.max(b) > 0.05 && a.min(b) < 0.01, "shadow {a} {b}");
    assert!(shared[2].iter().any(|v| v[1] > 0.1));
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn filtered_stratified_sky_reduces_variance_without_losing_background_energy() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            color: [1.; 4],
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    // Rotate a small polar emitter onto the receiver. Its projected
    // area is sin(theta)^2. The unit background must survive compensation.
    let mut rgb = [[1.; 3]; 32];
    rgb[0] = [1024.; 3];
    let sky = GpuEnvironment::from_latlong(&d, [1, 32], &rgb)?
        .rotated(glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2).to_array())?;
    let expected = 1. + 1023. * (std::f32::consts::PI / 32.).sin().powi(2);
    let size = [96, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    let measure = |sampling, samples| -> Result<_> {
        let probe = Probe::default();
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_ray_plugins(vec![Box::new(probe.clone())])?;
        renderer.set_ray_environment(Some(sky.clone()))?;
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            schedule: PathSchedule::Local,
            sampling,
            samples,
            bounces: 6,
            path_roulette: false,
            ..Default::default()
        };
        scene
            .render_rays(&mut renderer, &target, size, View::default(), settings, &[])?
            .wait()?;
        let signals = d.read_f32(&probe.split.take().unwrap())?;
        let plane = &signals[..(size[0] * size[1]) as usize];
        let mean = plane.iter().map(|p| p[1]).sum::<f32>() / plane.len() as f32;
        assert!(
            (mean / expected - 1.).abs() < 0.035,
            "{sampling:?}: {mean} vs {expected}"
        );
        Ok(plane.iter().map(|p| (p[1] - expected).powi(2)).sum::<f32>() / plane.len() as f32)
    };
    let before = measure(PathSampling::Independent, 1)?;
    let after = measure(PathSampling::Stratified, 1)?;
    assert!(after < before * 0.5, "MSE {before} -> {after}");
    // The progressive shader must still advance the index within a frame.
    assert!(measure(PathSampling::Stratified, 4)? < after);
    assert_eq!(before, measure(PathSampling::Independent, 1)?);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn filtered_mixed_sun_and_sky_keep_one_direct_draw_per_path() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            color: [1.; 4],
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let sky = GpuEnvironment::from_latlong(&d, [1, 1], &[[0., 0., 1.]])?;
    let sun = Light::lux([0., 0., -1.], [std::f32::consts::PI, 0., 0.]);
    let size = [32, 32];
    let target = ctx.create_texture(size[0], size[1])?;
    for samples in [1, 40] {
        let mut reference = None;
        for direct_lighting in [
            pbr::DirectLighting::Integrated,
            pbr::DirectLighting::Deferred,
        ] {
            let probe = Probe::default();
            let mut renderer = Renderer3D::new(&ctx);
            renderer.set_ray_plugins(vec![Box::new(probe.clone())])?;
            renderer.set_ray_environment(Some(sky.clone()))?;
            let settings = pbr::RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting,
                schedule: PathSchedule::Local,
                samples,
                bounces: 0,
                ..Default::default()
            };
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    settings,
                    std::slice::from_ref(&sun),
                )?
                .wait()?;
            let guides = d.read_f32(&probe.split.take().unwrap())?;
            let direct: Vec<_> = guides[..1024].iter().map(|p| [p[0], p[2]]).collect();
            assert!(direct.iter().any(|p| p[0] > 0.));
            assert!(direct.iter().any(|p| p[1] > 0.));
            // The terminal BSDF ray can reach the blue sky even at zero
            // bounces. A red sample can therefore contain blue as well.
            // On this unoccluded receiver, summing the sun separately would
            // put red in every lit pixel, including all sky-only draws.
            if samples == 1 {
                assert!(
                    direct.iter().any(|p| p[0] == 0. && p[1] > 0.),
                    "{direct_lighting:?} added the sun to every sampled sky path"
                );
            }
            if let Some(expected) = reference.replace(direct.clone()) {
                for (a, b) in expected.iter().flatten().zip(direct.iter().flatten()) {
                    assert!((a - b).abs() < 1e-4, "direct sample changed {a} -> {b}");
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn filtered_path_roulette_preserves_sky_and_compensates_first_receiver() -> Result<()> {
    check_first_receiver(false)
}

#[test]
fn rr_path_roulette_preserves_sky_and_compensates_first_receiver() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    check_first_receiver(true)
}

fn check_first_receiver(rr: bool) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // A level-zero map selects the fused distant-light producer. Keep
    // albedo identical to the separate guide path by using white texels.
    let white = [255; 4];
    let (atlas, upload) = pbr::Atlas::upload(&ctx, rr.then_some(([1, 1], &white[..])))?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let instances = [
        Mat4::IDENTITY,
        Mat4::from_translation(4.5 * Vec3::Z) * Mat4::from_rotation_y(std::f32::consts::PI),
    ]
    .map(|model| pbr::Instance {
        geometry: &chain,
        motion_id: if model == Mat4::IDENTITY { 1 } else { 2 },
        model,
        material: 0,
    });
    // Exercise one complete RR camera band, a short band and both padded edges.
    let size = if rr { [173, 139] } else { [173, 107] };
    let target = ctx.create_texture(size[0], size[1])?;
    let render = |ceiling: bool, roulette: bool| -> Result<Vec<f32>> {
        let mut material = pbr::Material {
            color: [0.125, 0.08, 0.04, 1.],
            metallic: 0.,
            roughness: 0.8,
            specular: 0.,
            ..Default::default()
        };
        if rr {
            material.maps[0] = Some(pbr::Map {
                image: 0,
                uv: 0,
                address: [tileink::scene3d::AddressMode::Repeat; 2],
                nearest: false,
                minification: pbr::Minification::Linear,
                offset: [0.; 2],
                scale: [1.; 2],
                rotation: 0.,
            });
        }
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[material],
            instances: &instances[..if ceiling { 2 } else { 1 }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let probe = Probe::default();
        let mut renderer = Renderer3D::new(&ctx);
        if !rr {
            renderer.set_ray_plugins(vec![Box::new(probe.clone())])?;
        }
        let settings = pbr::RaySettings {
            mode: TransportMode::Path,
            schedule: PathSchedule::Local,
            sampling: PathSampling::Stratified,
            secondary_motion: Some(true),
            filter: rr.then_some(RayFilter::RayReconstruction(RayModel::F)),
            environment: if ceiling { [0.; 3] } else { [1.; 3] },
            path_roulette: roulette,
            bounces: 2,
            samples: 1,
            ..Default::default()
        };
        // The sun only reaches the downward-facing plane behind the eye.
        let sun = Light::lux([3., 0., 1.], [10.; 3]);
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                settings,
                &[sun],
            )?
            .wait()?;
        let guides = if rr {
            d.read_f32(
                renderer
                    .ray_transport_output()
                    .ok_or("missing raw path output")?,
            )?
        } else {
            d.read_f32(&probe.split.take().ok_or("missing split filter input")?)?
        };
        let pixels = &guides[..(size[0] * size[1]) as usize];
        if rr && !ceiling {
            for (i, p) in pixels.iter().enumerate() {
                assert_eq!(p[3], 1., "missing camera sample at pixel {i}");
            }
        }
        Ok(pixels.iter().map(|p| p[0]).collect())
    };
    let sky = render(false, false)?;
    assert!(sky.iter().any(|&x| x > 0.));
    assert_eq!(sky, render(false, true)?);
    let full = render(true, false)?;
    let sampled = render(true, true)?;
    let sum = |v: &[f32]| v.iter().copied().sum::<f32>();
    let lit = |v: &[f32]| v.iter().filter(|&&x| x > 0.).count();
    assert!(lit(&full) > 1000);
    let fraction = lit(&sampled) as f32 / lit(&full) as f32;
    assert!((0.4..0.65).contains(&fraction), "survival {fraction}");
    let ratio = sum(&sampled) / sum(&full);
    assert!((ratio - 1.).abs() < 0.06, "relative energy {ratio}");
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn frame_cache_preserves_direct_light_and_native_guides() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            color: [1.; 4],
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let size = [64, 36];
    let target = ctx.create_texture(size[0], size[1])?;
    let probe = Probe::default();
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_ray_plugins(vec![Box::new(probe.clone())])?;
    let sun = Light::lux([0., 0., -1.], [std::f32::consts::PI; 3]);
    for cache in [
        RadianceCache::Native,
        RadianceCache::Orca {
            seed_percent: 6.25,
            voxel_size: 0.125,
        },
    ] {
        let settings = pbr::RaySettings {
            mode: TransportMode::Path,
            schedule: PathSchedule::Local,
            samples: 1,
            bounces: 2,
            cache,
            direct_lighting: pbr::DirectLighting::Integrated,
            environment: [0.; 3],
            ..Default::default()
        };
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            size,
            View::default(),
            settings,
            std::slice::from_ref(&sun),
        )?;
        let count = |stage| {
            frame
                .submissions
                .iter()
                .filter(|j| j.pass_info().unwrap().0 == stage)
                .count()
        };
        assert_eq!(count("Raster visibility"), 0);
        assert_eq!(count("Ray filter"), 0);
        assert_eq!(count("Ray transport"), 1);
        assert_eq!(renderer.ray_plan().unwrap().cache, cache);
        frame.wait()?;
        let guides = device.read_f32(&probe.split.take().unwrap())?;
        let n = 64 * 36;
        assert_eq!(guides.len(), 6 * n);
        // A white Lambertian receiver under pi lux has unit direct response.
        // No environment or other surface can contribute indirect irradiance.
        for c in &guides[18 * 64 + 32][..3] {
            assert!((c - 1.).abs() < 1e-4, "{cache:?}, diffuse {c}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn posed_primary_draws_follow_refits_and_clear_an_empty_view() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let base = vertices();
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let (pose, upload) = Stream::from_vertices(&ctx, &base)?;
    upload.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&pose, None)?;
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            emissive: [0., 1., 0.],
            emissive_strength: 1.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 17)?;
    for offset in [0., 12., 0.] {
        pose.update_vertices(&base.map(|mut v| {
            v.position[0] += offset;
            v
        }))?
        .wait()?;
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [17, 17],
            View::default(),
            pbr::RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting: pbr::DirectLighting::Deferred,
                environment: [0.; 3],
                ..Default::default()
            },
            &[],
        )?;
        let visible = offset == 0.;
        let raster = frame
            .submissions
            .iter()
            .filter_map(tileink::NativeSubmission::pass_info)
            .find(|pass| pass.0 == "Raster visibility");
        if cfg!(feature = "dx12") || raster.is_some() {
            assert_eq!(raster.unwrap().3, usize::from(visible));
        }
        frame.wait()?;
        let image = d.read_f32(renderer.ray_output().unwrap())?;
        assert_eq!(image[8 * 17 + 8][1] > 0.9, visible);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn deferred_split_tracks_posed_cutouts_and_visible_direct_diffuse() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let base = vertices();
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let (pose, upload) = Stream::from_vertices(&ctx, &base)?;
    upload.wait()?;
    let fixed = LodChain::new(&mesh);
    let moving = LodChain::new(&mesh).with_stream(&pose, None)?;
    let probe = Probe::default();
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_ray_plugins(vec![Box::new(probe.clone())])?;
    let size = [33, 17];
    let target = ctx.create_texture(size[0], size[1])?;
    // A slanted sun reaches the center through x=1 at z=1. The
    // foreground quad can block it without blocking the camera.
    let sun = Light::lux([-1., 0., -1.], [std::f32::consts::PI; 3]);
    let instances = [0, 1].map(|i| pbr::Instance {
        geometry: if i == 0 { &fixed } else { &moving },
        motion_id: i as u64 + 1,
        model: Mat4::IDENTITY,
        material: i,
    });
    for (x, alpha, lit) in [
        (8., 1., true),
        (1., 1., false),
        (1., 0., true),
        (0., 1., false),
    ] {
        let posed = base.map(|mut v| {
            v.position[0] = x + 0.08 * v.position[0];
            v.position[2] = 1.;
            v
        });
        pose.update_vertices(&posed)?.wait()?;
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[
                pbr::Material {
                    color: [1.; 4],
                    metallic: 0.,
                    specular: 0.,
                    ..Default::default()
                },
                pbr::Material {
                    cutoff: Some(0.5),
                    color: [0., 0., 0., alpha],
                    metallic: 0.,
                    specular: 0.,
                    ..Default::default()
                },
            ],
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        for samples in [1, 40] {
            let settings = pbr::RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting: pbr::DirectLighting::Deferred,
                schedule: PathSchedule::Local,
                samples,
                environment: [0.; 3],
                bounces: 2,
                ..Default::default()
            };
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    settings,
                    std::slice::from_ref(&sun),
                )?
                .wait()?;
            if cfg!(feature = "dx12") {
                assert_eq!(
                    renderer.ray_plan().unwrap().direct,
                    pbr::DirectLighting::Deferred
                );
            }
            let guides = d.read_f32(&probe.split.take().unwrap())?;
            let color = d.read_f32(renderer.ray_output().unwrap())?;
            let i = 8 * 33 + 16;
            // The probe's effect halves only red. Pure diffuse energy
            // must appear in the diffuse guide and nowhere in gloss.
            assert_eq!(color[i][3], 1.);
            assert_eq!(
                guides[i][1] > 0.1,
                lit,
                "{x} {alpha} {samples} {:?}",
                guides[i]
            );
            assert!((guides[i][1] - color[i][1]).abs() < 1e-5);
            assert!(guides[i + 33 * 17][1] < 1e-5);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn ordered_hdr_plugins_and_disabled_path_have_distinct_gpu_work() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
            geometry: &chain,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(17, 13)?;
    let mut renderer = Renderer3D::new(&ctx);
    let draw = |r: &mut Renderer3D| {
        scene.render_rays(
            r,
            &target,
            [17, 13],
            View::default(),
            pbr::RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting: pbr::DirectLighting::Deferred,
                bounces: 0,
                environment: [0.; 3],
                ..Default::default()
            },
            &[Light::lux([0., 0., -1.], [3.; 3])],
        )
    };
    let base = draw(&mut renderer)?;
    let n = base.submissions.len();
    let bytes = base.stats.surface_bytes;
    base.wait()?;
    let bare = d.read_f32(renderer.ray_output().unwrap())?;
    assert!(bare[110][0] > 0.);
    let a = Rc::new(Cell::new(0));
    let b = Rc::new(Cell::new(0));
    let make = |name, c: &Rc<Cell<i32>>| Box::new(Effect(name, Rc::clone(c))) as Box<dyn RayPlugin>;
    assert!(
        renderer
            .set_ray_plugins(vec![make("a", &a), make("a", &b)])
            .is_err()
    );
    assert!(renderer.ray_output().is_some());
    renderer.set_ray_plugins(vec![make("a", &a), make("b", &b)])?;
    assert!(renderer.ray_output().is_none());
    let active = draw(&mut renderer)?;
    assert_eq!(active.submissions.len(), n + 2);
    // RAW uses three hit planes. Attaching the first plugin restores the
    // public motion plane once, in addition to both RGBA32F effect targets.
    let extra_planes = 1 + 2;
    assert_eq!(
        active.stats.surface_bytes,
        bytes + extra_planes * 16 * 17 * 13
    );
    active.wait()?;
    let filtered = d.read_f32(renderer.ray_output().unwrap())?;
    assert_eq!(renderer.ray_plan().unwrap().passes, 2);
    assert_eq!(bare[110][0] * 0.25, filtered[110][0]);
    assert_eq!(bare[110][1..], filtered[110][1..]);
    assert_eq!((a.get(), b.get()), (1, 1));
    b.set(-1);
    assert!(draw(&mut renderer).is_err());
    assert_eq!((a.get(), b.get()), (0, 0));
    assert!(renderer.ray_output().is_none());
    let in_flight = draw(&mut renderer)?;
    renderer.set_ray_plugins(vec![])?;
    in_flight.wait()?;
    let restored = draw(&mut renderer)?;
    assert_eq!(
        (restored.submissions.len(), restored.stats.surface_bytes),
        (n, bytes)
    );
    restored.wait()?;
    assert_eq!(renderer.ray_plan().unwrap().passes, 0);
    assert_eq!(d.read_f32(renderer.ray_output().unwrap())?, bare);
    Ok(())
}

#[test]
fn resident_pose_shader_commits_the_whole_batch_or_nothing() -> Result<()> {
    use tileink::scene3d::{
        deform::{GpuOutput, Stream, evaluate_gpu},
        pbr::Attributes,
    };
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let verts = vertices();
    let make = || Stream::from_evaluated_vertices(&ctx, &verts);
    let (a, init) = make()?;
    init.wait()?;
    let (b, init) = make()?;
    init.wait()?;
    let (wide, init) = Stream::from_vertices(&ctx, &verts)?;
    init.wait()?;
    let dest = |stream| GpuOutput {
        stream,
        bounds: [[-5.; 3], [5.; 3]],
    };
    let none = |_: &mut NativeShaderBatch, _: &[tileink::NativeShaderResource]| unreachable!();
    assert!(evaluate_gpu(&[], none).is_err());
    assert!(evaluate_gpu(&[dest(&a), dest(&a)], none).is_err());
    assert!(evaluate_gpu(&[dest(&wide)], none).is_err());
    for bounds in [[[0.; 3], [-1.; 3]], [[0.; 3], [f32::NAN; 3]]] {
        assert!(evaluate_gpu(&[GpuOutput { stream: &a, bounds }], none).is_err());
    }
    let source = "
#ifdef __spirv__
[[vk::image_format(\"rgba32f\")]]
#endif
RWTexture2D<float4> result:register(u0);
[numthreads(64,1,1)]
void run(uint2 p:SV_DispatchThreadID) {
    result[p]=((p.x&1u)==0u)? float4(float(p.x>>1),0,2,1):float4(0,1,0,0);
}";
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source.into()),
            metal: None,
        },
        "run",
        [64, 1, 1],
        vec![ShaderBinding {
            slot: 0,
            name: "result".into(),
            kind: B::WriteTexture(F::Rgba32Float),
        }],
    )?;
    let pipe = ShaderPipeline::new(
        vec![ShaderResource::External {
            index: 0,
            kind: R::Texture(F::Rgba32Float),
        }],
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0)],
            dispatch: ShaderDispatch::Groups([8, 1, 1]),
        }],
    )?;
    let outputs = [dest(&a), dest(&b)];
    assert!(evaluate_gpu(&outputs, |batch, out| batch.record(&pipe, &out[..1])).is_err());
    assert!(
        evaluate_gpu(&outputs, |batch, out| {
            batch.record(&pipe, &out[..1])?;
            Err(NativeError::Recording("cancelled".into()))
        })
        .is_err()
    );
    let mut data = verts;
    let mut attrs = [Attributes::default(); 4];
    a.snapshot(&mut data, &mut attrs)?;
    assert_eq!(data.map(|v| v.position), verts.map(|v| v.position));
    evaluate_gpu(&outputs, |batch, out| {
        for handle in out {
            batch.record(&pipe, &[*handle])?;
        }
        Ok(())
    })?
    .wait()?;
    for stream in [&a, &b] {
        assert_eq!(stream.vertex_count(), 4);
        stream.snapshot(&mut data, &mut attrs)?;
        for (i, v) in data.iter().enumerate() {
            assert_eq!(v.position, [i as f32, 0., 2.]);
            assert_eq!(v.normal, [0., 1., 0.]);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn resident_pose_direct_writes_follow_the_stream_across_queries_and_host_edits() -> Result<()> {
    use tileink::scene3d::deform::{GpuDestination, GpuOutput, Stream, evaluate_gpu_resident};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // The active quad crosses a padded atlas row, with two independent views.
    let mut base = vec![vertices()[0]; 254];
    base.extend(vertices());
    let mesh = Mesh::new(
        &ctx,
        &base,
        &QUAD.iter().map(|i| i + 254).collect::<Vec<_>>(),
    )?;
    let (stream, _upload) = Stream::from_evaluated_vertices(&ctx, &base)?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[1.])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    let mut query = GpuQueries::new(&d, [1, 1])?;
    let mut cache = QueryCache::new(&d);
    let mut second = QueryCache::new(&d);
    let old = scene.queries(&mut cache, flag)?;
    query.run(old, &rays, 255)?.wait()?;
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(
                "
RWByteAddressBuffer result : register(u0);
[numthreads(64,1,1)]
void run(uint i : SV_DispatchThreadID) {
    uint corner = (i + 2) & 3;
    float x = corner == 1 || corner == 2 ? 4 : -4;
    float y = corner >= 2 ? 4 : -4;
    result.Store4(i * 32, asuint(float4(x, y, 2, 1)));
    result.Store4(i * 32 + 16, asuint(float4(0, 0, 1, 0)));
}"
                .into(),
            ),
            metal: None,
        },
        "run",
        [64, 1, 1],
        vec![ShaderBinding {
            slot: 0,
            name: "result".into(),
            kind: B::ReadWriteBuffer,
        }],
    )?;
    let pipe = ShaderPipeline::new(
        vec![ShaderResource::External {
            index: 0,
            kind: R::Buffer,
        }],
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0)],
            dispatch: ShaderDispatch::Groups([8, 1, 1]),
        }],
    )?;
    let output = [GpuOutput {
        stream: &stream,
        bounds: [[-4., -4., 2.], [4., 4., 2.]],
    }];
    let evaluate = |cancel| {
        evaluate_gpu_resident(&output, |batch, dst| {
            let GpuDestination::Vertices(raw) = dst[0] else {
                panic!("expected resident BLAS vertices")
            };
            batch.record(&pipe, &[raw])?;
            if cancel {
                return Err(NativeError::Recording("cancelled".into()));
            }
            Ok(())
        })
    };
    assert!(evaluate(true).is_err());
    assert!(evaluate_gpu_resident(&output, |_, _| Ok(())).is_err());
    query.run(old, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(query.texture())?[0][2], 1.);
    let _submitted = evaluate(false)?;
    assert!(query.run(old, &rays, 255).is_err());
    let active = scene.queries(&mut cache, flag)?;
    let _refit = query.run(active, &rays, 255)?;
    assert_eq!(d.read_f32(query.texture())?[0][2], 3.);
    // A new view must consume the GPU buffer, even without a previous BLAS.
    let _build = query.run(scene.queries(&mut second, flag)?, &rays, 255)?;
    assert_eq!(d.read_f32(query.texture())?[0][2], 3.);
    let mut result = base.clone();
    stream.snapshot(
        &mut result,
        &mut vec![pbr::Attributes::default(); base.len()],
    )?;
    for (v, expected) in result[254..].iter().zip(vertices()) {
        assert_eq!(v.position, [expected.position[0], expected.position[1], 2.]);
        assert_eq!(v.normal, expected.normal);
    }
    // Reading the buffer is not a new pose. Replacing it from the host is.
    query.run(active, &rays, 255)?.wait()?;
    let _upload = stream.update_vertices(&base)?;
    assert!(query.run(active, &rays, 255).is_err());
    for c in [&mut second, &mut cache] {
        query.run(scene.queries(c, flag)?, &rays, 255)?.wait()?;
        assert_eq!(d.read_f32(query.texture())?[0][2], 1.);
    }
    drop(evaluate(false)?);
    drop(cache);
    drop(second);
    let mut new = QueryCache::new(&d);
    query
        .run(scene.queries(&mut new, flag)?, &rays, 255)?
        .wait()?;
    assert_eq!(d.read_f32(query.texture())?[0][2], 3.);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn resident_pose_refits_keep_raster_and_follow_layout_edits() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let base = vertices();
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let (pose, upload) = Stream::from_evaluated_vertices(&ctx, &base)?;
    upload.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&pose, None)?;
    let materials = [[0., 1., 0.], [1., 0., 0.]].map(|emissive| pbr::Material {
        emissive,
        emissive_strength: 1.,
        ..Default::default()
    });
    let size = [17; 2];
    let target = ctx.create_texture(17, 17)?;
    let other = ctx.create_texture(8, 8)?;
    let mut renderer = Renderer3D::new(&ctx);
    let view = View::default();
    assert!(renderer.render_ray_poses(&target, view, &[]).is_err());
    for mode in [TransportMode::Path, TransportMode::Hybrid] {
        let settings = pbr::RaySettings {
            mode,
            environment: [0.; 3],
            bounces: 1,
            ..Default::default()
        };
        // All copies share one deforming mesh. Even when the entire population
        // moves through that pose, only one BLAS needs a refit.
        let mut instances = [0, 1, 2, 3].map(|i| pbr::Instance {
            geometry: &chain,
            material: 0,
            model: Mat4::from_translation(Vec3::X * (i as f32 * 24.)),
            motion_id: i + 1,
        });
        let mut raster = false;
        let mut direct = None;
        for step in 0..7 {
            if step != 4 {
                let offset = if matches!(step, 1 | 3 | 4 | 5) {
                    10.
                } else {
                    0.
                };
                pose.update_vertices(&base.map(|mut v| {
                    v.position[0] += offset;
                    v
                }))?
                .wait()?;
            }
            if step == 3 {
                instances[0].model = Mat4::from_translation(Vec3::X * (-10.));
                instances[0].material = 1;
            }
            if step == 5 {
                renderer.reset_history();
            }
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let frame = if matches!(step, 0 | 1 | 3) {
                scene.render_rays(&mut renderer, &target, size, view, settings, &[])?
            } else {
                renderer.render_ray_poses(&target, view, &[])?
            };
            let has_raster = frame
                .submissions
                .iter()
                .filter_map(tileink::NativeSubmission::pass_info)
                .any(|pass| pass.0 == "Raster visibility");
            if step == 0 {
                raster = has_raster;
            }
            // A paused scene can reuse the previous raster attachments.
            if step != 4 {
                assert_eq!(raster, has_raster, "{mode:?} {step}");
            }
            let selected = renderer.ray_plan().unwrap().direct;
            assert_eq!(*direct.get_or_insert(selected), selected);
            frame.wait()?;
            let snap = renderer.ray_scene().unwrap();
            let st = snap.stats();
            assert_eq!(snap.triangle_count(), 8);
            if matches!(step, 1 | 2 | 5 | 6) {
                assert_eq!(st.update, Update::Refit);
                assert_eq!(
                    (st.mesh_refits, st.mesh_builds, st.instance_writes),
                    (1, 0, 0)
                );
            }
            if step == 3 {
                assert_eq!(st.instance_writes, 1);
            }
            if step == 4 {
                assert_eq!(st.update, Update::Unchanged);
            }
            if matches!(step, 2 | 4 | 5 | 6) {
                assert_eq!(st.checked_instances, 0);
            }
            let c = d.read_f32(renderer.ray_output().unwrap())?[8 * 17 + 8];
            assert_eq!(c[1] > 0.9, matches!(step, 0 | 2), "{mode:?} {step} {c:?}");
            assert_eq!(c[0] > 0.9, matches!(step, 3..=5), "{mode:?} {step} {c:?}");
        }
        assert!(renderer.render_ray_poses(&other, view, &[]).is_err());
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(&mut renderer, &target, [0; 2], view, settings, &[])?
            .wait()?;
        assert!(renderer.render_ray_poses(&target, view, &[]).is_err());
        scene
            .render_rays(&mut renderer, &target, size, view, settings, &[])?
            .wait()?;
        assert!(
            scene
                .render_rays(&mut renderer, &other, size, view, settings, &[])
                .is_err()
        );
        assert!(renderer.render_ray_poses(&target, view, &[]).is_err());
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn resident_pose_keeps_updating_large_mesh_across_periodic_deadlines() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    // One continuously updated mesh, no siblings or application-supplied
    // motion hints. Changing positions must be visible even on the old
    // full-build deadline, independently of the TLAS maintenance clock.
    let mut grid = Vec::new();
    let mut indices = Vec::new();
    for y in 0..32 {
        for x in 0..32 {
            let offset = grid.len() as u32;
            indices.extend(QUAD.iter().map(|i| offset + i));
            grid.extend(vertices().map(|mut v| {
                v.position[0] = (v.position[0] + 8. * x as f32) / 32. - 3.9;
                v.position[1] = (v.position[1] + 8. * y as f32) / 32. - 3.9;
                v
            }));
        }
    }
    let mut moved = grid.clone();
    for v in &mut moved {
        v.position[0] += 12.;
    }
    let mesh = Mesh::new(&ctx, &grid, &indices)?;
    let (pose, upload) = Stream::from_evaluated_vertices(&ctx, &grid)?;
    upload.wait()?;
    let geometry = LodChain::new(&mesh).with_stream(&pose, None)?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 17)?;
    let view = View::default();
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            emissive: [1., 0., 0.],
            emissive_strength: 1.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &geometry,
            material: 0,
            model: Mat4::IDENTITY,
            motion_id: 1,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let settings = pbr::RaySettings {
        mode: TransportMode::Path,
        bounces: 1,
        environment: [0.; 3],
        ..Default::default()
    };
    scene
        .render_rays(&mut renderer, &target, [17; 2], view, settings, &[])?
        .wait()?;
    let limit = BuildPolicy::default().max_refits;
    for step in 1..=limit + 2 {
        let visible = step % 2 == 0;
        pose.update_vertices(if visible { &grid } else { &moved })?
            .wait()?;
        renderer.render_ray_poses(&target, view, &[])?.wait()?;
        let stats = renderer.ray_scene().unwrap().stats();
        assert_eq!(
            (stats.mesh_builds, stats.mesh_refits),
            (0, 1),
            "step {step}"
        );
        if step >= limit {
            let c = device.read_f32(renderer.ray_output().unwrap())?[8 * 17 + 8];
            assert_eq!(c[0] > 0.9, visible, "step {step}: {c:?}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn resident_pose_groups_rebuild_separately_and_follow_dirty_siblings() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let base = vertices();
    let moved = |x: f32| {
        base.map(|mut v| {
            v.position[0] += x;
            v.position[2] += 0.5;
            v
        })
    };
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let stream = || -> Result<Stream> {
        let (s, upload) = Stream::from_evaluated_vertices(&ctx, &base)?;
        upload.wait()?;
        Ok(s)
    };
    let (back, front, other) = (stream()?, stream()?, stream()?);
    let chains = [
        LodChain::new(&mesh).with_stream(&back, None)?,
        LodChain::new(&mesh).with_stream(&front, None)?,
        LodChain::new(&mesh).with_stream(&other, None)?,
    ];
    let materials = [[0., 1., 0.], [1., 0., 0.]].map(|emissive| pbr::Material {
        emissive,
        emissive_strength: 1.,
        ..Default::default()
    });
    // Front and back have the same placements. Only the second member
    // changes, so its physical BLAS must also be updated on rebuild frames.
    let instances = [(0, 0.), (1, 0.), (0, 24.), (1, 24.), (2, 48.)];
    let draws = std::array::from_fn::<_, 5, _>(|i| {
        let (id, x) = instances[i];
        pbr::Instance {
            geometry: &chains[id],
            material: id % 2,
            model: Mat4::from_translation(Vec3::X * x),
            motion_id: i as u64 + 1,
        }
    });
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 17)?;
    let view = View::default();
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &draws,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let settings = pbr::RaySettings {
        mode: TransportMode::Path,
        bounces: 1,
        environment: [0.; 3],
        ..Default::default()
    };
    scene
        .render_rays(&mut renderer, &target, [17; 2], view, settings, &[])?
        .wait()?;
    let stats = renderer.ray_scene().unwrap().stats();
    assert_eq!((stats.mesh_builds, stats.instance_writes), (2, 3));
    let limit = tileink::scene3d::sampling::scene::BuildPolicy::default().max_refits;
    let mut refreshed = Vec::new();
    for step in 1..=limit + 2 {
        let red = step % 2 == 1;
        front
            .update_vertices(&moved(if red { 0. } else { 12. }))?
            .wait()?;
        let moving = step > 4;
        if moving {
            other.update_vertices(&moved(0.))?.wait()?;
        }
        renderer.render_ray_poses(&target, view, &[])?.wait()?;
        let stats = renderer.ray_scene().unwrap().stats();
        assert_eq!(stats.instance_writes, 0);
        assert_eq!(
            stats.mesh_builds + stats.mesh_refits,
            1 + usize::from(moving)
        );
        if stats.mesh_builds != 0 {
            assert_eq!(stats.mesh_builds, 1);
            refreshed.push(step);
        }
        if stats.mesh_builds != 0 || step >= limit {
            let c = device.read_f32(renderer.ray_output().unwrap())?[8 * 17 + 8];
            assert_eq!(c[0] > 0.9, red, "step {step}: {c:?}");
            assert_eq!(c[1] > 0.9, !red, "step {step}: {c:?}");
        }
    }
    assert_eq!(refreshed, [limit / 4 + 1, 4 + 3 * limit / 4 + 1]);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn resident_pose_groups_preserve_logical_hits_and_split_on_independent_motion() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let base = vertices();
    let moved = |offset: f32| {
        base.map(|mut v| {
            v.position[0] += offset;
            v.position[2] += 0.5;
            v
        })
    };
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let (back, upload) = Stream::from_evaluated_vertices(&ctx, &base)?;
    upload.wait()?;
    let (front, upload) = Stream::from_evaluated_vertices(&ctx, &moved(0.))?;
    upload.wait()?;
    let chains = [
        LodChain::new(&mesh).with_stream(&back, None)?,
        LodChain::new(&mesh).with_stream(&front, None)?,
    ];
    let materials = [[0., 1., 0.], [1., 0., 0.]].map(|emissive| pbr::Material {
        emissive,
        emissive_strength: 1.,
        ..Default::default()
    });
    let mut instances = [0, 1, 2, 3].map(|i| pbr::Instance {
        geometry: &chains[i % 2],
        material: i % 2,
        model: Mat4::from_translation(Vec3::X * (24. * (i / 2) as f32)),
        motion_id: i as u64 + 1,
    });
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 17)?;
    let view = View::default();
    let settings = pbr::RaySettings {
        mode: TransportMode::Path,
        bounces: 1,
        environment: [0.; 3],
        ..Default::default()
    };
    for step in 0..6 {
        match step {
            1 | 5 => front.update_vertices(&moved(12.))?.wait()?,
            2 => front.update_vertices(&moved(0.))?.wait()?,
            3 => {
                instances[0].model = Mat4::from_translation(Vec3::X * 12.);
                instances[1].model = instances[0].model;
            }
            4 => instances[1].model = Mat4::IDENTITY,
            _ => {}
        }
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let job = if matches!(step, 1 | 2 | 5) {
            renderer.render_ray_poses(&target, view, &[])?
        } else {
            scene.render_rays(&mut renderer, &target, [17; 2], view, settings, &[])?
        };
        job.wait()?;
        let snapshot = renderer.ray_scene().unwrap();
        assert_eq!(snapshot.triangle_count(), 8);
        let st = snapshot.stats();
        match step {
            0 => assert_eq!((st.mesh_builds, st.instance_writes), (1, 2)),
            1 | 2 | 5 => assert_eq!((st.mesh_refits, st.instance_writes), (1, 0)),
            3 => assert_eq!(st.instance_writes, 1),
            4 => assert_eq!(st.mesh_builds, 2),
            _ => unreachable!(),
        }
        let c = device.read_f32(renderer.ray_output().unwrap())?[8 * 17 + 8];
        assert_eq!(c[0] > 0.9, matches!(step, 0 | 2 | 4), "step {step}: {c:?}");
        assert_eq!(c[1] > 0.9, step == 1, "step {step}: {c:?}");
    }
    ctx.check_validation()?;
    Ok(())
}
