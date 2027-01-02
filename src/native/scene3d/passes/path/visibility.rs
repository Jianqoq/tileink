//! Primary visibility for a path frame, including inline ownership when the
//! bound material and light tables allow it.

use crate::scene3d::sampling::scene::{
    GpuLights, GpuVisibility, PrimaryCamera, PrimarySource, QueryView,
};
use crate::{NativeError, NativeSubmission};
use std::time::Instant;

pub(in crate::native::scene3d) fn record(
    hits: &mut GpuVisibility,
    query: &QueryView,
    lights: &GpuLights,
    camera: PrimaryCamera,
    mut source: PrimarySource,
    jobs: &mut Vec<NativeSubmission>,
    start: Instant,
) -> Result<u64, NativeError> {
    if source == PrimarySource::InlinePath && !hits.inline_lighting_allowed(query, lights)? {
        source = PrimarySource::Rays;
    }
    hits.submit(query, camera, source, jobs, start)
}
