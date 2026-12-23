//! Low-frequency radiance constraints for native ray reconstruction.
//! Both intermediates live for one invocation and are fully overwritten.
use super::{
    B, F, R, Result, ShaderBinding, ShaderDispatch, ShaderKernel, ShaderPass, ShaderResource,
    ShaderSources, invalid,
};
use crate::ShaderExtent;

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
mod tests;

// Each 8x8 group reduces 4x4 samples per lane. A single 1 SPP pixel
// is too noisy to provide an independent estimate of reconstruction bias.
pub(super) const CELL: u32 = 32;

pub(super) fn measure(
    size: [u32; 2],
    resources: &mut Vec<ShaderResource>,
    passes: &mut Vec<ShaderPass>,
) -> Result<usize> {
    // The first two indices refer to the existing compose resources.
    let (guide, estimate) = (2, 3);
    let samples = resources.len();
    let specular = samples + 1;
    for index in [samples, specular] {
        resources.push(ShaderResource::External {
            index,
            kind: R::Texture(F::Rgba16Float),
        });
    }
    let grid = size.map(|s| s.div_ceil(CELL));
    let mut add_pass =
        |entry: &str, inputs: &[(&str, usize)], output: &str, format, groups: [u32; 2]| {
            let dest = resources.len();
            resources.push(ShaderResource::Texture {
                extent: ShaderExtent::Fixed(grid),
                format,
            });
            let mut bindings = Vec::new();
            let mut slots = Vec::new();
            for (i, &(name, resource)) in inputs.iter().chain([&(output, dest)]).enumerate() {
                slots.push((i as u32, resource));
                bindings.push(ShaderBinding {
                    slot: i as u32,
                    name: name.into(),
                    kind: if resource == dest {
                        B::WriteTexture(format)
                    } else {
                        B::Texture
                    },
                });
            }
            let source = format!(
                "#define RR_CELL {CELL}\n#define MEASURE {}\n{}",
                u8::from(entry == "measure"),
                include_str!("../../../../../shaders/sampling/scene/filter_radiance.hlsl")
            );
            let kernel = ShaderKernel::new(
                ShaderSources {
                    hlsl: Some(source),
                    metal: None,
                },
                entry,
                [8, 8, 1],
                bindings,
            )
            .map_err(|e| invalid(&e.to_string()))?;
            passes.push(ShaderPass {
                kernel,
                bindings: slots,
                dispatch: ShaderDispatch::Groups([groups[0], groups[1], 1]),
            });
            Ok(dest)
        };
    let stats = add_pass(
        "measure",
        &[
            ("samples", samples),
            ("guide", guide),
            ("estimate", estimate),
            ("specular", specular),
        ],
        "stats",
        F::Rgba32Float,
        grid,
    )?;
    add_pass(
        "fit",
        &[("stats", stats)],
        "residual",
        F::R32Float,
        grid.map(|s| s.div_ceil(8)),
    )
}
