//! Immediate scene preparation; vector children and the root share one GPU batch.

use super::Images;
mod scroll;
use crate::{
    Canvas, TextContext, TextFontSystem,
    native::runtime::{
        Result,
        compute::{ComputeBatch, ResourceId},
        program::scene::SceneCache,
    },
    shared::image_resource::{
        GpuImageResourceUpload, ImageResourceStore, ImageResourceUploadSignature,
    },
    text::PreparedTextData,
};

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub image_dimension: u32,
    pub atlas_pages: u32,
    pub texture_table_len: u32,
    pub dispatch_dimension: u32,
    pub storage_buffer_bytes: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::runtime::renderer::FrameOptions;

    #[test]
    #[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
    fn invalid_frame_limits_fail_before_resources_or_cache_are_modified() {
        let canvas = Canvas::new(3, 2, 1.0);
        let resources = ImageResourceStore::default();
        let valid = Limits {
            image_dimension: 32,
            atlas_pages: 1,
            texture_table_len: 0,
            dispatch_dimension: 65535,
            storage_buffer_bytes: u32::MAX,
        };
        let mut recording = Recording::default();
        for limits in [
            Limits {
                image_dimension: 0,
                ..valid
            },
            Limits {
                atlas_pages: 0,
                ..valid
            },
            Limits {
                dispatch_dimension: 0,
                ..valid
            },
        ] {
            let mut batch = ComputeBatch::new();
            assert!(
                recording
                    .record(
                        &mut batch,
                        &canvas,
                        &resources,
                        None,
                        limits,
                        FrameOptions::default()
                    )
                    .is_err()
            );
            assert!(batch.resources().is_empty());
            assert!(recording.upload.is_none());
        }
        // Invalid attempts leave the same recorder usable for subsequent frames.
        let context = crate::native::runtime::gpu_support::context().unwrap();
        let mut batch = crate::native::runtime::gpu_support::batch(&context);
        let output = recording
            .record(
                &mut batch,
                &canvas,
                &resources,
                None,
                valid,
                FrameOptions::default(),
            )
            .unwrap();
        assert!(batch.outputs().is_empty());
        batch.readback(output).unwrap();
        assert_eq!(batch.outputs().len(), 1);
    }
}

#[derive(Default)]
pub(crate) struct Recording {
    pub(crate) inputs: crate::native::inputs::TextureInputs,
    filter_scenes: super::filter_scenes::FilterSceneCache,
    pub(crate) clear_color: u32,
    pub(crate) retained: crate::render::retained::RetainedRenderState<super::Surface>,
    scene: SceneCache,
    scroll: Option<Box<scroll::ScrollScene>>,
    vectors: crate::render::vector_images::VectorImageCache<Self>,
    // A snapshot and its identity enter the cache together; before first use neither exists.
    upload: Option<(ImageResourceUploadSignature, GpuImageResourceUpload)>,
    gpu_images: Option<super::images::ImageCache>,
    text: Option<PreparedTextData>,
    text_environment: Option<(crate::TextRasterOptions, u64)>,
}

impl Recording {
    pub(crate) fn release_scroll_scene(&mut self) {
        self.scroll = None;
    }

    pub(crate) fn release_retained_plan(&mut self) {
        self.scene.release_retained_plan();
    }

    pub(crate) fn install_retained_plan(&mut self, canvas: &Canvas) {
        self.scene.install_retained_plan(canvas);
    }

    pub(crate) fn set_text_environment(&mut self, context: Option<&TextContext>) {
        let environment =
            context.map(|context| (context.raster_options(), context.cache_generation()));
        if self.text_environment != environment {
            // Text options and font-cache invalidation do not edit RetainedScene.
            // Discard both root history and offscreen glyph pixels before damage planning.
            self.retained.invalidate();
            self.text_environment = environment;
        }
    }

    #[allow(
        clippy::expect_used,
        reason = "Scene preparation installs the upload cache before recording its resources"
    )]
    pub(crate) fn record(
        &mut self,
        batch: &mut ComputeBatch,
        canvas: &Canvas,
        resources: &ImageResourceStore,
        text: Option<(&mut TextFontSystem, &mut TextContext)>,
        limits: Limits,
        options: super::FrameOptions,
    ) -> Result<ResourceId> {
        if limits.image_dimension == 0 || limits.atlas_pages == 0 || limits.dispatch_dimension == 0
        {
            return Err("native frame limits must be nonzero".into());
        }
        // No damaged tiles means the persistent output is already complete. Avoid
        // rebuilding descriptors and uploading image resources for an empty frame.
        if self
            .retained
            .active_tiles()
            .is_some_and(|tiles| tiles.list().is_empty())
        {
            return options
                .target
                .ok_or_else(|| "empty native damage requires history".into());
        }
        let signature = resources.upload_signature(
            canvas.scene_image_resources(),
            limits.image_dimension,
            limits.atlas_pages,
            limits.texture_table_len,
        );
        if self
            .upload
            .as_ref()
            .is_none_or(|(key, _)| *key != signature)
        {
            let upload = resources.upload_merged(
                canvas.scene_image_resources(),
                limits.image_dimension,
                limits.atlas_pages,
                limits.texture_table_len,
                self.upload.as_ref().map(|(_, upload)| upload),
            );
            self.upload = Some((signature, upload));
        }
        let upload = &self
            .upload
            .as_ref()
            .expect("Scene preparation installs the upload cache before recording its resources")
            .1;
        self.vectors
            .retain_sources(upload.vectors().iter().map(|vector| &vector.canvas));
        // Children own their scene namespace. Passing
        // the parent's global store would recursively render unrelated vector images.
        // Different image keys can reference the same immutable child. Its cached
        // buffers may only be uploaded once per batch; reuse the rendered output.
        let mut rendered = std::collections::HashMap::new();
        let images = Images::record_cached(
            batch,
            upload,
            &mut self.gpu_images,
            signature,
            &self.inputs,
            |batch, child| {
                let identity = std::rc::Rc::as_ptr(child);
                if let Some(&image) = rendered.get(&identity) {
                    return Ok(image);
                }
                let image = self
                    .vectors
                    .get_or_insert(child, Self::default)
                    .value
                    .record(
                        batch,
                        child,
                        &ImageResourceStore::default(),
                        None,
                        limits,
                        super::FrameOptions {
                            chunked: options.chunked,
                            ..Default::default()
                        },
                    )?;
                rendered.insert(identity, image);
                Ok(image)
            },
        )?;
        if let Some((fonts, context)) = text {
            crate::render::prepare::prepare_text(&mut self.text, canvas, fonts, context);
        } else {
            self.text = None;
        }
        let (cache, scene) = if let Some(region) = self.retained.stats().scroll_reuse {
            self.scroll
                .get_or_insert_with(|| Box::new(scroll::ScrollScene::new(canvas)))
                .prepare(canvas, region)
        } else {
            (&mut self.scene, canvas)
        };
        super::frame::record(
            cache,
            batch,
            scene,
            super::FrameResources {
                filter_scenes: self.filter_scenes.frame(),
                images: &images,
                text: self.text.as_ref(),
                retained: &mut self.retained,
            },
            crate::native::runtime::renderer::FrameOptions {
                clear_color: self.clear_color,
                ..options
            },
            limits.dispatch_dimension,
        )
    }
}

#[cfg(test)]
mod gpu_tests;
