//! A view-local spectral ocean. Repeated views of one simulation instant
//! reuse the same fields. The simulation never advances on render or readback.
use super::{NativeContext, NativeError, NativeShaderBatch, NativeTexture, invalid};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

mod contacts;
pub(in crate::native) use contacts::Feedback;
pub use contacts::{WaterContact, WaterReadings, WaterSample};

/// World XZ stern and horizontal velocity in metres per second. A stationary
/// source emits no foam. View-local input is independent of the wave FFT.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Wake {
    pub stern: [f32; 2],
    pub velocity: [f32; 2],
}

/// Horizontal signed distance primitive. Radius is at world Y=0, slope
/// is depth gained per metre offshore. Zero radius disables an entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Bank {
    pub center: [f32; 2],
    pub radius: f32,
    pub slope: f32,
}

/// A non-periodic 96 m tile follows a point of interest. World-space
/// inputs belong to the simulation, independent of view and opaque depth.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coast {
    pub focus: [f32; 2],
    pub current: [f32; 2],
    pub banks: [Bank; 8],
    pub contacts: [WaterContact; 4],
}

impl Coast {
    fn valid(self) -> bool {
        self.contacts.iter().all(|c| c.valid())
            && self.focus.iter().all(|v| v.abs() <= 1e7)
            && self.current.iter().all(|v| v.abs() <= 100.)
            && self.banks.iter().all(|b| {
                b.center.iter().all(|v| v.abs() <= 1e7)
                    && (0.0..=1e7).contains(&b.radius)
                    && (0.0..=100.).contains(&b.slope)
                    && (b.radius == 0. || b.slope > 0.)
            })
    }
}

const CELL: f32 = 0.375;
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Wind {
    spectrum: [[f32; 4]; 2],
    grid: [f32; 4],
    flow: [f32; 4],
    exposure: [f32; 4],
    banks: [Bank; 8],
    boats: [Wake; 4],
    contacts: [WaterContact; 4],
}
const WIND_BYTES: u32 = std::mem::size_of::<Wind>() as u32;

/// Y-up, metres and seconds. The caller supplies simulation time, including
/// any initial offset.
///
/// Pausing freezes feedback. A seek reseeds local
/// history from the instantaneous sources and preserves spectral phase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ocean {
    pub enabled: bool,
    pub level: f32,
    pub time: f32,
    pub wind_speed: f32,
    pub direction: f32,
    pub fetch: f32,
    pub choppiness: f32,
    /// RGB absorption in inverse metres.
    pub absorption: [f32; 3],
    pub coast: Coast,
    /// Render ballistic spray from moving water contacts.
    pub spray: bool,
    /// Experimental complex wave-train synthesis in place of the FFT.
    pub wave_trains: bool,
    pub wakes: [Wake; 4],
}
impl Default for Ocean {
    fn default() -> Self {
        Self {
            enabled: false,
            level: 0.,
            time: 0.,
            wind_speed: 7.,
            direction: 0.45,
            fetch: 12000.,
            choppiness: 1.1,
            absorption: [0.42, 0.105, 0.075],
            coast: Coast::default(),
            spray: true,
            wave_trains: false,
            wakes: [Wake::default(); 4],
        }
    }
}
impl Ocean {
    #[must_use]
    pub fn valid(self) -> bool {
        self.coast.valid()
            && self.wakes.iter().all(|w| {
                w.stern
                    .iter()
                    .chain(&w.velocity)
                    .all(|v| v.is_finite() && v.abs() <= 1e8)
            })
            && self.time.is_finite()
            && self.time.abs() <= 1e8
            && self.level.is_finite()
            && self.direction.is_finite()
            && (0.0..=40.).contains(&self.wind_speed)
            && (100.0..=1e6).contains(&self.fetch)
            && (0.0..=2.).contains(&self.choppiness)
            && self.absorption.iter().all(|c| (0.0..=80.).contains(c))
    }

