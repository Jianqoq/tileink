#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::runtime::program_shader::{dxc, pipeline};
    #[test]
    fn hybrid_proposals_follow_the_pass_and_execution_mode() {
        let pooled = LightingTypes {
            proposals: Proposals::Pool,
            ray_generation: true,
            ..LightingTypes::default()
        };
        for pass in [
            Pass::GBuffer(true),
            Pass::Probe(false),
            Pass::Optics(false, OpticalPass::Continue),
        ] {
            let types = pooled.for_pass(pass);
            assert!(types.proposals == Proposals::Pool);
            assert_eq!(types.ray_generation, !matches!(pass, Pass::GBuffer(_)));
            let compute = LightingTypes {
                ray_generation: false,
                ..pooled
            }
            .for_pass(pass);
            assert!(!compute.ray_generation);
            assert!(compute.proposals == Proposals::Pool);
        }
        for pass in [Pass::Samples, Pass::Direct(true), Pass::Merge] {
            let types = pooled.for_pass(pass);
            assert!(types.proposals == Proposals::Direct);
            assert!(!types.ray_generation);
        }
        let flat = LightingTypes {
            proposals: Proposals::ConstantSky,
            ..LightingTypes::default()
        };
        assert!(flat.for_pass(Pass::Direct(false)).proposals == Proposals::ConstantSky);
        assert!(flat.for_pass(Pass::Merge).proposals == Proposals::Direct);
    }

    #[test]
    fn hybrid_volume_compiles_for_global_and_pooled_selection() {
        for software in [true, false] {
            let layout = Layout {
                meshes: 2,
                software,
                ..Layout::default()
            };
            let mut types = LightingTypes {
                scattering: true,
                enclosed: true,
                ray_generation: !software,
                ..Default::default()
            };
            if !software {
                types.proposals = Proposals::Pool;
            }
            assert!(!types.for_pass(Pass::Probe(true)).scattering);
            assert!(types.for_pass(Pass::Probe(true)).enclosed);
            assert!(types.for_pass(Pass::Probe(false)).enclosed);
            assert!(types.for_pass(Pass::GBuffer(false)).enclosed);
            assert!(
                types
                    .for_pass(Pass::Optics(true, OpticalPass::Reflect))
                    .enclosed
            );
            assert!(
                !types
                    .for_pass(Pass::Optics(true, OpticalPass::Reflect))
                    .scattering
            );
            let stage = Pass::Optics(
                true,
                if software {
                    OpticalPass::Unified
                } else {
                    OpticalPass::Continue
                },
            );
            let variant = types.for_pass(stage);
            assert!(variant.scattering);
            assert!(variant.enclosed);
            let kernel = build(stage, [24, 16], layout, None, variant).unwrap();
            check(&kernel, stage.function().1);
        }
    }

    #[test]
    fn hybrid_pooled_mirror_fits_full_texture_tables() {
        let stage = Pass::Probe(true);
        for software in [false, true] {
            let layout = Layout {
                meshes: 2,
                software,
                opacity: true,
                masks: 1,
                pages: 13,
                ..Layout::default()
            };
            let types = LightingTypes {
                proposals: Proposals::Pool,
                ray_generation: !software,
                ..LightingTypes::default()
            }
            .for_pass(stage);
            let kernel = build(stage, [24, 16], layout, None, types).unwrap();
            check(&kernel, stage.function().1);
        }
    }

    #[test]
    fn hybrid_native_stages_compile_without_a_gpu() {
        for scene in [
            Layout {
                meshes: 4,
                ..Layout::default()
            },
            Layout {
                meshes: 1,
                software: true,
                ..Layout::default()
            },
            Layout {
                meshes: 1,
                software: true,
                pages: 1,
                masks: 1,
                opacity: true,
                transport_masks: true,
                ..Layout::default()
            },
            Layout {
                meshes: 8,
                pages: 1,
                masks: 1,
                opacity: true,
                transport_masks: true,
                ..Layout::default()
            },
        ] {
            let mut camera = super::super::super::QueryKernel::new(
                super::super::super::QueryKind::Primary(super::super::super::PrimaryLayout::Full),
            );
            for raster in [false, true] {
                let kernel = camera.with_layout(scene, [17, 13], raster).unwrap();
                check(kernel, if raster { "raster" } else { "camera" });
            }
            if !scene.software && scene.opacity {
                let types = LightingTypes {
                    proposals: Proposals::Pool,
                    surface: Surface::CoreRepeat,
                    cutouts: Cutouts::IndexedBlock,
                    basic_vertices: true,
                    ray_generation: true,
                    ..Default::default()
                };
                // Only the independent queue consumers can run in RayGen.
                assert!(!types.for_pass(Pass::GBuffer(true)).ray_generation);
                for stage in [
                    Pass::Probe(false),
                    Pass::Probe(true),
                    Pass::Optics(true, OpticalPass::Reflect),
                    Pass::Optics(true, OpticalPass::Continue),
                ] {
                    let variant = types.for_pass(stage);
                    assert!(variant.ray_generation);
                    let kernel = build(stage, [24, 16], scene, None, variant).unwrap();
                    check(&kernel, stage.function().1);
                }
                let stage = Pass::GBuffer(true);
                let kernel = build(stage, [256, 256], scene, None, types.for_pass(stage)).unwrap();
                check(&kernel, "initial samples");
                let stage = Pass::Samples;
                let kernel = build(stage, [256, 256], scene, None, types.for_pass(stage)).unwrap();
                check(&kernel, "prepare samples");
            }
            for stage in [
                Pass::GBuffer(false),
                Pass::GBuffer(true),
                Pass::Direct(false),
                Pass::Direct(true),
                Pass::Ambient(false, false),
                Pass::Ambient(true, false),
                Pass::Ambient(false, true),
                Pass::Ambient(true, true),
                Pass::Probe(false),
                Pass::Probe(true),
                Pass::Merge,
                Pass::DiffuseSignal,
                Pass::Base {
                    diffuse: true,
                    indirect: true,
                },
                Pass::Base {
                    diffuse: true,
                    indirect: false,
                },
                Pass::Base {
                    diffuse: false,
                    indirect: true,
                },
                Pass::Base {
                    diffuse: false,
                    indirect: false,
                },
                Pass::Optics(false, OpticalPass::Unified),
                Pass::Optics(true, OpticalPass::Unified),
                Pass::Resolve(false),
                Pass::Resolve(true),
                Pass::Compose(false),
                Pass::Compose(true),
                Pass::Temporal,
                Pass::Guides(false),
                Pass::Guides(true),
                Pass::Reconstructed,
            ] {
                let kernel = build(stage, [17, 13], scene, None, LightingTypes::default()).unwrap();
                check(&kernel, stage.function().1);
            }
        }
    }

    fn check(kernel: &ShaderPipeline, stage: &str) {
        let mut batch = crate::native::runtime::compute::ComputeBatch::new();
        pipeline::prewarm(&mut batch, kernel, false);
        let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
            &kernel.passes()[0].kernel.code
        else {
            unreachable!()
        };
        let source = native.get().unwrap();
        for target in ["dxil", "spirv"] {
            dxc::compile_batch(&[source], target)
                .unwrap_or_else(|e| panic!("{stage:?} on {target}: {e}"));
        }
    }
}
