//! One SDK session per camera. NRD consumes separated transport before fog.
//! RR consumes the combined HDR frame after fog, instead of another upscaler.
use super::*;
use crate::native::runtime::reconstruction::{Frame, Pass, Session};
pub(super) use crate::native::{runtime::reconstruction::Camera, scene3d::resolution::Plan};
use glam::Mat4;
use std::rc::Rc;

type Image = NativeShaderResource;
struct Guides {
    session: Rc<Session>,
    albedo: NativeTexture,
    // In kernel binding order. RR replaces the last two radiance signals
    // with specular albedo and hit distance and adds diffuse distance.
    images: [NativeTexture; 5],
    output: Output,
}
enum Output {
    Nrd {
        direct: NativeTexture,
        diffuse: NativeTexture,
        specular: NativeTexture,
        compose: ShaderPipeline,
    },
    Rr {
        distance: NativeTexture,
        result: NativeTexture,
    },
}
pub(super) struct Filter {
    pub plan: Plan,
    pub requested: Mode,
    pub mode: Mode,
    guides: Option<Guides>,
    last: Option<Frame>,
}
impl Filter {
    pub fn new(ctx: &NativeContext, plan: Plan, requested: Mode) -> Result<Self, NativeError> {
        let mut state = Self {
            plan,
            requested,
            mode: Mode::Raw,
            guides: None,
            last: None,
        };
        // Mask 6 selects REBLUR diffuse + specular. Direct visibility is
        // deterministic in this integrator and must not be blurred again.
        if let Some(session) = requested.session(ctx, plan, 6) {
            let rr = session.uses_ngx();
            let image = || ctx.create_texture_format(plan.input, 1, false, F::Rgba16Float);
            let normal = if rr {
                image()?
            } else {
                ctx.create_texture_format(plan.input, 1, false, F::Rgb10a2Unorm)?
            };
            let output = if rr {
                Output::Rr {
                    distance: image()?,
                    result: ctx.create_texture_format(plan.output, 1, false, F::Rgba16Float)?,
                }
            } else {
                Output::Nrd {
                    direct: image()?,
                    diffuse: image()?,
                    specular: image()?,
                    compose: compose(plan.input).map_err(|e| invalid(&e.to_string()))?,
                }
            };
            state.mode = if rr { requested } else { Mode::Nrd };
            state.guides = Some(Guides {
                session,
                albedo: image()?,
                images: [image()?, normal, image()?, image()?, image()?],
                output,
            });
        }
        Ok(state)
    }
    pub fn bytes(&self) -> u64 {
        let area = u64::from(self.plan.input[0]) * u64::from(self.plan.input[1]);
        match self.mode {
            Mode::Raw => area * 8,
            Mode::Nrd => area * (8 * 8 + 4),
            Mode::Dlss(_) => area * 56 + self.plan.output_pixels() * 8,
        }
    }
    pub const fn reset(&mut self) {
        self.last = None;
    }
    pub fn rr_index(&self) -> Option<u32> {
        matches!(self.mode, Mode::Dlss(_)).then(|| self.last.map_or(0, |f| f.index.wrapping_add(1)))
    }
    pub fn camera(&self, current: Camera, control: &mut Vec<Word>) -> Frame {
        let previous = self.last.map_or(current, |f| f.current);
        let index = self.last.map_or(0, |f| f.index.wrapping_add(1));
        if self.guides.is_some() {
            let vp =
                Mat4::from_cols_array(&previous.projection) * Mat4::from_cols_array(&previous.view);
            control.extend(vp.to_cols_array_2d());
            let forward = -Mat4::from_cols_array(&current.view).row(2);
            control.push(forward.to_array());
            control.push([current.jitter[0], current.jitter[1], index as f32, 0.]);
        }
        Frame {
            current,
            previous,
            index,
            sun: [control[10][0], control[10][1], control[10][2]],
        }
    }
    pub const fn commit(&mut self, camera: Frame) {
        self.last = Some(camera);
    }
    pub fn targets(
        &self,
        b: &mut NativeShaderBatch,
        hdr: Image,
    ) -> Result<(Image, Image), NativeError> {
        let g = self
            .guides
            .as_ref()
            .ok_or_else(|| invalid("missing path targets"))?;
        let direct = match &g.output {
            Output::Nrd { direct, .. } => b.overwrite_texture(direct)?,
            Output::Rr { .. } => hdr,
        };
        Ok((b.overwrite_texture(&g.albedo)?, direct))
    }
    pub fn bind(
        &self,
        b: &mut NativeShaderBatch,
        args: &mut Vec<Image>,
    ) -> Result<(), NativeError> {
        if let Some(g) = &self.guides {
            for tex in &g.images {
                args.push(b.overwrite_texture(tex)?);
            }
            if let Output::Rr { distance, .. } = &g.output {
                args.push(b.overwrite_texture(distance)?);
            }
        }
        Ok(())
    }
    pub fn denoise(
        &self,
        b: &mut NativeShaderBatch,
        args: &[Image],
        out: Image,
        frame: Frame,
    ) -> Result<(), NativeError> {
        let Some(g) = &self.guides else { return Ok(()) };
        let Output::Nrd {
            diffuse,
            specular,
            compose,
            ..
        } = &g.output
        else {
            return Ok(());
        };
        let mut target = |t| {
            if frame.index == 0 {
                b.overwrite_texture(t)
            } else {
                b.import_texture(t)
            }
        };
        let d = target(diffuse)?;
        let s = target(specular)?;
        // The fixed bridge has unused penumbra/shadow slots for this mask.
        // Keep them bound to compatible images, with no extra scratch surfaces.
        let images = [
            args[10], args[11], args[12], args[4], args[13], args[14], out, d, s,
        ]
        .map(|i| i.0);
        b.batch
            .reconstruct(Pass {
                session: Rc::clone(&g.session),
                frame,
                images,
            })
            .map_err(NativeError::Recording)?;
        b.record(compose, &[args[5], args[4], d, s, out])?;
        Ok(())
    }
    pub fn resolve(
        &self,
        ctx: &NativeContext,
        hdr: &NativeTexture,
    ) -> Result<(NativeTexture, NativeSubmission), NativeError> {
        let start = std::time::Instant::now();
        let g = self
            .guides
            .as_ref()
            .ok_or_else(|| invalid("missing RR session"))?;
        let Output::Rr { distance, result } = &g.output else {
            return Err(invalid("missing RR targets"));
        };
        let frame = self.last.ok_or_else(|| invalid("missing primary camera"))?;
        let mut b = NativeShaderBatch::new(ctx);
        let [mv, n, z, spec, hit] = &g.images;
        let images = [
            b.import_texture(mv)?,
            b.import_texture(n)?,
            b.import_texture(z)?,
            b.import_texture(&g.albedo)?,
            b.import_texture(spec)?,
            b.import_texture(hit)?,
            b.import_texture(hdr)?,
            b.import_texture(distance)?,
            b.overwrite_texture(result)?,
        ]
        .map(|i| i.0);
        b.batch
            .reconstruct(Pass {
                session: Rc::clone(&g.session),
                frame,
                images,
            })
            .map_err(NativeError::Recording)?;
        Ok((
            result.clone(),
            b.submit()?.measured("DLSS Ray Reconstruction", start, 0),
        ))
    }
}

fn compose([w, h]: [u32; 2]) -> Result<ShaderPipeline, crate::ShaderError> {
    let f = F::Rgba16Float;
    let code = ShaderSources {
        hlsl: Some(include_str!("../../../../../../shaders/path_resolve.hlsl").into()),
        metal: None,
    };
    let kernel = ShaderKernel::new(
        code,
        "compose_paths",
        [8, 8, 1],
        [
            "direct_light",
            "base_color",
            "diffuse",
            "specular",
            "result",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| ShaderBinding {
            slot: i as u32,
            name: name.into(),
            kind: if i == 4 {
                B::WriteTexture(f)
            } else {
                B::Texture
            },
        })
        .collect(),
    )?;
    ShaderPipeline::new(
        (0..5)
            .map(|index| ShaderResource::External {
                index,
                kind: R::Texture(f),
            })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: (0..5).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
}