    fn spectrum(self) -> [[f32; 4]; 2] {
        // JONSWAP fetch-limited peak and dimensionless energy scale.
        let speed = self.wind_speed.max(0.01);
        let alpha = if self.wind_speed == 0. {
            0.
        } else {
            0.076 * (9.81 * self.fetch / speed.powi(2)).powf(-0.22)
        };
        let peak = 22. * (9.81_f32.powi(2) / (speed * self.fetch)).cbrt();
        let (z, x) = self.direction.sin_cos();
        [[alpha, peak, x, z], [self.time, self.choppiness, 0., 0.]]
    }
}
// A half-frame shutter integrates Fourier modes along their relative
// path. Approximate each octave by its geometric mean wavelength. Matching
// the second moment of a box filter avoids negative sinc lobes at speed.
fn exposure(sea: Ocean, dt: f32, travel: [f32; 2]) -> [f32; 4] {
    if dt == 0. {
        return [1.; 4];
    }
    let (z, x) = sea.direction.sin_cos();
    let gain = |length: f32| {
        let phase = (9.81 * length / std::f32::consts::TAU).sqrt() * dt;
        let sweep = (travel[0] - x * phase).hypot(travel[1] - z * phase) / length;
        (-std::f32::consts::PI.powi(2) * sweep * sweep / 24.).exp()
    };
    [gain(7.24), gain(0.905), gain(0.113), dt]
}

