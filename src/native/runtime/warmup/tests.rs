use super::*;
use crate::{ShaderBinding, ShaderBindingKind as Kind, ShaderKernel, ShaderSources};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn draw_kernel() -> Result<ShaderKernel> {
    Ok(ShaderKernel::new(
        ShaderSources {
            metal: None,
            hlsl: Some("// test".into()),
        },
        "draw",
        [1; 3],
        vec![ShaderBinding {
            name: "result".into(),
            slot: 0,
            kind: Kind::ReadWriteBuffer,
        }],
    )?)
}

fn plan() -> Result<(ComputeBatch, Manifest)> {
    let k = draw_kernel()?;
    let mut batch = ComputeBatch::new();
    for _ in 0..2 {
        super::super::program_shader::pipeline::preload(&mut batch, &k, true);
    }
    let mut record = Capture::default();
    record.observe(&batch);
    let bytes = record.encode("test")?;
    assert!(Manifest::read(&bytes, "other").is_err());
    let plan = Manifest::read(&bytes, "test")?;
    assert_eq!(plan.kernels.len(), 1);
    assert!(!batch.preloads[0].key().starts_with("ptlas/"));
    Ok((batch, plan))
}

#[test]
fn manifest_is_deduplicated_and_rechecks_source_identity() -> Result<()> {
    let (batch, mut manifest) = plan()?;
    let replay = Manifest::batch(manifest.clone().kernels)?;
    assert_eq!(batch.preloads[0].key(), replay.preloads[0].key());
    manifest
        .kernels
        .values_mut()
        .next()
        .ok_or("missing payload")?
        .sources
        .hlsl = Some("// changed".into());
    assert!(Manifest::batch(manifest.kernels).is_err());
    Ok(())
}

