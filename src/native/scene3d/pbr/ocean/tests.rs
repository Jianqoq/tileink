use super::*;
use crate::native::scene3d::{ComputeBatch, Vec3, lifetime_tests::context};
#[test]
fn wave_normals_and_breaking_use_both_horizontal_displacements() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let ocean = Ocean {
        time: 2.15,
        direction: 1.4,
        ..Ocean::default()
    };
    field.update(&ctx, ocean, [0.; 2])?.unwrap().wait()?;
    assert!(field.update(&ctx, ocean, [0.; 2])?.is_none());
    let mut read = ComputeBatch::new();
    for t in [&field.displacement, &field.surface] {
        let id = read.import_texture(t).map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
    }
    let data = ctx.submit_compute(&read)?.readback()?;
    for (band, period) in [256., 32., 4.].into_iter().enumerate() {
        let pixel = |map: usize, x: usize, z: usize| {
            let offset = (65536 * band + 256 * (z % 256) + x % 256) * 16;
            bytemuck::pod_read_unaligned::<[f32; 4]>(&data[map][offset..offset + 16])
        };
        let disp = |x, z| {
            let [h, imaginary, dx, dz] = pixel(0, x, z);
            assert!(imaginary.abs() < 1e-5);
            Vec3::new(dx, h, dz)
        };
        for (x, z) in [(0, 0), (255, 255), (74, 99), (63, 16), (128, 48)] {
            let dx = Vec3::X + (disp(x + 1, z) - disp(x + 255, z)) * (128. / period);
            let dz = Vec3::Z + (disp(x, z + 1) - disp(x, z + 255)) * (128. / period);
            let n = dz.cross(dx);
            let [_, sx, sz, j] = pixel(1, x, z);
            assert!(
                (j - n.y).abs() < 1e-5,
                "band {band}, ({x},{z}): {j} vs {}",
                n.y
            );
            assert!((sx + n.x / n.y.max(0.2)).abs() < 1e-5);
            assert!((sz + n.z / n.y.max(0.2)).abs() < 1e-5);
        }
    }
    ctx.check_validation()
}

// Arbitrary opaque geometry (the Studio vase, a pier, etc.) must never
// generate surf. Only explicitly supplied bathymetry can break waves.
#[test]
fn foam_requires_a_wet_bank_or_relative_motion() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let mut ocean = Ocean {
        enabled: true,
        wind_speed: 0.,
        ..Default::default()
    };
    let mut at = |ocean: Ocean| -> Result<[f32; 4], NativeError> {
        field.update(&ctx, ocean, [0.; 2])?.unwrap().wait()?;
        let mut read = ComputeBatch::new();
        let id = read
            .import_texture(&field.surface)
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&read)?.readback()?;
        let i = ((768 + 128) * 256 + 128) * 16;
        Ok(bytemuck::pod_read_unaligned(&data[0][i..i + 16]))
    };
    assert_eq!(at(ocean)?[0], 0.);
    ocean.coast.banks[0] = Bank {
        center: [-5.25, 0.],
        radius: 5.,
        slope: 1.,
    };
    let coast = at(ocean)?;
    assert!((coast[1] - 0.25).abs() < 1e-4 && coast[2] == 0.25);
    assert_eq!(coast[0], 0.);
    ocean.coast.current = [-2., 0.];
    assert!(at(ocean)?[0] > 0.1);
    ocean.coast.banks[0].slope = -1.;
    assert!(!ocean.valid());
    ctx.check_validation()
}

#[test]
fn foam_advects_across_grid_shifts_and_clears_on_seek() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let mut w = Ocean {
        enabled: true,
        wind_speed: 0.,
        ..Ocean::default()
    };
    w.coast.current = [3.75, 0.];
    w.wakes[0] = Wake {
        stern: [0., 0.5],
        velocity: [3.75, 5.],
    };
    let mut read_at = |w: Ocean| {
        field.update(&ctx, w, [0.; 2])?.unwrap().wait()?;
        assert!(field.update(&ctx, w, [0.; 2])?.is_none());
        let mut read = ComputeBatch::new();
        let id = read
            .import_texture(&field.surface)
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&read)?.readback()?;
        let i = ((768 + 128) * 256 + 128) * 16;
        Ok::<_, NativeError>(bytemuck::pod_read_unaligned::<f32>(&data[0][i..i + 4]))
    };
    let center = read_at(w)?;
    w.wakes[0].stern[0] = 0.75;
    let initial = read_at(w)?;
    assert!(
        center < initial * 0.45 && initial < 0.95,
        "wake must leave a trough between two shoulders"
    );
    w.time = 0.1;
    w.coast.focus[0] = CELL;
    w.wakes[0] = Wake::default();
    let trail = read_at(w)?;
    assert!(trail > 0.1 && trail < initial);
    w.time = 0.;
    assert_eq!(read_at(w)?, 0.);
    ctx.check_validation()
}

