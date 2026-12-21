//! A pose keeps one identity while its producer switches between raster
//! texels and native build vertices. No device or queue is owned here.
use super::{buffer, texture};
use crate::{NativeContext, NativeError, NativeTexture, ShaderTextureFormat};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use std::rc::Weak;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(in crate::native) struct Storage {
    pub size: [u32; 2],
    pub version: Cell<u64>,
    atlas: RefCell<Option<Rc<texture::State>>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    vertices: RefCell<Weak<buffer::State>>,
    // A texture producer or a raster-only stream must not pin the BLAS input
    // after the last query is gone. Only a direct write owns its contents.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    current: RefCell<Option<Rc<buffer::State>>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    raster_read: Cell<bool>,
}

impl Storage {
    pub fn new(image: NativeTexture) -> Self {
        Self {
            size: image.size,
            version: Cell::new(0),
            atlas: RefCell::new(Some(image.state)),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            vertices: RefCell::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            current: RefCell::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            raster_read: Cell::new(false),
        }
    }

    pub fn atlas(&self) -> Option<Rc<texture::State>> {
        self.atlas.borrow().clone()
    }

    /// Get a write target. A buffer-only pose does not need an atlas until
    /// an actual reader requests texels or a texture producer takes over.
    pub fn target(&self, ctx: &NativeContext) -> Result<NativeTexture, NativeError> {
        let format = ShaderTextureFormat::Rgba32Float;
        if let Some(state) = self.atlas() {
            return Ok(NativeTexture {
                state,
                context: ctx.clone(),
                size: self.size,
                format,
                layers: 1,
                array: false,
            });
        }
        let image = ctx.create_texture_format(self.size, 1, false, format)?;
        self.atlas.replace(Some(Rc::clone(&image.state)));
        Ok(image)
    }

    pub fn destination(&self, ctx: &NativeContext) -> Option<buffer::Buffer> {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if !self.raster_read.get() {
            return self
                .vertices
                .borrow()
                .upgrade()
                .map(|state| buffer::Buffer {
                    state,
                    adapter: ctx.adapter.clone(),
                });
        }
        #[cfg(feature = "metal")]
        let _ = ctx;
        None
    }

    pub fn current(&self, ctx: &NativeContext) -> Option<buffer::Buffer> {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            self.current.borrow().clone().map(|state| buffer::Buffer {
                state,
                adapter: ctx.adapter.clone(),
            })
        }
        #[cfg(feature = "metal")]
        {
            let _ = ctx;
            None
        }
    }

    /// Publish only after the complete producer batch has been accepted.
    /// A texture writer never needs to retain an old linear pose, or vice versa.
    pub fn publish(&self, vertices: Option<buffer::Buffer>) {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            if let Some(v) = &vertices {
                debug_assert!(v.state.initialized.get());
                self.atlas.take();
            }
            self.current.replace(vertices.map(|v| v.state));
            self.raster_read.set(false);
        }
        #[cfg(feature = "metal")]
        debug_assert!(vertices.is_none());
        self.version.set(self.version.get().wrapping_add(1));
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Storage {
    /// All cuts retain the same device address for the lifetime of their
    /// native descriptors, including across a switch of producer.
    pub fn acquire(
        &self,
        allocate: impl FnOnce() -> super::Result<buffer::Allocation>,
    ) -> super::Result<Rc<buffer::State>> {
        if let Some(state) = self.vertices.borrow().upgrade() {
            return Ok(state);
        }
        let state = Rc::new(buffer::State {
            allocation: allocate()?,
            size: self.size[0] * self.size[1] * 16,
            initialized: Cell::new(false),
        });
        self.vertices.replace(Rc::downgrade(&state));
        Ok(state)
    }
    pub fn mark_raster_read(&self) {
        self.raster_read.set(true);
    }

    pub fn direct(&self) -> bool {
        self.current.borrow().is_some()
    }
}