#[cfg(feature = "vulkan")]
#[test]
fn shader_object_survives_manifest_round_trip() -> Result<()> {
    use crate::shared::shader::ShaderKernelCode;
    let mut kernel = draw_kernel()?;
    let ShaderKernelCode::Source { execution, .. } = &mut kernel.code else {
        unreachable!()
    };
    *execution = program_shader::KernelExecution::ShaderObject;
    let mut batch = ComputeBatch::new();
    pipeline::preload(&mut batch, &kernel, false);
    let mut capture = Capture::default();
    capture.observe(&batch);
    let manifest = Manifest::read(&capture.encode("Vulkan")?, "Vulkan")?;
    let replay = Manifest::batch(manifest.kernels)?;
    assert_eq!(batch.preloads[0].key(), replay.preloads[0].key());
    assert!(
        replay.preloads[0]
            .native_source
            .as_ref()
            .is_some_and(|s| s.execution == program_shader::KernelExecution::ShaderObject)
    );
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn ray_generation_warmup_requires_a_matching_device_and_layout() -> Result<()> {
    use crate::shared::shader::ShaderKernelCode;
    let mut kernel = ShaderKernel::new(
        ShaderSources {
            metal: None,
            hlsl: Some("// test".into()),
        },
        "launch",
        [8, 8, 1],
        vec![
            ShaderBinding {
                name: "scene".into(),
                slot: 0,
                kind: Kind::Acceleration,
            },
            ShaderBinding {
                name: "output".into(),
                slot: 1,
                kind: Kind::ReadWriteBuffer,
            },
        ],
    )?;
    let ShaderKernelCode::Source { execution, .. } = &mut kernel.code else {
        unreachable!()
    };
    *execution = program_shader::KernelExecution::RayGeneration;
    let mut batch = ComputeBatch::new();
    pipeline::preload(&mut batch, &kernel, false);
    let mut capture = Capture::default();
    capture.observe(&batch);
    let mut plan = Manifest::read(&capture.encode("Vulkan")?, "Vulkan")?;
    plan.check_ray_generation(true, false, false)?;
    assert!(plan.check_ray_generation(false, false, false).is_err());
    let replay = Manifest::batch(plan.kernels.clone())?;
    assert_eq!(batch.preloads[0].key(), replay.preloads[0].key());
    #[cfg(feature = "dx12")]
    {
        let mut masked = plan.clone();
        let (key, pipeline) = masked.kernels.pop_first().unwrap();
        let masked_key = format!("omm/{key}");
        masked.kernels.insert(masked_key.clone(), pipeline);
        assert!(masked.check_ray_generation(true, false, false).is_err());
        masked.check_ray_generation(true, true, false)?;
        let replay = Manifest::batch(masked.kernels)?;
        assert_eq!(replay.preloads[0].key(), masked_key);
        assert!(replay.preloads[0].omm_key.is_some());
    }
    // A changed execution flag under the old key must still be rejected.
    let mut stale = plan.clone();
    stale.kernels.values_mut().next().unwrap().reorderable = true;
    assert!(Manifest::batch(stale.kernels).is_err());
    let ShaderKernelCode::Source {
        execution, native, ..
    } = &mut kernel.code
    else {
        unreachable!()
    };
    *native = std::rc::Rc::default();
    *execution = program_shader::KernelExecution::ReorderableRayGeneration;
    let mut reorder_batch = ComputeBatch::new();
    pipeline::preload(&mut reorder_batch, &kernel, false);
    let mut capture = Capture::default();
    capture.observe(&reorder_batch);
    let restored = Manifest::read(&capture.encode("Dx12")?, "Dx12")?;
    assert!(restored.check_ray_generation(true, false, false).is_err());
    restored.check_ray_generation(true, false, true)?;
    let replay = Manifest::batch(restored.kernels)?;
    assert_eq!(replay.preloads[0].key(), reorder_batch.preloads[0].key());
    assert_ne!(replay.preloads[0].key(), batch.preloads[0].key());
    let entry = plan.kernels.values_mut().next().unwrap();
    entry.shader_object = true;
    assert!(plan.check_ray_generation(true, false, false).is_err());
    assert!(Manifest::batch(plan.kernels).is_err());
    Ok(())
}

#[test]
fn only_matching_work_joins_and_installs_once() -> Result<()> {
    let (batch, manifest) = plan()?;
    let mut cache = Cache::new();
    let mut pending = Warmup::default();
    let build = |batch: &ComputeBatch, cache: &mut Cache<u32>| {
        cache.insert(batch.preloads[0].key().to_owned(), 7);
        Ok(())
    };
    assert_eq!(pending.start(manifest.clone(), &cache, build)?, 1);
    assert!(pending.start(manifest.clone(), &cache, build).is_err());
    pending.before(&ComputeBatch::new(), &mut cache)?;
    assert!(cache.is_empty());
    pending.before(&batch, &mut cache)?;
    assert_eq!(cache[batch.preloads[0].key()], 7);
    assert_eq!(pending.finish(&mut cache)?, 0);
    assert_eq!(pending.start(manifest, &cache, build)?, 0);
    // Loading other passes in an idle scene must not purge the warm set
    // before a less frequent shader is first used.
    for i in 0..128 {
        cache.insert(format!("program:unused{i}"), 0);
    }
    ComputeBatch::new().trim_pipelines(&mut cache, pending.reserved());
    assert_eq!(cache.len(), 1);
    assert_eq!(cache[batch.preloads[0].key()], 7);
    Ok(())
}

#[test]
fn failed_compilation_installs_nothing_and_drop_joins_before_device_release() -> Result<()> {
    let (_, manifest) = plan()?;
    let mut pending = Warmup::default();
    let mut cache = Cache::new();
    pending.start(manifest.clone(), &cache, |_, out| {
        out.insert("partial".into(), 1);
        Err("test failure".into())
    })?;
    assert!(pending.finish(&mut cache).is_err());
    assert!(cache.is_empty());
    let finished = Arc::new(AtomicBool::new(false));
    let written = Arc::clone(&finished);
    pending.start(manifest, &cache, move |_, _| {
        written.store(true, Ordering::Release);
        Ok(())
    })?;
    drop(pending);
    assert!(finished.load(Ordering::Acquire));
    Ok(())
}

#[test]
fn cached_layouts_cannot_bypass_manifest_checks() -> Result<()> {
    let (batch, mut plan) = plan()?;
    let key = batch.preloads[0].key().to_owned();
    let cache = Cache::from([(key.clone(), 1u32)]);
    let mut job = Warmup::default();
    let mut bad = plan.kernels[&key].clone();
    bad.sources.hlsl = Some("// replaced".into());
    plan.kernels.insert(key, bad.clone());
    for mixed in [false, true] {
        if mixed {
            plan.kernels.insert("unexpected".into(), bad.clone());
        }
        assert!(job.start(plan.clone(), &cache, |_, _| Ok(())).is_err());
    }
    Ok(())
}

#[test]
fn failed_replacement_keeps_the_last_ready_set() -> Result<()> {
    let (_, next) = plan()?;
    let mut cache = Cache::from([("resident".to_owned(), 1u32)]);
    let mut job = Warmup::default();
    job.keys.insert("resident".into());
    job.start(next, &cache, |_, _| Err("compile failure".into()))?;
    assert!(job.reserved().contains("resident"));
    assert!(job.finish(&mut cache).is_err());
    assert_eq!(job.reserved(), &BTreeSet::from(["resident".into()]));
    Ok(())
}

fn pair() -> Result<(ComputeBatch, Manifest)> {
    let (first, mut plan) = plan()?;
    let k = ShaderKernel::new(
        ShaderSources {
            metal: None,
            hlsl: Some("// other".into()),
        },
        "slow",
        [1; 3],
        vec![ShaderBinding {
            name: "result".into(),
            slot: 0,
            kind: Kind::ReadWriteBuffer,
        }],
    )?;
    let mut second = ComputeBatch::new();
    super::super::program_shader::pipeline::preload(&mut second, &k, false);
    let mut capture = Capture::default();
    capture.observe(&second);
    plan.kernels
        .extend(Manifest::read(&capture.encode("test")?, "test")?.kernels);
    plan.serial = true;
    plan.first = vec!["draw".into()];
    Ok((first, plan))
}

#[test]
fn priority_and_demand_do_not_wait_for_unrelated_work() -> Result<()> {
    use std::sync::{Mutex, mpsc::channel};
    let (first, plan) = pair()?;
    let mut job = Warmup::default();
    let mut cache = Cache::new();
    let (release, gate) = channel();
    let gate = Mutex::new(gate);
    let (started, events) = channel();
    job.start(plan, &cache, move |b, out| {
        let pass = &b.preloads[0];
        let slow = pass.artifact().entry == "slow";
        started.send(slow)?;
        if slow {
            gate.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv_timeout(std::time::Duration::from_secs(5))?;
        }
        out.insert(pass.key().into(), 1u32);
        Ok(())
    })?;
    assert!(!events.recv()?);
    assert!(events.recv()?);
    job.before(&first, &mut cache)?;
    assert_eq!(cache.len(), 1);
    assert_eq!(
        job.progress(),
        Some(PipelineWarmupProgress {
            total: 2,
            ready: 1,
            installed: 1,
            failed: 0
        })
    );
    release.send(())?;
    assert_eq!(job.finish(&mut cache)?, 1);
    assert_eq!(cache.len(), 2);
    assert!(job.progress().is_none());
    Ok(())
}

#[test]
fn later_failure_does_not_remove_an_in_use_pipeline() -> Result<()> {
    let (first, plan) = pair()?;
    let mut job = Warmup::default();
    let mut cache = Cache::new();
    job.start(plan, &cache, |b, out| {
        if b.preloads[0].artifact().entry == "slow" {
            return Err("broken shader".into());
        }
        out.insert(b.preloads[0].key().into(), 1u32);
        Ok(())
    })?;
    job.before(&first, &mut cache)?;
    assert!(job.finish(&mut cache).is_err());
    assert!(cache.contains_key(first.preloads[0].key()));
    Ok(())
}

#[cfg(feature = "vulkan")]
#[test]
fn failed_partition_layout_does_not_poison_a_requested_standard_layout() -> Result<()> {
    let shader = ShaderKernel::new(
        ShaderSources {
            metal: None,
            hlsl: Some("// shared module".into()),
        },
        "trace",
        [1; 3],
        vec![
            ShaderBinding {
                name: "scene".into(),
                slot: 0,
                kind: Kind::Acceleration,
            },
            ShaderBinding {
                name: "result".into(),
                slot: 1,
                kind: Kind::ReadWriteBuffer,
            },
        ],
    )?;
    let mut request = ComputeBatch::new();
    super::super::program_shader::pipeline::preload(&mut request, &shader, false);
    let mut both = ComputeBatch::new();
    for p in [true, false] {
        super::super::program_shader::pipeline::preload(&mut both, &shader, p);
    }
    let mut record = Capture::default();
    record.observe(&both);
    let plan = Manifest::read(&record.encode("test")?, "test")?;
    assert_eq!(plan.kernels.len(), 2);
    let mut job = Warmup::default();
    let mut cache = Cache::new();
    job.start(plan, &cache, |batch, out| {
        for p in &batch.preloads {
            if p.key().starts_with("ptlas/") {
                return Err("partition pipeline failed".into());
            }
            out.insert(p.key().to_owned(), 1);
        }
        Ok(())
    })?;
    job.before(&request, &mut cache)?;
    assert_eq!(cache.len(), 1);
    assert!(job.finish(&mut cache).is_err());
    assert_eq!(cache.len(), 1);
    Ok(())
}