#[test]
fn shutter_filters_fast_ripples_without_flattening_swells() {
    let sea = Ocean::default();
    assert_eq!(exposure(sea, 0., [500., 0.]), [1.; 4]);
    let [a, b, c, _] = exposure(sea, 1. / 60., [0.35, 0.]);
    assert!(a > 0.99 && b > 0.92 && c < 0.04);
}
pub(crate) struct Field {
    current: Option<Ocean>,
    eye: [f32; 2],
    sequence: u64,
    latest: std::rc::Rc<std::cell::Cell<u64>>,
    pub(super) feedback: std::rc::Rc<std::cell::Cell<Option<WaterReadings>>>,
    next: NativeTexture,
    rows: NativeTexture,
    displacement: NativeTexture,
    pub(super) surface: NativeTexture,
    pipeline: ShaderPipeline,
}
pub(super) const BYTES: u64 = 256 * (2 * 768 + 2 * 1537) * 16;
impl Field {
    pub(super) fn new(ctx: &NativeContext) -> Result<Self, NativeError> {
        let create = || ctx.create_texture_format([256, 768], 1, false, F::Rgba32Float);
        Ok(Self {
            current: None,
            eye: [0.; 2],
            sequence: 0,
            latest: std::rc::Rc::default(),
            feedback: std::rc::Rc::default(),
            next: ctx.create_texture_format([256, 1537], 1, false, F::Rgba32Float)?,
            rows: create()?,
            displacement: create()?,
            surface: ctx.create_texture_format([256, 1537], 1, false, F::Rgba32Float)?,
            pipeline: pipeline(false).map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub(super) fn advances(&self, settings: Ocean) -> bool {
        self.current.is_some_and(|old| {
            old.wave_trains == settings.wave_trains
                && settings.time > old.time
                && settings.time - old.time <= 0.2
        })
    }
    // Frame bindings are assembled before submission. Publish the new
    // surface only after a successful submit, never on a failed recording.
    pub(super) fn output(&self, settings: Ocean) -> &NativeTexture {
        if self.current == Some(settings) {
            &self.surface
        } else {
            &self.next
        }
    }
    pub(super) fn update(
        &mut self,
        ctx: &NativeContext,
        settings: Ocean,
        eye: [f32; 2],
    ) -> Result<Option<crate::NativeSubmission>, NativeError> {
        if self.current == Some(settings) {
            return Ok(None);
        }
        let dt = self.current.map_or(0., |old| settings.time - old.time);
        let dt = if self.advances(settings) { dt } else { 0. };
        let c = settings.coast;
        let [x, z] = c.focus.map(|v| ((v / CELL).round() - 128.) * CELL);
        let mut bands = settings.spectrum();
        let contacts = c
            .contacts
            .iter()
            .rposition(|b| b.radius > 0.)
            .map_or(0, |i| i + 1);
        bands[1][2] = f32::from(contacts > 0 || c.banks.iter().any(|b| b.radius > 0.));
        bands[1][3] = contacts as f32;
        let spectrum = Wind {
            spectrum: bands,
            grid: [x, z, CELL, settings.level],
            flow: [c.current[0], c.current[1], settings.wind_speed, dt],
            exposure: exposure(settings, dt, [eye[0] - self.eye[0], eye[1] - self.eye[1]]),
            banks: c.banks,
            boats: settings.wakes,
            contacts: c.contacts,
        };
        let started = std::time::Instant::now();
        let mut batch = NativeShaderBatch::new(ctx);
        let rows = batch.overwrite_texture(&self.rows)?;
        // There is no readable history on the first frame. Bind the completed
        // FFT scratch image then, with feedback disabled by dt=0.
        let history = if self.current.is_some() {
            batch.import_texture(&self.surface)?
        } else {
            rows
        };
        let args = [
            batch.buffer(bytemuck::bytes_of(&spectrum).to_vec())?,
            rows,
            batch.overwrite_texture(&self.displacement)?,
            batch.overwrite_texture(&self.next)?,
            history,
        ];
        let changed = self.current.is_some_and(|s| s.wave_trains) != settings.wave_trains;
        let replacement = changed
            .then(|| pipeline(settings.wave_trains))
            .transpose()
            .map_err(|e| invalid(&e.to_string()))?;
        batch.record(replacement.as_ref().unwrap_or(&self.pipeline), &args)?;
        let feedback = self.queue_feedback(&mut batch, args[3].0, settings)?;
        let mut receipt = batch.submit()?.measured("Ocean", started, 0);
        if let Some(p) = replacement {
            self.pipeline = p;
        }
        self.sequence += 1;
        if feedback.is_none() || dt == 0. {
            self.latest
                .set(self.sequence - u64::from(feedback.is_some()));
            self.feedback.set(None);
        }
        receipt.water = feedback;
        std::mem::swap(&mut self.next, &mut self.surface);
        self.eye = eye;
        self.current = Some(settings);
        Ok(Some(receipt))
    }
}
fn pipeline(trains: bool) -> Result<ShaderPipeline, crate::ShaderError> {
    let source = |s: &str| {
        s.replace("/* WAVES */", include_str!("../../../shaders/waves.hlsli"))
            .replace(
                "/* TRAINS */",
                include_str!("../../../shaders/wave_trains.hlsli"),
            )
            .replace("/* SWE */", include_str!("../../../shaders/shallows.hlsli"))
            .replace("/* COAST */", include_str!("../../../shaders/coast.hlsli"))
            .replace("/* FFT */", include_str!("../../../shaders/ifft.hlsli"))
    };
    let src = ShaderSources {
        hlsl: Some(source(include_str!("../../../shaders/waves.hlsl"))),
        metal: Some(source(include_str!("../../../shaders/waves.metal"))),
    };
    let tex = R::Texture(F::Rgba32Float);
    let pass = |entry, index: usize, shape, groups| -> Result<_, crate::ShaderError> {
        let first = if index == 0 {
            (0, "wind", B::Uniform(WIND_BYTES))
        } else {
            (1, "field", B::Texture)
        };
        let mut slots = vec![first, (2, "result_map", B::WriteTexture(F::Rgba32Float))];
        let mut bindings = vec![(first.0, index), (2, index + 1)];
        if index == 1 && trains {
            slots.push((0, "wind", B::Uniform(WIND_BYTES)));
            bindings.push((0, 0));
        }
        if index == 2 {
            slots.push((0, "wind", B::Uniform(WIND_BYTES)));
            bindings.push((0, 0));
            slots.push((3, "previous", B::Texture));
            bindings.push((3, 4));
        }
        let kernel = ShaderKernel::new(
            src.clone(),
            entry,
            shape,
            slots
                .into_iter()
                .map(|(slot, name, kind)| ShaderBinding {
                    slot,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )?;
        Ok(ShaderPass {
            kernel,
            bindings,
            dispatch: ShaderDispatch::Groups(groups),
        })
    };
    ShaderPipeline::new(
        [R::Buffer, tex, tex, tex, tex]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![
            if trains {
                pass("train_tiles", 0, [8, 8, 1], [2, 36, 1])?
            } else {
                pass("wave_rows", 0, [256, 1, 1], [1, 768, 1])?
            },
            if trains {
                pass("train_field", 1, [8, 8, 1], [32, 96, 1])?
            } else {
                pass("wave_columns", 1, [256, 1, 1], [1, 768, 1])?
            },
            pass("wave_surface", 2, [8, 8, 1], [32, 193, 1])?,
        ],
    )
}

#[test]
fn calm_water_and_finite_fetch_have_bounded_energy() {
    let mut w = Ocean::default();
    let peak = w.spectrum()[0][1];
    w.fetch *= 8.;
    assert!((w.spectrum()[0][1] * 2. - peak).abs() < 1e-5);
    w.wind_speed = 0.;
    assert_eq!(w.spectrum()[0][0], 0.);
    assert!(w.spectrum().iter().flatten().all(|x| x.is_finite()));
    w.absorption[1] = -1.;
    assert!(!w.valid());
}

#[cfg(test)]
mod tests;
