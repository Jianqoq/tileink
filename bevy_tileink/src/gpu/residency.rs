//! Cell changes only replace a small material directory and references.
//! Vertex/index buffers, deformation inputs, LOD meshes and atlas textures
//! stay owned by their individual model. Queue receipts retain retired draws.
use super::*;
use crate::asset::SharedModel;
use std::sync::Arc;

struct Page {
    meshes: Vec<Rc<Geometry>>,
    bounds: Vec<Option<update::Extent>>,
    atlas: Option<Rc<pbr::Atlas>>,
}
#[derive(Default)]
pub(super) struct Residency {
    sources: Arc<[SharedModel]>,
    pages: Vec<(Rc<Page>, usize)>,
    pub materials: Vec<pbr::Material>,
    pub atlas: Option<Rc<pbr::Atlas>>,
    pub images: usize,
    pub meshes: usize,
    color_set: usize,
    /// Root hot reload replaces the bounds array even for material-only edits.
    root: std::rc::Weak<Vec<Option<update::Extent>>>,
}
pub(super) struct Source<'a> {
    pub model: &'a Model,
    pub meshes: &'a [Rc<Geometry>],
    pub offset: usize,
}
impl Source<'_> {
    /// Drawing and pose preparation must resolve the same override or variant.
    pub(super) fn material(
        &self,
        object: &crate::Instance,
        primitive: usize,
        variant: Option<usize>,
    ) -> Result<usize> {
        let local = object.material.unwrap_or_else(|| {
            self.model.primitives[primitive].selected(if object.segment.is_none() {
                variant
            } else {
                None
            })
        });
        if local >= self.model.materials.len() {
            return Err(NativeError::Recording(
                "material outside resident model".into(),
            ));
        }
        Ok(local)
    }
}
impl Residency {
    pub fn pages_active(&self) -> bool {
        !self.pages.is_empty()
    }
    pub fn source<'a>(
        &'a self,
        segment: Option<usize>,
        model: &'a Model,
        meshes: &'a [Rc<Geometry>],
    ) -> Result<Source<'a>> {
        let Some(i) = segment else {
            return Ok(Source {
                model,
                meshes,
                offset: 0,
            });
        };
        let (page, offset) = self
            .pages
            .get(i)
            .ok_or_else(|| NativeError::Recording("missing resident model".into()))?;
        Ok(Source {
            model: &self.sources[i],
            meshes: &page.meshes,
            offset: *offset,
        })
    }
    pub fn bounds<'a>(
        &'a self,
        segment: Option<usize>,
        base: &'a [Option<update::Extent>],
    ) -> &'a [Option<update::Extent>] {
        match segment {
            Some(i) => self.pages.get(i).map_or(&[], |(p, _)| &p.bounds),
            None => base,
        }
    }
}
impl Gpu {
    pub(crate) fn sync_segments(
        &mut self,
        model: &Model,
        frame: &RenderFrame,
        color_set: usize,
    ) -> Result<()> {
        let old = &self.residency;
        if frame.segments.is_empty() {
            if !old.sources.is_empty() {
                self.residency = Rc::default();
            }
            return Ok(());
        }
        let colors = old.color_set == color_set;
        if colors
            && Arc::ptr_eq(&old.sources, &frame.segments)
            && old.root.as_ptr() == Rc::as_ptr(&self.local_bounds)
        {
            return Ok(());
        }
        let mut next = Residency {
            sources: frame.segments.clone(),
            color_set,
            materials: model.materials.clone(),
            root: Rc::downgrade(&self.local_bounds),
            ..Default::default()
        };
        let mut textures = Vec::new();
        let mut reused: std::collections::HashMap<_, _> = old
            .sources
            .iter()
            .zip(&old.pages)
            .map(|(m, (p, _))| (std::ptr::from_ref(&**m), p.clone()))
            .collect();
        for m in &*frame.segments {
            let key = std::ptr::from_ref(&**m);
            let page = if colors && let Some(page) = reused.get(&key) {
                page.clone()
            } else {
                let meshes = m
                    .primitives
                    .iter()
                    .map(|p| Geometry::new(&self.ctx, p, color_set).map(Rc::new))
                    .collect::<Result<_>>()?;
                let atlas = if m.images.is_empty() {
                    None
                } else if let Some(p) = reused.get(&key) {
                    p.atlas.clone()
                } else {
                    let (atlas, upload) = crate::asset::texture::upload(&self.ctx, m)?;
                    self.pending.push_back(Pending::upload(vec![upload]));
                    Some(Rc::new(atlas))
                };
                let page = Rc::new(Page {
                    meshes,
                    atlas,
                    bounds: update::bounds(m),
                });
                reused.insert(key, page.clone());
                page
            };
            let offset = next.materials.len();
            next.materials.extend_from_slice(&m.materials);
            if let Some(a) = &page.atlas
                && offset < next.materials.len()
            {
                textures.push((offset..next.materials.len(), a.clone()));
            }
            next.images += m.images.len();
            next.meshes += page.meshes.len();
            next.pages.push((page, offset));
        }
        if !textures.is_empty() {
            next.atlas = Some(Rc::new(self.atlas.with_segments(textures)?));
        }
        self.residency = Rc::new(next);
        Ok(())
    }
}

#[test]
fn eviction_preserves_neighbor_uploads_across_observer_views()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let ctx = NativeContext::new(
        if cfg!(feature = "dx12") {
            tileink::NativeBackend::Dx12
        } else if cfg!(feature = "vulkan") {
            tileink::NativeBackend::Vulkan
        } else {
            tileink::NativeBackend::Metal
        },
        &tileink::NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation: cfg!(feature = "vulkan")
                && std::env::var_os("TILEINK_TEST_VALIDATION").is_some(),
        },
    )?;
    let model = crate::sample();
    let mut gpu = Gpu::new(&ctx, &model)?;
    let mut observer = gpu.fork_view();
    let root = gpu.meshes[0].clone();
    let mut textured = crate::sample();
    textured.images.push(image::RgbaImage::new(8, 8).into());
    let right: SharedModel = textured.into();
    let mut frame = RenderFrame {
        segments: vec![crate::sample().into(), right.clone()].into(),
        ..Default::default()
    };
    gpu.sync_segments(&model, &frame, 0)?;
    observer.sync_observer(&gpu);
    let left = Rc::downgrade(&gpu.residency.pages[0].0);
    let survivor = gpu.residency.pages[1].0.clone();
    assert!(survivor.atlas.is_some());
    frame.segments = vec![right].into();
    gpu.sync_segments(&model, &frame, 0)?;
    observer.sync_observer(&gpu);
    assert!(left.upgrade().is_none());
    assert!(Rc::ptr_eq(&observer.residency.pages[0].0, &survivor));
    assert!(Rc::ptr_eq(&root, &gpu.meshes[0]));
    assert_eq!(gpu.residency.pages[0].1, model.materials.len());
    gpu.finish_frame()?;
    ctx.check_validation()?;
    Ok(())
}
