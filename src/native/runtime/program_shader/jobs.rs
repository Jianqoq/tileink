//! Bounded CPU work for cold pipeline creation. GPU submission never runs here.
use super::Result;
use rayon::prelude::*;

/// A dedicated pool keeps blocking compiler processes and driver work off the
/// application's global queue. Fall back to serial execution on constrained hosts.
/// Report errors in submission order, even if a later shader fails first.
pub(crate) fn run<T: Sync, P: Send>(
    jobs: &[T],
    parallel: bool,
    build: impl Fn(&T) -> Result<P> + Sync,
) -> Result<Vec<P>> {
    if parallel && jobs.len() > 1 {
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6)
            .min(jobs.len());
        if workers > 1
            && let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(workers).build()
        {
            // Runtime errors may contain thread-affine device objects. Only
            // transfer owned diagnostics and successfully built pipelines.
            let results = pool.install(|| {
                jobs.par_iter()
                    .map(|job| build(job).map_err(|e| e.to_string()))
                    .collect::<Vec<_>>()
            });
            return results
                .into_iter()
                .map(|result| result.map_err(Into::into))
                .collect();
        }
    }
    jobs.iter().map(build).collect()
}
