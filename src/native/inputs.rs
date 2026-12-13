//! Per-renderer bindings. A texture can change while both its placement
//! and the retained scene version stay fixed. Only consume damage on success.
use super::{NativeContext, NativeError, NativeTexture, runtime::texture::Allocation};
use crate::ImageKey;
use crate::shared::image_resource::{
    ImageResourceId, ImageResourceStore, ImageSource, ViewportFrame,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;

/// How the host publishes changes to a premultiplied sRGB Canvas input.
/// These values describe pixels only. They never signal GPU completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureContent {
    /// All writes go through this Tileink context.
    Tracked,
    /// Rebind with a different value after each external update. Tileink
    /// queue writes are detected independently of this version.
    External(u64),
    /// The producer has no reliable version. Damage every frame.
    Volatile,
}

struct Binding {
    texture: NativeTexture,
    content: TextureContent,
    accepted: Option<(TextureContent, u64)>,
}
impl Binding {
    fn stamp(&self) -> (TextureContent, u64) {
        (self.content, self.texture.state.content_version.get())
    }
}

#[derive(Default)]
pub(crate) struct TextureInputs {
    bound: FxHashMap<ImageKey, Binding>,
    viewports: FxHashMap<ImageKey, (std::rc::Weak<ViewportFrame>, NativeTexture)>,
    changed: FxHashSet<ImageKey>,
}

impl NativeTexture {
    // Separate imports of the same host object may have different State owners.
    pub(crate) fn aliases(&self, other: &Self) -> bool {
        self.allocation_id() == other.allocation_id()
    }

    // Only compare live handles from the same device. Independent wrapper
    // states for the same native object must not bypass feedback checks.
    pub(crate) fn allocation_id(&self) -> u64 {
        match &self.state.allocation {
            #[cfg(feature = "dx12")]
            Allocation::Dx12(a) => windows::core::Interface::as_raw(&a.resource) as usize as u64,
            #[cfg(feature = "vulkan")]
            Allocation::Vulkan(a) => ash::vk::Handle::as_raw(a.image),
            #[cfg(feature = "metal")]
            Allocation::Metal(a) => (&raw const **a).cast::<()>() as usize as u64,
        }
    }
}

impl TextureInputs {
    pub(crate) fn bind(
        &mut self,
        context: &NativeContext,
        key: ImageKey,
        texture: &NativeTexture,
        content: TextureContent,
    ) -> Result<(), NativeError> {
        if !context.adapter.same_device(&texture.context.adapter) {
            return Err(NativeError::Recording(
                "Canvas input belongs to another context".into(),
            ));
        }
        if texture.array
            || texture.layers != 1
            || texture.format != crate::ShaderTextureFormat::Rgba8Unorm
        {
            return Err(NativeError::Recording(
                "Canvas input requires a 2D RGBA8 UNORM texture".into(),
            ));
        }
        if let Some(previous) = self.bound.get_mut(&key) {
            if Rc::ptr_eq(&previous.texture.state, &texture.state) {
                previous.content = content;
                return Ok(());
            }
        } else if self.bound.len() >= crate::shared::image_resource::MAX_IMAGE_RESOURCE_TEXTURES {
            return Err(NativeError::Recording(
                "Canvas texture table is full".into(),
            ));
        }
        if self.bound.iter().any(|(&other, b)| {
            other != key
                && !Rc::ptr_eq(&texture.state, &b.texture.state)
                && texture.aliases(&b.texture)
        }) {
            return Err(NativeError::Recording(
                "bind clones of one host texture import".into(),
            ));
        }
        self.bound.insert(
            key,
            Binding {
                texture: texture.clone(),
                content,
                accepted: None,
            },
        );
        Ok(())
    }

    pub(crate) fn texture(&self, id: ImageResourceId) -> Result<&NativeTexture, &'static str> {
        match id {
            ImageResourceId::Scene(key) => self.viewports.get(&key).map(|(_, t)| t),
            ImageResourceId::Renderer(key) => self.bound.get(&key).map(|binding| &binding.texture),
        }
        .ok_or("missing Canvas texture input")
    }

    // Scene image keys are allocation identities. Keep a weak reference while
    // cached so that a newly recorded frame cannot reuse a stale key.
    pub(crate) fn prepare_viewports(
        &mut self,
        context: &NativeContext,
        images: &ImageResourceStore,
        target: &NativeTexture,
        external: Option<&NativeTexture>,
    ) -> Result<(), NativeError> {
        self.viewports.retain(|key, _| images.contains(*key));
        for (key, image) in images.iter() {
            let ImageSource::Viewport(frame) = image else {
                continue;
            };
            if !self.viewports.contains_key(&key) {
                if self.viewports.len() + self.bound.len()
                    >= crate::shared::image_resource::MAX_IMAGE_RESOURCE_TEXTURES
                {
                    return Err(NativeError::Recording(
                        "Canvas texture table is full".into(),
                    ));
                }
                let t = (frame.render)(context)?;
                if !context.adapter.same_device(&t.context.adapter)
                    || t.array
                    || t.layers != 1
                    || t.format != crate::ShaderTextureFormat::Rgba8Unorm
                    || t.size() != frame.size
                    || !t.state.initialized.get()
                    || self.viewports.values().any(|(_, other)| t.aliases(other))
                {
                    return Err(NativeError::Recording(
                        "invalid or aliased viewport texture".into(),
                    ));
                }
                self.viewports.insert(key, (Rc::downgrade(frame), t));
            }
            let input = &self.viewports[&key].1;
            if input.aliases(target) || external.is_some_and(|dest| input.aliases(dest)) {
                return Err(NativeError::Recording(
                    "viewport aliases output texture".into(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn remove(&mut self, key: ImageKey) -> bool {
        if self.bound.remove(&key).is_none() {
            return false;
        }
        self.changed.insert(key);
        true
    }

    pub(crate) fn validate_target(
        &self,
        target: Option<&NativeTexture>,
    ) -> Result<(), NativeError> {
        for b in self.bound.values() {
            if target.is_some_and(|t| b.texture.aliases(t)) {
                return Err(NativeError::Recording(
                    "Canvas input aliases output texture".into(),
                ));
            }
        }
        Ok(())
    }
    // A viewport producer may also update a tracked Canvas binding. Read
    // versions after all callbacks, before committing retained damage.
    pub(crate) fn refresh_bindings(&mut self) {
        for (&key, b) in &self.bound {
            if b.content == TextureContent::Volatile || b.accepted != Some(b.stamp()) {
                self.changed.insert(key);
                // A host write changes storage, including every other key
                // bound to this allocation. Queue writes already share a stamp.
                if b.content != TextureContent::Tracked {
                    self.changed
                        .extend(self.bound.iter().filter_map(|(&other, alias)| {
                            Rc::ptr_eq(&alias.texture.state, &b.texture.state).then_some(other)
                        }));
                }
            }
        }
    }
    pub(crate) const fn changed(&self) -> &FxHashSet<ImageKey> {
        &self.changed
    }
    pub(crate) fn commit(&mut self) {
        for key in self.changed.drain() {
            if let Some(binding) = self.bound.get_mut(&key) {
                binding.accepted = Some(binding.stamp());
            }
        }
    }
}
