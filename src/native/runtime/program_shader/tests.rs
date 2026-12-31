use super::*;
use crate::{ShaderInput, ShaderProgram, ShaderSources};

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn native_structured_uav_validates_the_record_stride() {
    use crate::{ShaderBinding, ShaderBindingKind, ShaderKernel};
    let hlsl = "
        struct Record { float3 position; uint normal; uint data; float weight; uint radiance; uint unused; };
        RWStructuredBuffer<Record> records : register(u4);
        [numthreads(1,1,1)] void edit(uint3 id : SV_DispatchThreadID) {
            Record value = records[id.x];
            value.weight += value.position.x;
            records[id.x] = value;
        }
    ";
    let make = |stride| {
        let kernel = ShaderKernel::new(
            ShaderSources {
                hlsl: Some(hlsl.into()),
                metal: None,
            },
            "edit",
            [1; 3],
            vec![ShaderBinding {
                name: "records".into(),
                slot: 4,
                kind: ShaderBindingKind::ReadWriteStructuredBuffer(stride),
            }],
        )
        .unwrap();
        pipeline::source(&kernel)
    };
    let correct = make(32);
    let wrong = make(28);
    for target in ["dxil", "spirv"] {
        dxc::compile_batch(&[&correct], target).unwrap();
        assert!(dxc::compile_batch(&[&wrong], target).is_err());
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
#[ignore = "requires TILEINK_NATIVE_GPU and a local RTXDI SDK"]
fn official_restir_gi_resamples_structured_history() -> Result<()> {
    use crate::{
        ShaderBinding, ShaderBindingKind, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
        ShaderResource, ShaderResourceKind, native::runtime::compute::ComputeBatch,
    };
    let context = crate::native::runtime::gpu_support::context()?;
    let sources = ShaderSources {
        hlsl: Some(include_str!("../tests/shaders/restir_gi_interop.hlsl").into()),
        metal: None,
    };
    let pass = |entry| -> Result<ShaderPass> {
        let kernel = ShaderKernel::new(
            sources.clone(),
            entry,
            [1; 3],
            vec![ShaderBinding {
                name: "gi_records".into(),
                slot: 4,
                kind: ShaderBindingKind::ReadWriteStructuredBuffer(32),
            }],
        )?;
        Ok(ShaderPass {
            kernel,
            bindings: vec![(4, 0)],
            dispatch: ShaderDispatch::Groups([1; 3]),
        })
    };
    let pipeline = ShaderPipeline::new(
        vec![ShaderResource::External {
            index: 0,
            kind: ShaderResourceKind::Buffer,
        }],
        vec![pass("write_candidate")?, pass("reuse_candidate")?],
    )?;
    let mut batch = ComputeBatch::new();
    let history = batch.buffer(vec![0; 2 * 256 * 32])?;
    pipeline::record_bindings(&mut batch, &pipeline, &[history])?;
    batch.readback(history)?;
    let receipt = context
        .adapter
        .submit_compute(&batch)
        .map_err(|err| format!("{err:?}"))?;
    let data = receipt.readback()?;
    let word = |i: usize| u32::from_le_bytes(data[0][i..i + 4].try_into().unwrap());
    let curr = 256 * 32;
    assert_eq!(word(12) & 255, 1);
    assert_eq!(word(curr + 12) & 255, 2);
    assert_eq!(word(curr + 8), 2.0_f32.to_bits());
    assert!((f32::from_bits(word(curr + 20)) - 4.).abs() < 0.01);
    context.check_validation()?;
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn shader_objects_and_pipelines_have_distinct_native_cache_entries() {
    use crate::shared::shader::ShaderKernelCode;
    let make = || {
        ShaderProgram::new(
            ShaderSources {
                metal: None,
                hlsl: Some("[numthreads(8,8,1)] void sample_main() {}".into()),
            },
            "sample_main",
            ShaderInput::None,
            1,
        )
        .unwrap()
    };
    let regular = make();
    let mut standalone = make();
    let ShaderKernelCode::Source { execution, .. } = &mut standalone.kernel.code else {
        unreachable!()
    };
    *execution = super::KernelExecution::ShaderObject;
    let a = pipeline::source(&regular.kernel);
    let b = pipeline::source(&standalone.kernel);
    assert_eq!(a.execution, super::KernelExecution::Compute);
    assert_eq!(b.execution, super::KernelExecution::ShaderObject);
    assert_eq!(a.text(false).unwrap(), b.text(false).unwrap());
    assert_ne!(a.key, b.key);
    let mut rays = make();
    let ShaderKernelCode::Source { execution, .. } = &mut rays.kernel.code else {
        unreachable!()
    };
    *execution = super::KernelExecution::RayGeneration;
    let c = pipeline::source(&rays.kernel);
    assert_eq!(a.text(false).unwrap(), c.text(false).unwrap());
    assert_ne!(c.key, a.key);
    assert_ne!(c.key, b.key);
    // A compute ABI with no scene acceleration binding cannot be relabelled.
    assert!(dxc::flags(&c, "spirv").is_err());
    assert!(dxc::flags(&c, "dxil").is_err());
    let mut tagged = preload("ray_launch");
    let source = std::rc::Rc::get_mut(tagged.native_source.as_mut().unwrap()).unwrap();
    source.workgroup = [8, 8, 1];
    source.interface_bindings = [crate::ShaderBinding {
        name: "scene".into(),
        kind: crate::ShaderBindingKind::Acceleration,
        slot: 0,
    }]
    .into();
    for target in ["dxil", "spirv"] {
        source.execution = super::KernelExecution::Compute;
        assert_eq!(dxc::flags(source, target).unwrap()[1], "cs_6_5");
        source.execution = super::KernelExecution::RayGeneration;
        let flags = dxc::flags(source, target).unwrap();
        assert_eq!(flags[1], "lib_6_5");
        assert!(!flags.iter().any(|s| s == "-E"));
        assert!(flags.iter().any(|s| s == "-Gis"));
        assert_eq!(
            flags
                .iter()
                .any(|s| s == "-fspv-extension=SPV_KHR_ray_tracing"),
            target == "spirv"
        );
        source.execution = super::KernelExecution::ReorderableRayGeneration;
        assert_eq!(dxc::flags(source, target).is_ok(), target == "dxil");
    }
}
#[test]
fn pipeline_cache_population_does_not_change_execution_plan_fingerprint() {
    use crate::{ShaderBinding, ShaderBindingKind, ShaderKernel, ShaderTextureFormat};
    let kernel = ShaderKernel::new(
        ShaderSources {
            metal: Some("kernel void copy() {}".into()),
            hlsl: None,
        },
        "copy",
        [8, 8, 1],
        vec![ShaderBinding {
            name: "output".into(),
            slot: 3,
            kind: ShaderBindingKind::WriteTexture(ShaderTextureFormat::Rgba8Unorm),
        }],
    )
    .unwrap();
    let before = format!("{kernel:?}");
    let a = pipeline::source(&kernel);
    let b = pipeline::source(&kernel);
    assert!(std::rc::Rc::ptr_eq(&a, &b));
    assert_eq!(before, format!("{kernel:?}"));
}
#[test]
fn shader_compilation_receives_exact_user_source_and_cache_excludes_instance_data() {
    let text = "// verbatim source\n#include <metal_stdlib>\nkernel void example() {}\n";
    let program = ShaderProgram::new(
        ShaderSources {
            metal: Some(text.into()),
            hlsl: None,
        },
        "example",
        ShaderInput::None,
        1,
    )
    .unwrap();
    let first = program.brush([1]).unwrap();
    let second = first.with_uniforms([u32::MAX]).unwrap();
    let a = pipeline::source(&first.0.program.kernel);
    let b = pipeline::source(&second.0.program.kernel);
    assert_eq!(a.text(true).unwrap().as_bytes(), text.as_bytes());
    assert_eq!(a.key, b.key);
    assert_eq!(&*a.entry, "example");
    assert!(a.text(false).is_err());
    let changed = ShaderProgram::new(
        ShaderSources {
            metal: Some(format!("{text}\n")),
            hlsl: None,
        },
        "example",
        ShaderInput::None,
        1,
    )
    .unwrap();
    assert_ne!(a.key, pipeline::source(&changed.kernel).key);
}

#[test]
fn source_cache_keys_distinguish_standard_config_from_raw_constant_blocks() {
    use crate::{ShaderBinding, ShaderBindingKind as K, ShaderKernel, ShaderTextureFormat};
    let make = |kind| {
        ShaderKernel::new(
            ShaderSources {
                metal: Some("source".into()),
                hlsl: None,
            },
            "main",
            [8, 8, 1],
            vec![
                ShaderBinding {
                    name: "config".into(),
                    slot: 0,
                    kind,
                },
                ShaderBinding {
                    name: "output".into(),
                    slot: 3,
                    kind: K::WriteTexture(ShaderTextureFormat::Rgba8Unorm),
                },
            ],
        )
        .unwrap()
    };
    assert_ne!(
        pipeline::source(&make(K::Config)).key,
        pipeline::source(&make(K::Uniform(112))).key
    );
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn preload(entry: &str) -> super::super::compute::Pass {
    // Missing HLSL ensures that a cached module can never be silently recompiled.
    let source = Rc::new(NativeSource {
        key: format!("program:{entry}"),
        execution: Default::default(),
        entry: entry.into(),
        bindings: vec![],
        workgroup: [8, 8, 1],
        #[cfg(feature = "metal")]
        config: false,
        interface_bindings: Rc::from([]),
        hlsl: None,
        metal: None,
    });
    super::super::compute::Pass {
        #[cfg(feature = "dx12")]
        omm_key: None,
        #[cfg(feature = "vulkan")]
        partition_key: None,
        initialization: None,
        dispatch_args: None,
        native_source: Some(source),
        bindings: vec![],
        shader: &layout::SOURCE,
        grid: [0; 3],
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn missing_pipeline_plan_reuses_modules_across_layouts_and_preloads() -> Result<()> {
    use super::super::compute::ComputeBatch;
    use std::{cell::Cell, collections::BTreeMap, sync::Arc};

    let mut batch = ComputeBatch::new();
    batch.preloads.extend([preload("ray"), preload("ray")]);
    #[cfg(feature = "vulkan")]
    batch.preloads.push(super::super::compute::Pass {
        partition_key: Some("ptlas/program:ray".into()),
        ..preload("ray")
    });
    let cached = Arc::new(dxc::Compiled {
        bytes: vec![1, 2, 3],
        key: "module".into(),
    });
    let calls = Cell::new(0);
    let installed = BTreeMap::<String, Arc<dxc::Compiled>>::new();
    let pending = batch.prepare_pipelines(&installed, "spirv", |_| {
        calls.set(calls.get() + 1);
        Some(Arc::clone(&cached))
    })?;
    assert_eq!(calls.get(), 1);
    assert_eq!(pending.len(), 1 + usize::from(cfg!(feature = "vulkan")));
    let mut installed = BTreeMap::new();
    for state in pending {
        let artifact = state.artifact();
        assert_eq!(artifact.bytes, cached.bytes);
        assert_eq!(artifact.cache_key, cached.key);
        installed.insert(
            state.key.to_owned(),
            state.code.ok_or("missing cached shader")?,
        );
    }
    assert!(
        batch
            .prepare_pipelines(&installed, "spirv", |_| unreachable!())?
            .is_empty()
    );
    assert!(batch.commands().is_empty());
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn failed_native_batch_retains_only_previously_published_pipelines() -> Result<()> {
    use super::super::compute::{ComputeBatch, Prepared};
    use std::collections::BTreeMap;
    let mut batch = ComputeBatch::new();
    batch.preloads.extend(["one", "two", "three"].map(preload));
    let mut cache = BTreeMap::from([(String::from("existing"), 7)]);
    let pending = batch.prepare_pipelines(&cache, "dxil", |_| {
        Some(std::sync::Arc::new(dxc::Compiled {
            key: "module".into(),
            bytes: vec![0],
        }))
    })?;
    assert_eq!(pending.len(), 3);
    for parallel in [true, false] {
        let error = Prepared::install(&pending, &mut cache, parallel, |job| {
            match job.artifact().entry {
                "one" => Ok(1),
                name => Err(name.to_owned().into()),
            }
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "two");
        assert_eq!(cache, BTreeMap::from([(String::from("existing"), 7)]));
    }
    Prepared::install(&pending, &mut cache, true, |job| {
        Ok(job.artifact().entry.len())
    })?;
    assert_eq!(cache["program:three"], 5);
    assert_eq!(cache.len(), 4);
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn pipeline_eviction_counts_partitioned_programs_and_keeps_active_layouts() {
    use super::super::compute::ComputeBatch;
    use std::collections::BTreeMap;
    let mut batch = ComputeBatch::new();
    batch.preloads.push(preload("live"));
    let mut installed = BTreeMap::from([("program:live".into(), 1), ("filter_builtin".into(), 2)]);
    for i in 0..128 {
        installed.insert(format!("ptlas/program:{i}"), 3);
    }
    batch.trim_pipelines(&mut installed, &std::collections::BTreeSet::new());
    assert_eq!(installed.len(), 2);
    assert_eq!(installed["program:live"], 1);
    assert_eq!(installed["filter_builtin"], 2);
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn continuous_submissions_can_evict_without_releasing_recorded_layouts() {
    use super::super::compute::ComputeBatch;
    use std::sync::Arc;
    let mut installed: std::collections::BTreeMap<_, _> = (0..128)
        .map(|i| (format!("program:{i}"), Arc::new(i)))
        .collect();
    let mut frame = Vec::new();
    let retained = super::super::compute::retain_pipeline(&mut frame, &installed, "program:1");
    let handle = Arc::downgrade(retained);
    ComputeBatch::new().trim_pipelines(&mut installed, &std::collections::BTreeSet::new());
    assert!(installed.is_empty());
    assert!(handle.upgrade().is_some());
    drop(frame);
    assert!(handle.upgrade().is_none());
}
