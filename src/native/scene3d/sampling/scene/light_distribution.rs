//! Persistent NEE-AT power and proxy counts in emitter ID order.
use super::super::resident;
use super::{Result, light::LightSet};
use crate::{NativeShaderBatch, NativeTexture};

pub(super) const BLOCK: usize = 1024;
pub(in crate::native::scene3d) const ADDRESS: &str =
    include_str!("../../../../shaders/sampling/scene/light_address.hlsli");
const SHARED: &str = "float4 lanes[64];";

pub(super) fn build(
    lights: &LightSet,
    old: Option<&NativeTexture>,
    dirty: &[usize],
) -> Result<NativeTexture> {
    let base = lights.table_capacity();
    let pages = base.div_ceil(BLOCK as u32);
    let distribution = if let Some(old) = old {
        old.clone()
    } else {
        resident::texture(&lights.device, [base.min(BLOCK as u32), pages + 2])?
    };
    let mut batch = NativeShaderBatch::new(&lights.device.context);
    record(lights, &mut batch, &distribution, dirty)?;
    let _job = batch.submit()?;
    Ok(distribution)
}

// An empty edit list refreshes all source pages.
pub(super) fn record(
    lights: &LightSet,
    batch: &mut NativeShaderBatch,
    distribution: &NativeTexture,
    dirty: &[usize],
) -> Result<()> {
    let base = lights.table_capacity();
    let pages = base.div_ceil(BLOCK as u32);
    let refit = !dirty.is_empty();
    let (output, count) = if refit {
        (batch.import_texture(distribution)?, dirty.len() as u32)
    } else {
        (batch.overwrite_texture(distribution)?, pages)
    };
    let mut cfg = resident::params([lights.active, base]);
    cfg[0][2] = base.min(BLOCK as u32);
    cfg[0][3] = pages;
    let mut inputs = vec!["emitters"];
    let mut args = vec![
        batch.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
        batch.import_texture(&lights.data)?,
    ];
    if refit {
        inputs.push("raw_data");
        let edits: Vec<_> = dirty.iter().map(|&i| i as u32).collect();
        args.push(batch.buffer(bytemuck::cast_slice(&edits).to_vec())?);
    }
    args.push(output);
    let header = format!(
        "#define TI_REFIT {}\n{ADDRESS}\n{}",
        u32::from(refit),
        include_str!("../../../../shaders/sampling/scene/light_power.hlsli")
    );
    let leaf = resident::build(
        [count * 8, 1],
        &inputs,
        &header,
        SHARED,
        include_str!("../../../../shaders/sampling/scene/light_build.hlsli"),
    )?;
    batch.record(&leaf, &args)?;
    for (groups, stage) in [
        (1, "TI_SUM_POWER"),
        (pages, "TI_SOURCE_TICKETS"),
        (1, "TI_SUM_TICKETS"),
    ] {
        let scan = resident::build(
            [groups * 8, 1],
            &[],
            &format!("#define {stage} 1\n{ADDRESS}"),
            SHARED,
            include_str!("../../../../shaders/sampling/scene/nee_prefix.hlsli"),
        )?;
        batch.record(&scan, &[args[0], output])?;
    }
    Ok(())
}
