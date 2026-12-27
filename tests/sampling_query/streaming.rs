//! Same frame, scene and camera, with only a few changed geometry slots.
use super::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tileink::scene3d::{
    Msaa, Renderer3D, View, pbr,
    streaming::{GeometryStream, MeshPage, StreamBudget},
};

const fn limits(bytes: u64) -> StreamBudget {
    StreamBudget {
        device_bytes: bytes,
        host_bytes: 64 << 10,
        workers: 2,
        frame_time: None,
    }
}

fn page(indices: &'static [u32], calls: Arc<AtomicUsize>) -> Result<MeshPage> {
    Ok(MeshPage::new(4, indices.len(), move |v, i| {
        calls.fetch_add(1, Ordering::Relaxed);
        v.copy_from_slice(&vertices());
        i.copy_from_slice(indices);
        Ok(())
    })?)
}

#[test]
fn streaming_mesh_batches_reuse_static_blases_without_publishing_a_view() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let meshes = [
        Mesh::new(&ctx, &vertices(), &[0, 1, 2])?,
        Mesh::new(&ctx, &vertices(), &[2, 3, 0])?,
        Mesh::new(&ctx, &vertices(), QUAD)?,
    ];
    let mut prepared = Renderer3D::new(&ctx);
    prepared.set_ray_streaming(true);
    assert!(prepared.prepare_ray_meshes(&[]).is_err());
    let a = prepared.prepare_ray_meshes(&[&meshes[0], &meshes[1]])?;
    let b = prepared.prepare_ray_meshes(&[&meshes[2]])?;
    assert!(prepared.ray_scene().is_none());
    assert!(prepared.ray_output().is_none());

    let target = ctx.create_texture(64, 48)?;
    let chains = meshes.each_ref().map(LodChain::new);
    let objects = [0, 1, 2].map(|i| pbr::Instance {
        geometry: &chains[i],
        material: 0,
        motion_id: i as u64 + 1,
        model: Mat4::from_translation(Vec3::X * (i as f32 - 1.))
            * Mat4::from_scale(Vec3::splat(0.15)),
    });
    let draw = |renderer: &mut Renderer3D, target: &NativeTexture, size| {
        pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material::default()],
            instances: &objects,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        }
        .render_rays(
            renderer,
            target,
            size,
            View::default(),
            pbr::RaySettings {
                mode: TransportMode::Path,
                single_frame: true,
                bounces: 1,
                environment: [0.85; 3],
                ..Default::default()
            },
            &[],
        )
    };
    // Submission order suffices even if the host has not yet retired either job.
    let frame = draw(&mut prepared, &target, [64, 48])?;
    a.wait()?;
    b.wait()?;
    frame.wait()?;
    let view = prepared.ray_scene().ok_or("missing prepared view")?;
    assert_eq!(view.stats().mesh_builds, 0);
    assert_eq!(view.mesh_count(), 3);
    let actual = target.readback()?.readback()?.pixels;
    let mut direct = Renderer3D::new(&ctx);
    draw(&mut direct, &target, [64, 48])?.wait()?;
    assert_eq!(
        direct
            .ray_scene()
            .ok_or("missing direct view")?
            .stats()
            .mesh_builds,
        3
    );
    let reference = target.readback()?.readback()?.pixels;
    assert!(actual == reference, "preparing geometry changed the image");

    let resized = ctx.create_texture(80, 48)?;
    draw(&mut prepared, &resized, [80, 48])?.wait()?;
    assert_eq!(
        prepared
            .ray_scene()
            .ok_or("missing resized view")?
            .stats()
            .mesh_builds,
        0
    );
    Ok(())
}

