//! Page-local Morton trees form the lower levels of a single heap. Separate
//! dispatches give an inter-group barrier before reducing the page roots.
//! With fixed capacity, only pages whose packed leaves changed are sorted.
use super::super::resident;
use super::{Result, light::LightSet};
use crate::{NativeShaderBatch, NativeTexture};

pub(super) const BLOCK: usize = 1024;
pub(super) const ADDRESS: &str =
    include_str!("../../../../shaders/sampling/scene/light_address.hlsli");
const SHARED: &str = "float4 lows[1024];\nfloat4 highs[1024];";

pub(super) fn build(
    lights: &LightSet,
    old: Option<&NativeTexture>,
    dirty: &[usize],
) -> Result<NativeTexture> {
    let base = lights.leaf_base();
    let pages = base.div_ceil(BLOCK as u32);
    let mut batch = NativeShaderBatch::new(&lights.device.context);
    let (tree, output) = if let Some(t) = old {
        (t.clone(), batch.import_texture(t)?)
    } else {
        let t = resident::texture(&lights.device, [2 * base.min(BLOCK as u32), pages * 3])?;
        let output = batch.overwrite_texture(&t)?;
        (t, output)
    };
    let count = if old.is_some() {
        dirty.len() as u32
    } else {
        pages
    };
    let mut cfg = resident::params([lights.active, base]);
    cfg[0][2] = base.min(BLOCK as u32);
    cfg[0][3] = pages;
    let mut inputs = vec!["emitters"];
    let mut args = vec![
        batch.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
        batch.import_texture(&lights.data)?,
    ];
    if old.is_some() {
        inputs.push("raw_data");
        let edits: Vec<_> = dirty.iter().map(|&i| i as u32).collect();
        args.push(batch.buffer(bytemuck::cast_slice(&edits).to_vec())?);
    }
    args.push(output);
    let header = format!(
        "#define TI_REFIT {}\n{ADDRESS}\n{}",
        u32::from(old.is_some()),
        include_str!("../../../../shaders/sampling/scene/light_power.hlsli")
    );
    let leaf = resident::build(
        [count * 8, 1],
        &inputs,
        &header,
        SHARED,
        concat!(
            include_str!("../../../../shaders/sampling/scene/light_build.hlsli"),
            include_str!("../../../../shaders/sampling/scene/light_reduce.hlsli")
        ),
    )?;
    batch.record(&leaf, &args)?;
    if pages > 1 {
        let root = resident::build(
            [1, 1],
            &[],
            ADDRESS,
            SHARED,
            concat!(
                include_str!("../../../../shaders/sampling/scene/light_roots.hlsli"),
                include_str!("../../../../shaders/sampling/scene/light_reduce.hlsli")
            ),
        )?;
        batch.record(&root, &[args[0], output])?;
    }
    let _job = batch.submit()?;
    Ok(tree)
}
