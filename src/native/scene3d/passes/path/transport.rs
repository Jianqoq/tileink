//! Compose the path integration dispatches and publish their ordered submissions.

use crate::scene3d::pbr::RaySettings;
use crate::scene3d::sampling::scene::{
    GpuLights, GpuTransport, GpuVisibility, QueryView, ReferenceSettings, TransportSettings,
};
use crate::{NativeContext, NativeError, NativeSubmission};
use std::time::Instant;

/// Frame inputs for the path integration schedule.
#[derive(Clone, Copy)]
pub struct Frame {
    pub settings: RaySettings,
    pub index: u32,
}

/// Execute the integration schedule from the supplied scene and visibility.
///
/// # Errors
/// Returns resource binding, recording or submission errors from the integrator.
pub fn execute(
    context: &NativeContext,
    transport: &mut GpuTransport,
    query: &QueryView,
    primary: &GpuVisibility,
    lights: &GpuLights,
    frame: Frame,
    jobs: &mut Vec<NativeSubmission>,
) -> Result<(), NativeError> {
    let start = Instant::now();
    let settings = frame.settings;
    transport.set_lighting_rate(settings.lighting_rate.percent() / 25);
    transport.set_thin_glass_direct_lighting(settings.thin_glass_direct_lighting);
    transport.set_roulette(
        settings
            .uses_path_roulette()
            .then(|| settings.roulette_threshold.recip()),
    );
    let job = transport.render(
        query,
        primary,
        lights,
        TransportSettings {
            mode: settings.mode,
            frame: frame.index,
            rays: ReferenceSettings {
                samples: settings.samples,
                max_bounces: settings.bounces,
                ..Default::default()
            },
        },
    );
    let lighting = "Ray transport";
    for chunk in transport.drain_chunks() {
        jobs.push(chunk.measured(lighting, start, 0));
    }
    jobs.push(job?.measured(lighting, start, 0));
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    query.probe_poses(context)?;
    #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
    let _ = context;
    Ok(())
}