#[test]
fn reprojection_reads_both_prior_height_bands_once() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let mut w = Ocean {
        enabled: true,
        ..Ocean::default()
    };
    let read = |t: &NativeTexture| -> Result<Vec<u8>, NativeError> {
        let mut ops = ComputeBatch::new();
        let id = ops.import_texture(t).map_err(NativeError::Recording)?;
        ops.readback(id).map_err(NativeError::Recording)?;
        Ok(ctx.submit_compute(&ops)?.readback()?.remove(0))
    };
    field.update(&ctx, w, [0.; 2])?.unwrap().wait()?;
    let before = read(&field.surface)?;
    w.time += 0.016;
    assert!(field.advances(w));
    field.update(&ctx, w, [0.; 2])?.unwrap().wait()?;
    assert!(!field.advances(w));
    let after = read(&field.surface)?;
    for i in [0, 259, 45002, 65535] {
        let k = (1025 * 256 + i) * 16;
        assert_eq!(&after[k..k + 4], &before[i * 16..i * 16 + 4]);
        let m = (65536 + i) * 16;
        assert_eq!(&after[k + 4..k + 8], &before[m..m + 4]);
    }
    w.time += 1.;
    assert!(!field.advances(w));
    ctx.check_validation()
}

#[test]
fn shallows_preserve_still_water_and_stop_flux_at_dry_banks() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let mut w = Ocean {
        enabled: true,
        wind_speed: 0.,
        ..Ocean::default()
    };
    w.coast.banks[0] = Bank {
        center: [-4., 0.],
        radius: 4.,
        slope: 0.6,
    };
    for i in 0..20 {
        w.time = i as f32 / 30.;
        if i == 3 {
            w.wind_speed = 8.;
        }
        field.update(&ctx, w, [0.; 2])?.unwrap().wait()?;
        if i != 2 && i != 19 {
            continue;
        }
        let mut ops = ComputeBatch::new();
        let id = ops
            .import_texture(&field.surface)
            .map_err(NativeError::Recording)?;
        ops.readback(id).map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&ops)?.readback()?;
        let state = |x: usize| {
            let k = ((1281 + 128) * 256 + x) * 16;
            bytemuck::pod_read_unaligned::<[f32; 4]>(&data[0][k..k + 16])
        };
        assert_eq!(state(126), [0.; 4]);
        let mut energy = 0.;
        for x in 129..145 {
            let [h, u, v, depth] = state(x);
            assert!(h >= -depth && h.abs() <= 0.5 && u.is_finite() && v.is_finite());
            energy += h.abs() + u.abs() + v.abs();
        }
        assert_eq!(energy > 0., i > 2);
    }
    ctx.check_validation()
}

#[test]
fn contacts_send_displacement_and_return_the_water_level_after_retirement()
-> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let mut w = Ocean {
        enabled: true,
        wind_speed: 0.,
        level: 0.6,
        ..Ocean::default()
    };
    w.coast.contacts[0] = WaterContact {
        center: [0., 0.],
        radius: 0.65,
        bottom: 0.3,
        velocity: [0., -2., 0.],
        ..Default::default()
    };
    for i in 0..5 {
        w.time = i as f32 / 60.;
        let ticket = field.update(&ctx, w, [0.; 2])?.unwrap();
        if i == 0 {
            assert!(field.feedback.get().is_none());
        }
        ticket.wait()?;
        let sample = field.feedback.get().unwrap();
        assert_eq!(sample.time, w.time);
        if i == 0 {
            assert!((sample.water[0].height - 0.6).abs() < 1e-5);
        }
        if i == 4 {
            assert!(sample.water[0].height < 0.59);
        }
    }
    w.coast.contacts[0].radius = f32::INFINITY;
    assert!(!w.valid());
    ctx.check_validation()
}

#[test]
fn ocean_wave_trains_are_finite_reproducible_and_independent_of_fft_history()
-> Result<(), NativeError> {
    let ctx = context()?;
    let mut f = Field::new(&ctx)?;
    let mut sea = Ocean {
        time: 1.,
        wave_trains: true,
        ..Default::default()
    };
    let mut render = |s: Ocean| -> Result<Vec<u8>, NativeError> {
        f.update(&ctx, s, [0.; 2])?.unwrap().wait()?;
        let mut read = ComputeBatch::new();
        let t = read
            .import_texture(&f.displacement)
            .map_err(NativeError::Recording)?;
        read.readback(t).map_err(NativeError::Recording)?;
        Ok(ctx.submit_compute(&read)?.readback()?.remove(0))
    };
    let a = render(sea)?;
    assert!(
        a.as_chunks::<4>()
            .0
            .iter()
            .all(|b| bytemuck::pod_read_unaligned::<f32>(b).is_finite())
    );
    for band in a.as_chunks::<{ 256 * 256 * 16 }>().0 {
        let rms = (band
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| bytemuck::pod_read_unaligned::<f32>(&b[..4]).powi(2))
            .sum::<f32>()
            / 65536.)
            .sqrt();
        assert!((1e-6..2.).contains(&rms), "{rms}");
    }
    assert_ne!(
        a,
        render(Ocean {
            wave_trains: false,
            ..sea
        })?
    );
    assert_eq!(a, render(sea)?);
    sea.time += 0.1;
    assert_ne!(a, render(sea)?);
    sea.wind_speed = 0.;
    assert!(
        render(sea)?
            .as_chunks::<4>()
            .0
            .iter()
            .all(|b| bytemuck::pod_read_unaligned::<f32>(b) == 0.)
    );
    ctx.check_validation()
}