#[test]
fn streamed_slots_match_full_frames_and_do_not_revisit_other_instances() -> Result<()> {
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    if ctx.capabilities().gpu_timestamps {
        ctx.set_gpu_timing(true)?;
    }
    let mut stream = GeometryStream::new(&ctx, limits(0))?;
    let calls = Arc::new(AtomicUsize::new(0));
    let a = page(&[0, 1, 3], Arc::clone(&calls))?;
    let b = page(&[1, 2, 3], Arc::clone(&calls))?;
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let quad = Mesh::new(&ctx, &vertices(), QUAD)?;
    let initial = Mesh::new(&ctx, &vertices(), QUAD)?;
    let reference = Mesh::new(&ctx, &vertices(), &[0, 1, 3])?;
    let q = LodChain::new(&quad);
    let start = LodChain::new(&initial);
    let expected = LodChain::new(&reference);
    let size = [128, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    let view = View::default();
    let mut r = Renderer3D::new(&ctx);
    let materials = [pbr::Material {
        color: [1., 0.05, 0.1, 1.],
        roughness: 1.,
        ..Default::default()
    }];
    let mut instances = [0, 1, 2].map(|i| pbr::Instance {
        motion_id: (i as u64 + 1) * 23,
        geometry: if i == 1 { &start } else { &q },
        material: 0,
        model: Mat4::from_translation(Vec3::X * ((i as f32 - 1.) * 1.8))
            * Mat4::from_scale(Vec3::splat(0.2)),
    });
    let draw = |r: &mut Renderer3D, items: &[pbr::Instance<'_>]| {
        pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: items,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        }
        .render_rays(
            r,
            &target,
            size,
            view,
            pbr::RaySettings {
                mode: TransportMode::Path,
                single_frame: true,
                bounces: 1,
                environment: [0.85; 3],
                ..Default::default()
            },
            &[],
        )
    };
    draw(&mut r, &instances)?.wait()?;
    instances.swap(1, 2);
    draw(&mut r, &instances)?.wait()?;
    let original = target.readback()?.readback()?.pixels;
    let swap = |r: &mut Renderer3D, s: &mut GeometryStream, m: &MeshPage| {
        r.render_streamed_rays(&target, view, &[], s, &[(2, m)])
    };
    swap(&mut r, &mut stream, &a)?.wait()?;
    let actual = target.readback()?.readback()?.pixels;
    assert_ne!(actual, original);
    let stats = r.ray_scene().ok_or("missing ray scene")?.stats();
    assert_eq!(
        (
            stats.checked_instances,
            stats.instance_writes,
            stats.mesh_builds
        ),
        (1, 1, 1)
    );
    assert!(stream.stats().resident_bytes > a.bytes());
    // Requests for the same content keep the same BLAS even at zero cache budget.
    let same_page = a.clone();
    swap(&mut r, &mut stream, &same_page)?.wait()?;
    assert_eq!(
        r.ray_scene()
            .ok_or("missing ray scene")?
            .stats()
            .instance_writes,
        0
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    for edits in [
        [(2, &initial), (2, &initial)],
        [(2, &initial), (3, &initial)],
        [(2, &initial), (0, &quad)],
    ] {
        assert!(r.render_ray_meshes(&target, view, &[], &edits).is_err());
    }
    r.render_ray_poses(&target, view, &[])?.wait()?;
    assert_eq!(target.readback()?.readback()?.pixels, actual);
    instances[2].geometry = &expected;
    draw(&mut Renderer3D::new(&ctx), &instances)?.wait()?;
    assert_eq!(target.readback()?.readback()?.pixels, actual);
    let first = swap(&mut r, &mut stream, &b)?;
    assert!(stream.mesh(&a).is_none());
    let second = swap(&mut r, &mut stream, &a)?;
    assert!(stream.mesh(&b).is_none());
    second.wait()?;
    first.wait()?;
    assert_eq!(target.readback()?.readback()?.pixels, actual);
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    Ok(())
}

#[test]
fn required_pages_retry_bad_sources_and_never_substitute_an_unrelated_mesh() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let mut stream = GeometryStream::new(&ctx, limits(8 << 20))?;
    let mut invalid = limits(1024);
    invalid.workers = 0;
    assert!(GeometryStream::new(&ctx, invalid).is_err());
    invalid.workers = 1;
    invalid.frame_time = Some(Duration::ZERO);
    assert!(GeometryStream::new(&ctx, invalid).is_err());
    assert!(MeshPage::new(3, 2, |_, _| Ok(())).is_err());
    assert!(MeshPage::new(usize::MAX, 3, |_, _| Ok(())).is_err());
    let calls = Arc::new(AtomicUsize::new(0));
    let reads = Arc::clone(&calls);
    let a = MeshPage::new(4, 6, move |v, i| {
        let n = reads.fetch_add(1, Ordering::Relaxed);
        v.copy_from_slice(&vertices());
        i.copy_from_slice(QUAD);
        match n {
            0 => Err(std::io::Error::other("source interrupted")),
            1 => {
                i[0] = 4;
                Ok(())
            }
            2 => {
                v[2].position[0] = f32::NAN;
                Ok(())
            }
            _ => Ok(()),
        }
    })?;
    for _ in 0..3 {
        assert!(stream.require(&[&a]).is_err());
        assert!(stream.mesh(&a).is_none());
        assert_eq!(stream.stats().host_bytes, 0);
    }
    stream.require(&[&a, &a])?;
    assert_eq!(calls.load(Ordering::Relaxed), 4);
    let next = page(QUAD, Arc::clone(&calls))?;
    stream.prefetch(&next, 1);
    stream.cancel_prefetch();
    stream.require(&[])?;
    assert_eq!(calls.load(Ordering::Relaxed), 4);
    stream.require(&[&next])?;
    assert!(stream.mesh(&a).is_some());
    assert!(stream.mesh(&next).is_some());
    assert_eq!(calls.load(Ordering::Relaxed), 5);
    Ok(())
}

