use super::*;

#[cfg(tileink_native_runtime)]
pub(super) struct FrameStart {
    pub timer: Option<crate::profile::capture::Timer>,
    pub scroll: Option<[i32; 2]>,
}

#[cfg_attr(
    not(tileink_native_runtime),
    allow(
        clippy::needless_pass_by_ref_mut,
        reason = "Unavailable-backend stubs retain the runtime API; native implementations are checked on Windows/macOS"
    )
)]
impl NativeRenderer {
    pub(super) fn submit(
        &mut self,
        selected: crate::render::retained::SelectedScene<'_>,
        text: Option<(&mut TextFontSystem, &mut TextContext)>,
        readback: bool,
        output: Option<crate::NativeRenderTarget<'_>>,
    ) -> Result<NativeSubmission, NativeError> {
        self.submit_synchronized(selected, text, readback, output, None)
    }
    #[allow(
        clippy::needless_pass_by_value,
        reason = "Submission owns the selected scene snapshot through command recording"
    )]
    pub(crate) fn submit_synchronized(
        &mut self,
        selected: crate::render::retained::SelectedScene<'_>,
        text: Option<(&mut TextFontSystem, &mut TextContext)>,
        readback: bool,
        output: Option<crate::NativeRenderTarget<'_>>,
        synchronization: Option<crate::native::interop::Synchronization>,
    ) -> Result<NativeSubmission, NativeError> {
        #[cfg(tileink_native_runtime)]
        {
            let timer = self.profiles.start();
            let route = super::output::OutputRoute::prepare(
                self,
                selected.scene().physical_size(),
                output,
            )?;
            self.submit_frame(
                selected,
                text,
                readback,
                route,
                synchronization,
                FrameStart {
                    timer,
                    scroll: None,
                },
            )
        }
        #[cfg(not(tileink_native_runtime))]
        {
            let _ = (selected, text, readback, output, synchronization);
            Err(NativeError::Unavailable(
                self.context.backend().unavailable(),
            ))
        }
    }

    #[cfg(tileink_native_runtime)]
    #[allow(
        clippy::expect_used,
        clippy::needless_pass_by_value,
        reason = "Submission owns the snapshot and synchronization requires a validated output"
    )]
    pub(super) fn submit_frame(
        &mut self,
        selected: crate::render::retained::SelectedScene<'_>,
        text: Option<(&mut TextFontSystem, &mut TextContext)>,
        readback: bool,
        route: super::output::OutputRoute<'_>,
        synchronization: Option<crate::native::interop::Synchronization>,
        FrameStart { mut timer, scroll }: FrameStart,
    ) -> Result<NativeSubmission, NativeError> {
        let canvas = selected.scene();
        self.recording.inputs.prepare_viewports(
            &self.context,
            canvas.scene_image_resources(),
            &route.render_target,
            route.external,
        )?;
        self.recording.inputs.refresh_bindings();
        let size = canvas.physical_size();
        self.recording
            .retained
            .set_history_owner(route.history_owner);
        if self
            .history
            .as_ref()
            .is_none_or(|previous| !route.matches(previous))
        {
            self.recording.retained.invalidate_history();
        }
        self.recording
            .set_text_environment(text.as_ref().map(|(_, context)| &**context));
        let plan = self.recording.retained.plan_frame(
            selected.frame(),
            canvas,
            self.recording.inputs.changed(),
            scroll.filter(|_| {
                route.owns_target
                    && matches!(
                        route.history_owner,
                        crate::render::retained::HistoryOwner::Internal
                    )
            }),
        );
        self.recording
            .retained
            .stats_mut()
            .materialized_scene_reused = selected.materialized_reused();
        if !selected.materialized_reused()
            && let Some(changes) = &canvas.buffer_changes
        {
            let stats = self.recording.retained.stats_mut();
            stats.chunks_rebuilt = changes.chunks_rebuilt;
            stats.plan_fragments_rebuilt = changes.plan_fragments_rebuilt;
            stats.full_scene_sync = changes.full_scene_sync;
            stats.cpu_copied_bytes = changes.cpu_copied_bytes;
            stats.arena_live_bytes = changes.arena_live_bytes;
            stats.arena_capacity_bytes = changes.arena_capacity_bytes;
            stats.arena_fragmentation = changes.arena_fragmentation;
            stats.arena_compactions = changes.arena_compactions;
        }
        // An unchanged owned target needs no GPU work after its previous
        // submission has been explicitly completed. Pending writes, readback,
        // external output and synchronization still require a real receipt.
        let completed = self.completed.as_ref().filter(|completed| {
            completed.get()
                && !readback
                && route.external.is_none()
                && synchronization.is_none()
                && self
                    .recording
                    .retained
                    .active_tiles()
                    .is_some_and(|tiles| tiles.list().is_empty())
        });
        let skipped = completed.is_some();
        if let Some(timer) = &mut timer {
            timer.prepared();
        }
        let result = if let Some(completed) = completed {
            Ok(NativeSubmission::already_completed(
                self.context.backend(),
                std::rc::Rc::clone(completed),
            ))
        } else {
            (|| {
                let mut batch = crate::native::runtime::compute::ComputeBatch::with_surfaces(
                    std::rc::Rc::clone(&self.surfaces),
                );
                let output_id = batch
                    .import_texture(&route.render_target)
                    .map_err(NativeError::Recording)?;
                if let Some(region) = plan.stats.scroll_reuse {
                    batch
                        .move_pixels(output_id, region)
                        .map_err(NativeError::Recording)?;
                }
                let target = self
                    .recording
                    .record(
                        &mut batch,
                        canvas,
                        &self.images,
                        text,
                        route.limits,
                        crate::native::runtime::renderer::FrameOptions {
                            target: Some(output_id),
                            ..Default::default()
                        },
                    )
                    .map_err(NativeError::Recording)?;
                route.encode_copy(&mut batch, target)?;
                if let Some(sync) = synchronization {
                    batch
                        .synchronize_target(route.external.expect("synchronized output"), sync)
                        .map_err(NativeError::Recording)?;
                }
                if readback {
                    route.encode_readback(&mut batch, target)?;
                }
                self.recording.retained.stats_mut().gpu_uploaded_bytes = batch
                    .resources()
                    .iter()
                    .map(|resource| {
                        use crate::native::runtime::compute::Resource;
                        match resource {
                            Resource::Buffer(bytes) => bytes.len() as u64,
                            Resource::PersistentBuffer(upload) => upload.bytes.len() as u64,
                            Resource::Texture(texture) => texture.bytes.len() as u64,
                            _ => 0,
                        }
                    })
                    .sum();
                if let Some(timer) = &mut timer {
                    timer.encoded();
                }
                let result = self.context.submit_compute(&batch);
                if let Some(timer) = &mut timer {
                    timer.submitted();
                }
                result
            })()
        };
        self.recording
            .retained
            .finish_frame(plan, result.is_ok(), result.is_ok());
        let submission = result?;
        self.recording.inputs.commit();
        self.completed = Some(submission.completion());
        let stats = self.recording.retained.stats_mut();
        stats.queue_submissions = u32::from(!skipped);
        route.record_stats(stats);
        if let Some(timer) = timer {
            self.profiles.record(&timer, stats);
        }
        self.history = Some(route.capture_history());
        if route.owns_target {
            self.target = Some(route.render_target);
        }
        self.size = size;
        Ok(submission)
    }
}
