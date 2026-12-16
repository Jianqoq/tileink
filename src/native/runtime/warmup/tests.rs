use super::*;
use crate::{ShaderBinding, ShaderBindingKind as Kind, ShaderKernel, ShaderSources};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn plan() -> Result<(ComputeBatch, Manifest)> {
    let k = ShaderKernel::new(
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
    )?;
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
    let replay = manifest.clone().batch()?;
    assert_eq!(batch.preloads[0].key(), replay.preloads[0].key());
    manifest
        .kernels
        .values_mut()
        .next()
        .ok_or("missing payload")?
        .sources
        .hlsl = Some("// changed".into());
    assert!(manifest.batch().is_err());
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
    ComputeBatch::new().trim_pipelines(&mut cache, 0, pending.reserved());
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
