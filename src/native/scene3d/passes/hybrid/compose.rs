//! Combine base lighting and optical results into scene-linear color.
use super::bindings::Frame;
use super::reconstruction::Reconstruction;
use crate::scene3d::{hybrid::program::Pass, passes::Result};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct Inputs {
    pub receivers: Res,
    pub geometry: Res,
    pub direct: Res,
    pub ambient: Res,
    pub base: Res,
    pub optical: Option<Res>,
    pub resolved: Option<Res>,
    pub specular: Option<Res>,
    pub transmission: Option<Res>,
    pub virtual_guides: Option<[Res; 2]>,
}

pub(in crate::native::scene3d) enum Output {
    Color(Res),
    Prepared([Res; 3]),
}

pub(in crate::native::scene3d) fn record(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    input: Inputs,
    fused_reconstruction: Option<&Reconstruction>,
    output: &NativeTexture,
) -> Result<Output> {
    let records = input.optical.unwrap_or(input.direct);
    let reflection = input.resolved.unwrap_or(input.base);
    let prepared = if let Some(reconstruction) = fused_reconstruction {
        reconstruction.guide_outputs(batch)?
    } else {
        None
    };
    if let Some(targets) = prepared {
        let mut args = vec![
            input.receivers,
            input.geometry,
            input.base,
            records,
            reflection,
        ];
        args.extend(input.virtual_guides.into_iter().flatten());
        args.extend(targets);
        args.extend(input.transmission);
        batch.profile_group("Hybrid compose and external guides");
        frame.multi_filtered(
            batch,
            Pass::ComposeGuides(input.specular.is_some(), input.virtual_guides.is_some()),
            &args,
            input.specular,
        )?;
        Ok(Output::Prepared(targets))
    } else {
        let mut args = vec![
            input.receivers,
            input.geometry,
            input.direct,
            input.ambient,
            input.base,
            records,
            reflection,
        ];
        args.extend(input.transmission);
        let hdr = frame.run_with_filter(
            batch,
            Pass::Compose(input.specular.is_some()),
            &args,
            input.specular,
            output,
        )?;
        Ok(Output::Color(hdr))
    }
}
