//! Compare corrected samples to a finite reference sum. This exercises
//! probabilities, reprojection and current visibility, not a lighting model.
use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences};

const WIDTH: usize = 64;
const HEIGHT: usize = 48;
const N: usize = WIDTH * HEIGHT;

#[derive(Default)]
struct Moments {
    count: usize,
    sum: f64,
    squares: f64,
    pairs: usize,
    product: f64,
    motion: f64,
    bright: usize,
}
impl Moments {
    fn add(&mut self, value: f64, previous: Option<f64>, bright: bool) {
        self.count += 1;
        self.sum += value;
        self.squares += value * value;
        self.bright += usize::from(bright);
        if let Some(p) = previous {
            self.pairs += 1;
            self.product += (p - 4.) * (value - 4.);
            self.motion += (value - p).abs();
        }
    }
    fn check(&self, label: &str, di: bool) {
        let mean = self.sum / self.count as f64;
        let variance = (self.squares / self.count as f64 - mean * mean).max(0.);
        let covariance = self.product / self.pairs as f64 - (mean - 4.).powi(2);
        let correlation = if variance > 1e-12 {
            covariance / variance
        } else {
            0.
        };
        let motion = self.motion / self.pairs as f64;
        let bright = self.bright as f64 / self.count as f64;
        println!(
            "light-quality {label} {mean:.7} {variance:.7} {correlation:.7} {motion:.7} {bright:.7}"
        );
        assert!((mean - 4.).abs() < 0.06);
        assert!(variance < if di { 0.4 } else { 1.6 });
        assert!(motion < if di { 0.6 } else { 1.5 });
        assert!(correlation.abs() < 1.06);
        if label == "bvh" {
            assert!((bright - 0.7375).abs() < 0.012 && correlation.abs() < 0.06);
        }
    }
}

#[test]
fn light_quality_finite_reference_with_motion_and_current_visibility() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75, 0.25])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    let point = LightKind::Point { position: [0.; 3] };
    let lights = GpuLights::new(
        &d,
        &[Light::new(point, [1.; 3]), Light::new(point, [3.; 3])],
    )?;
    let grid = LightSelection::ReGir(LightGrid {
        origin: [-3.; 3],
        cell_size: 6.,
        dimensions: [1; 3],
        slots: 4096,
        candidates: 16,
    });
    let clip = LightSelection::ReGirClipmap(LightClipmap {
        slots: 64,
        dimensions: [4; 3],
        levels: 3,
        ..Default::default()
    });
    let options = [
        ("bvh", LightSelection::LightBvh),
        ("grid", grid),
        ("clip", clip),
    ];
    for (label, selection) in options {
        for di in [false, true] {
            let mut hits = GpuVisibility::new(&d, [WIDTH as u32, HEIGHT as u32])?;
            let mut samples = GpuLightSampler::new(&hits)?;
            samples.selection = selection;
            if di {
                samples.reuse = LightReuse::Restir(RestirLights::default());
            }
            let mut stats = Moments::default();
            let mut prior = vec![0.; N];
            let base = Sampler::new(739, Sequences::uniform(Sequence::Pcg), 4)?;
            for frame in 0..12 {
                // Shift two pixels per frame, rejecting donors at the left edge.
                let dx = 4. * frame as f32 / WIDTH as f32;
                let camera = PrimaryCamera {
                    view_projection: Mat4::from_translation(Vec3::X * dx),
                    mask: 1,
                    ..Default::default()
                };
                hits.run(scene, camera)?.wait()?;
                let mask = if frame % 2 == 0 { 1 } else { 2 };
                samples
                    .run(
                        scene,
                        &hits,
                        &lights,
                        LightDraw {
                            sampler: base.frame(frame),
                            index: 0,
                            mask,
                        },
                    )?
                    .wait()?;
                let out = d.read_f32(samples.output().unwrap())?;
                if let Some(bank) = samples.reservoirs() {
                    let bank = d.read_f32(bank)?;
                    assert_eq!(bank[2 * N][2], 4.);
                    if frame > 0 {
                        assert!(bank[2 * N + WIDTH / 2][2] > 4.);
                    }
                }
                // Read previous samples before overwriting their slots.
                for i in (0..N).rev() {
                    let rgb = out[N + i];
                    let [weight, _, _, tr] = out[2 * N + i];
                    assert_eq!(tr, if mask == 1 { 1. } else { 0. });
                    let v = f64::from(weight * rgb[0]);
                    let prev = (frame != 0 && i % WIDTH >= 2).then(|| prior[i - 2]);
                    stats.add(v, prev, rgb[3] == 2.);
                    prior[i] = v;
                }
            }
            let name = if di {
                format!("{label}-di")
            } else {
                label.to_owned()
            };
            stats.check(&name, di);
        }
    }
    Ok(())
}

#[test]
fn light_quality_mixed_sources_share_the_same_di_draw_and_stable_ids() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75, 0.25])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    let mut hits = GpuVisibility::new(&d, [WIDTH as u32, HEIGHT as u32])?;
    let mut samples = GpuLightSampler::new(&hits)?;
    let kind = LightKind::Point { position: [0.; 3] };
    let mut lights = GpuLights::new(
        &d,
        &[Light::new(kind, [0.; 3]), Light::new(kind, [1., 0., 0.])],
    )?;
    lights.set_mesh_lights(&[MeshLight {
        instance: 1,
        emission: [0., 1., 0.],
        two_sided: true,
    }])?;
    lights.set_environment(Some(GpuEnvironment::from_latlong(
        &d,
        [2, 1],
        &[[0., 0., 1.]; 2],
    )?))?;
    let base = Sampler::new(27, Sequences::uniform(Sequence::Pcg), 4)?;
    samples.reuse = LightReuse::Restir(RestirLights::default());
    for frame in 0..3 {
        if frame == 1 {
            samples.selection = LightSelection::ReGirClipmap(LightClipmap {
                slots: 64,
                dimensions: [4; 3],
                ..Default::default()
            });
        }
        hits.run(
            scene,
            PrimaryCamera {
                mask: 1,
                ..Default::default()
            },
        )?
        .wait()?;
        samples
            .run(
                scene,
                &hits,
                &lights,
                LightDraw {
                    sampler: base.frame(frame),
                    index: 0,
                    mask: 0,
                },
            )?
            .wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        let mut counts = [0; 3];
        for i in 0..N {
            let id = image[i + N][3] as usize - 2;
            counts[id] += 1;
            let [w, pdf, _, tr] = image[i + 2 * N];
            assert!(w.is_finite() && w > 0. && tr == 1.);
            assert_eq!(image[i + N][id], 1.);
            if id == 0 {
                assert_eq!(pdf, 0.);
            } else {
                assert!(pdf > 0. && pdf.is_finite());
            }
            assert_eq!(image[i][3] > 1e30, id == 2);
        }
        assert!(counts.iter().all(|&count| count > 0), "{counts:?}");
    }
    Ok(())
}