#[test]
fn first_slot_handoff_preserves_masked_tlas_padding_and_caches_the_blas() -> Result<()> {
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    ctx.set_gpu_timing(false)?;
    let mut stream = GeometryStream::new(&ctx, limits(8 << 20))?;
    let calls = Arc::new(AtomicUsize::new(0));
    let a = page(&[0, 1, 3], Arc::clone(&calls))?;
    let b = page(&[1, 2, 3], Arc::clone(&calls))?;
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let quad = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&quad);
    let size = [96, 80];
    let target = ctx.create_texture(size[0], size[1])?;
    let view = View::default();
    let mut r = Renderer3D::new(&ctx);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material::default()],
        instances: &[pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 9,
            model: Mat4::from_scale(Vec3::splat(0.25)),
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    scene
        .render_rays(
            &mut r,
            &target,
            size,
            view,
            pbr::RaySettings {
                mode: TransportMode::Path,
                single_frame: true,
                bounces: 1,
                environment: [0.85; 3],
                ..Default::default()
            },
            &[],
        )?
        .wait()?;
    stream.prefetch(&a, 6);
    r.render_streamed_rays(&target, view, &[], &mut stream, &[])?
        .wait()?;
    assert_eq!(stream.stats().prefetched, 1);
    assert_eq!(stream.stats().promoted, 0);
    let mut pixels = Vec::new();
    for p in [&a, &b, &a] {
        r.render_streamed_rays(&target, view, &[], &mut stream, &[(0, p)])?
            .wait()?;
        pixels.push(target.readback()?.readback()?.pixels);
    }
    assert_ne!(pixels[0], pixels[1]);
    assert_eq!(pixels[0], pixels[2]);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(stream.stats().loaded, 0);
    assert_eq!(r.ray_scene().ok_or("missing scene")?.stats().mesh_builds, 0);
    unexpected_request(&mut r, &target, view, &mut stream)?;
    // The stream may go away while an accepted frame is still in flight.
    let job = r.render_streamed_rays(&target, view, &[], &mut stream, &[(0, &b)])?;
    drop(stream);
    job.wait()?;
    assert_eq!(pixels[1], target.readback()?.readback()?.pixels);
    Ok(())
}

// Keep a wrong hint deliberately blocked. A surprise request must make
// progress without waiting for the unrelated I/O or starting the other hint.
fn unexpected_request(
    renderer: &mut Renderer3D,
    target: &NativeTexture,
    view: View,
    stream: &mut GeometryStream,
) -> Result<()> {
    use std::sync::{Mutex, mpsc};
    let (started, ready) = mpsc::channel();
    let (release, stop) = mpsc::channel();
    let stop = Mutex::new(stop);
    let wrong = MeshPage::new(4, 6, move |_, _| {
        started.send(()).map_err(std::io::Error::other)?;
        stop.lock()
            .map_err(|_| std::io::Error::other("poisoned reader"))?
            .recv_timeout(Duration::from_secs(10))
            .map_err(std::io::Error::other)?;
        Err(std::io::Error::other("cancelled source"))
    })?;
    let calls = Arc::new(AtomicUsize::new(0));
    let later = page(QUAD, Arc::clone(&calls))?;
    let surprise = page(QUAD, Arc::clone(&calls))?;
    stream.prefetch(&later, 6);
    stream.prefetch(&wrong, 4);
    renderer
        .render_streamed_rays(target, view, &[], stream, &[])?
        .wait()?;
    assert_eq!(stream.stats().prefetched, 1);
    ready.recv_timeout(Duration::from_secs(5))?;
    stream.cancel_prefetch();
    renderer
        .render_streamed_rays(target, view, &[], stream, &[(0, &surprise)])?
        .wait()?;
    release.send(())?;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(stream.mesh(&later).is_none());
    assert!(stream.mesh(&surprise).is_some());
    Ok(())
}

#[test]
fn binary_sources_validate_before_publication_and_evict_only_idle_entries() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let tmp = tempfile::tempdir()?;
    let v = tmp.path().join("v");
    let i = tmp.path().join("i");
    let a = MeshPage::from_files(4, 6, &v, &i)?;
    let mut stream = GeometryStream::new(
        &ctx,
        StreamBudget {
            host_bytes: 0,
            ..limits(2 * a.bytes())
        },
    )?;
    assert!(stream.require(&[&a]).is_err());
    std::fs::write(&v, bytemuck::cast_slice(&vertices()))?;
    std::fs::write(&i, [0; 23])?;
    assert!(stream.require(&[&a]).is_err());
    std::fs::write(&i, [0; 25])?;
    assert!(stream.require(&[&a]).is_err());
    std::fs::write(&i, bytemuck::cast_slice(QUAD))?;
    let b = MeshPage::from_files(4, 6, &v, &i)?;
    let c = MeshPage::from_files(4, 6, &v, &i)?;
    stream.require(&[&a, &b])?;
    stream.prefetch(&a, 4);
    stream.require(&[&c])?;
    assert_eq!(stream.stats().evicted, 1);
    assert!(stream.mesh(&a).is_some());
    assert!(stream.mesh(&b).is_none());
    assert!(stream.mesh(&c).is_some());
    stream.require(&[&a, &b, &c])?;
    assert_eq!(stream.stats().resident_bytes, 3 * a.bytes());
    stream.require(&[&b])?;
    assert_eq!(stream.stats().resident_bytes, 2 * a.bytes());
    assert!(stream.mesh(&b).is_some());
    Ok(())
}
