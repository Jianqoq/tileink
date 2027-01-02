//! Atomic `NEE-AT` passes for the light proposal banks.
use crate::scene3d::{
    passes::{Result, invalid},
    sampling::{gpu, scene::light_distribution},
};
use crate::{ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources};

pub(in crate::native::scene3d) fn kernel(
    size: [u32; 2],
    entry: &'static str,
) -> Result<ShaderPipeline> {
    feedback_kernel(size, entry, false, false)
}

pub(in crate::native::scene3d) const VOTE_STRIPES: u32 = 32;

pub(in crate::native::scene3d) const fn striped_votes([w, h]: [u32; 2], lights: u32) -> bool {
    // Each light and the total get a row of 32 counters. The neighborhood
    // dispatch clears them using its first 16 columns on that row.
    lights <= 128 && w >= VOTE_STRIPES && h.div_ceil(2) > lights
}

pub(in crate::native::scene3d) fn counts_kernel(
    size: [u32; 2],
    lights: u32,
) -> Result<ShaderPipeline> {
    feedback_kernel(
        [1024, lights.div_ceil(1024)],
        "nee_counts",
        false,
        striped_votes(size, lights),
    )
}

pub(in crate::native::scene3d) fn neighborhood_kernel(
    size: [u32; 2],
    lights: u32,
) -> Result<ShaderPipeline> {
    feedback_kernel(
        size.map(|d| d.div_ceil(2)),
        "nee_neighborhood",
        false,
        striped_votes(size, lights),
    )
}

pub(in crate::native::scene3d) fn reduce_kernel(
    size: [u32; 2],
    lights: u32,
) -> Result<ShaderPipeline> {
    feedback_kernel(
        size.map(|d| d + 7),
        "nee_reduce",
        lights <= 128,
        striped_votes(size, lights),
    )
}

fn feedback_kernel(
    size: [u32; 2],
    entry: &'static str,
    indexed_tile_mass: bool,
    striped_votes: bool,
) -> Result<ShaderPipeline> {
    let mut kinds = vec![R::Buffer, R::Buffer];
    let mut bindings = vec![
        (0, "limits", B::Uniform(48)),
        (1, "records", B::ReadWriteBuffer),
    ];
    if entry == "nee_remap" {
        kinds.extend([R::Buffer, R::Buffer]);
        bindings.extend([(2, "history", B::ReadBuffer), (3, "mapping", B::ReadBuffer)]);
    }
    if entry == "nee_counts" {
        kinds.extend([
            R::Buffer,
            R::Texture(crate::ShaderTextureFormat::Rgba32Float),
            R::Texture(crate::ShaderTextureFormat::Rgba32Float),
        ]);
        bindings.extend([
            (2, "history", B::ReadBuffer),
            (3, "distribution", B::Texture),
            (4, "sources", B::Texture),
        ]);
    }
    let body = if entry == "nee_remap" {
        include_str!("../../../../shaders/sampling/scene/nee_remap.hlsli")
    } else if matches!(entry, "nee_neighborhood" | "nee_reduce") {
        include_str!("../../../../shaders/sampling/scene/nee_reduce.hlsli")
    } else {
        include_str!("../../../../shaders/sampling/scene/nee_build.hlsli")
    };
    let address = light_distribution::ADDRESS;
    let layout = include_str!("../../../../shaders/sampling/scene/nee_layout.hlsli");
    let src = format!(
        "
cbuffer limits:register(b0) {{
    uint2 extent; uint lights; uint frame;
    uint base; uint continuous; float pixel; uint perspective;
    float4 eye;
}};
#define AT_SIZE extent
#define AT_LIGHTS lights
#define TI_AT_INDEXED_REDUCTION {}
#define TI_AT_STRIPED_VOTES {}
#define TI_AT_VOTE_STRIPES {VOTE_STRIPES}u
{layout}
{address}
{body}
",
        u32::from(indexed_tile_mass),
        u32::from(striped_votes)
    );
    gpu::program(
        ShaderSources {
            hlsl: Some(src),
            metal: None,
        },
        entry,
        size,
        &kinds,
        bindings,
    )
    .map_err(|e| invalid(&e.to_string()))
}
