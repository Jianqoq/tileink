//! Owned, API-neutral resources and ordered GPU workloads. Native adapters upload
//! each buffer once and keep intermediates on the GPU. Metal lowers fine drawing
//! to a TBDR render pass; preparation and filters remain compute workloads.
use super::Result;
use crate::native::shaders::{Binding, BindingKind, NativeShaderArtifact};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_BATCH: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ResourceId {
    owner: u64,
    index: usize,
}
impl ResourceId {
    pub const fn index(self) -> usize {
        self.index
    }
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[path = "compute/pipelines.rs"]
mod pipelines;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) use pipelines::{Prepared, retain_pipeline};
#[path = "compute/filter_tiles.rs"]
mod filter_tiles;
#[path = "compute/persistent.rs"]
mod persistent;
#[path = "compute/shader_resources.rs"]
mod shader_resources;
#[path = "compute/surfaces.rs"]
mod surfaces;
pub(crate) use surfaces::SurfacePool;
#[path = "compute/resource.rs"]
mod resource;
#[path = "compute/uniforms.rs"]
pub(crate) mod uniforms;
pub use resource::{Resource, SamplerFilter, Texture};
pub struct Pass {
    #[cfg(feature = "dx12")]
    pub omm_key: Option<String>,
    #[cfg(feature = "vulkan")]
    pub partition_key: Option<String>,
    pub initialization: Option<ResourceId>,
    pub(crate) dispatch_args: Option<(ResourceId, u64)>,
    pub shader: &'static NativeShaderArtifact,
    pub(crate) native_source: Option<std::rc::Rc<super::program_shader::NativeSource>>,
    pub bindings: Vec<(Binding, ResourceId)>,
    pub grid: [u32; 3],
}
impl Pass {
    pub(crate) fn artifact(&self) -> crate::native::shaders::ShaderArtifact<'_> {
        let mut artifact = *self.shader;
        if let Some(source) = &self.native_source {
            artifact.entry = &source.entry;
            artifact.bindings = &source.bindings;
            artifact.workgroup = source.workgroup;
            #[cfg(feature = "metal")]
            {
                artifact.uniforms = if source
                    .bindings
                    .iter()
                    .any(|b| b.slot == 0 && b.kind == BindingKind::Uniform && source.config)
                {
                    super::program_shader::config_layout()
                } else {
                    &[]
                };
            }
        }
        artifact
    }
    pub(crate) fn key(&self) -> &str {
        #[cfg(feature = "dx12")]
        if let Some(key) = &self.omm_key {
            return key;
        }
        #[cfg(feature = "vulkan")]
        if let Some(key) = &self.partition_key {
            return key;
        }
        self.native_source
            .as_ref()
            .map_or(self.shader.entry, |source| source.key.as_str())
    }
    pub(crate) fn entry(&self) -> &str {
        self.native_source
            .as_ref()
            .map_or(self.shader.entry, |s| &s.entry)
    }
}
/// Only the procedural sky can overlap the immediately preceding ocean
/// pass. Neither job consumes the other's output. Older pending users may
/// still sample the previous sky, so a busy queue falls back to serial.
#[derive(Default)]
pub(crate) struct Overlap {
    pub(crate) after_ocean: bool,
    pub(crate) submitted: std::cell::Cell<bool>,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl Overlap {
    pub(crate) const fn eligible(&self, pending: usize) -> bool {
        self.after_ocean && pending == 1
    }
}
#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn independent_sky_cannot_overtake_a_previous_frame() {
    let mut overlap = Overlap::default();
    assert!(!overlap.eligible(1));
    overlap.after_ocean = true;
    assert!(!overlap.eligible(0));
    assert!(overlap.eligible(1));
    assert!(!overlap.eligible(2));
}

pub struct ComputeBatch {
    pub(crate) overlap: Overlap,
    pub(crate) reconstructions: Vec<super::reconstruction::Pass>,
    /// Optional persistent pair of GPU ticks, resolved after the last dispatch.
    /// Only the adaptive sampler sets it, to a dedicated 16-byte buffer.
    pub(in crate::native) clock_output: Option<ResourceId>,
    pub(crate) timer: std::cell::OnceCell<std::rc::Rc<super::Timer>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) profile: std::cell::OnceCell<std::rc::Rc<super::profile::Capture>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) profile_groups: Vec<(usize, &'static str)>,
    pub(crate) graphics: Option<std::rc::Rc<super::graphics::Pass>>,
    pub(crate) synchronization: Option<(ResourceId, crate::native::interop::Synchronization)>,
    accepted: std::rc::Rc<std::cell::Cell<bool>>,
    surface_pool: Option<std::rc::Rc<std::cell::RefCell<SurfacePool>>>,
    owner: u64,
    resources: Vec<Resource>,
    imports: rustc_hash::FxHashMap<u64, ResourceId>,
    passes: Vec<Pass>,
    // Compile-only descriptors never enter the command stream or own resources.
    pub(super) preloads: Vec<Pass>,
    commands: Vec<Command>,
    outputs: Vec<ResourceId>,
    filter_tile_cache: rustc_hash::FxHashMap<Vec<u32>, filter_tiles::CachedFilterTiles>,
}
impl ComputeBatch {
    pub(crate) fn has_shader_writer(&self, target: ResourceId) -> bool {
        self.passes.iter().any(|pass| {
            pass.bindings
                .iter()
                .any(|(binding, resource)| *resource == target && binding.kind.writable())
        })
    }

    pub(crate) fn acceptance(&self) -> std::rc::Rc<std::cell::Cell<bool>> {
        std::rc::Rc::clone(&self.accepted)
    }

    #[allow(
        clippy::expect_used,
        reason = "Exhausting batch identities must fail rather than alias live resource ownership"
    )]
    pub fn new() -> Self {
        let owner = NEXT_BATCH
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("native batch identity exhausted");
        Self {
            synchronization: None,
            reconstructions: Vec::new(),
            clock_output: None,
            timer: std::cell::OnceCell::new(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            profile: std::cell::OnceCell::new(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            profile_groups: Vec::new(),
            graphics: None,
            overlap: Overlap::default(),
            accepted: std::rc::Rc::new(std::cell::Cell::new(false)),
            surface_pool: None,
            owner,
            resources: Vec::new(),
            imports: rustc_hash::FxHashMap::default(),
            passes: Vec::new(),
            preloads: Vec::new(),
            commands: Vec::new(),
            outputs: Vec::new(),
            filter_tile_cache: HashMap::default(),
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) fn begin_profile_group(&mut self, name: &'static str) {
        self.profile_groups.push((self.commands.len(), name));
    }
    pub(in crate::native) fn acceleration(&mut self, map: &super::ray::Acceleration) -> ResourceId {
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources.push(Resource::Acceleration(map.clone()));
        id
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn build_scene(
        &mut self,
        id: ResourceId,
        input: Option<ResourceId>,
        positions: Vec<ResourceId>,
    ) {
        self.commands
            .push(Command::BuildScene(id, input, positions));
    }
    pub fn buffer(&mut self, bytes: Vec<u8>) -> Result<ResourceId> {
        self.push_buffer(Resource::Buffer(bytes))
    }
    /// Only for private pipelines whose outputs never expose unwritten bytes.
    pub(crate) fn scratch(&mut self, len: usize) -> Result<ResourceId> {
        self.push_buffer(Resource::Scratch(len))
    }
    fn push_buffer(&mut self, resource: Resource) -> Result<ResourceId> {
        let len = resource.byte_len();
        if len == 0 || !len.is_multiple_of(4) || len > u32::MAX as usize {
            return Err("invalid native compute buffer size/alignment".into());
        }
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources.push(resource);
        Ok(id)
    }
    /// Descriptor tables reference owned images; they neither copy texels nor own a second GPU allocation.
    pub fn texture_table(&mut self, images: &[ResourceId]) -> Result<ResourceId> {
        if images.is_empty() || images.len() > u32::MAX as usize {
            return Err("invalid native texture table length".into());
        }
        for &image in images {
            self.size(image)?;
            if !matches!(&self.resources[image.index], Resource::Texture(texture) if !texture.array)
            {
                return Err("texture tables require owned 2D images".into());
            }
        }
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources.push(Resource::TextureTable(images.to_vec()));
        Ok(id)
    }
    pub(in crate::native) fn float_table(
        &mut self,
        size: [u32; 2],
        bytes: Vec<u8>,
    ) -> Result<ResourceId> {
        let texture = Texture::with_format(
            size,
            1,
            false,
            crate::ShaderTextureFormat::Rgba32Float,
            bytes.into(),
        )?;
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources.push(Resource::Texture(texture));
        Ok(id)
    }
    pub fn texture_rgba8(&mut self, size: [u32; 2], bytes: Vec<u8>) -> Result<ResourceId> {
        self.texture(size, 1, false, bytes.into())
    }
    pub fn texture_array_rgba8(&mut self, size: [u32; 3], bytes: Vec<u8>) -> Result<ResourceId> {
        self.texture([size[0], size[1]], size[2], true, bytes.into())
    }
    pub(crate) fn texture_pixels(
        &mut self,
        size: [u32; 3],
        array: bool,
        pixels: std::rc::Rc<Vec<u32>>,
    ) -> Result<ResourceId> {
        self.texture(
            [size[0], size[1]],
            size[2],
            array,
            resource::UploadBytes::Words(pixels),
        )
    }
    fn texture(
        &mut self,
        size: [u32; 2],
        layers: u32,
        array: bool,
        bytes: resource::UploadBytes,
    ) -> Result<ResourceId> {
        let texture = Texture::new(size, layers, array, bytes)?;
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources.push(Resource::Texture(texture));
        Ok(id)
    }
    /// Record a descriptor; native sampler allocation happens during submission.
    pub fn sampler(&mut self, filter: SamplerFilter) -> ResourceId {
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources.push(Resource::Sampler(filter));
        id
    }
    pub fn size(&self, id: ResourceId) -> Result<usize> {
        if id.owner != self.owner {
            return Err("resource belongs to another compute batch".into());
        }
        self.resources
            .get(id.index)
            .map(Resource::byte_len)
            .ok_or_else(|| "invalid compute resource".into())
    }
    /// # Safety
    /// The stage encoder must validate data-dependent indices, write ownership
    /// and barrier-uniform control flow for this kernel. This method additionally
    /// rejects invalid handles, binding layouts, physical sizes and launch grids.
    pub unsafe fn dispatch(
        &mut self,
        entry: &str,
        bindings: &[(u32, ResourceId)],
        grid: [u32; 3],
    ) -> Result<()> {
        let shader = crate::NATIVE_SHADER_ARTIFACTS
            .iter()
            .find(|a| a.entry == entry && !a.bindings.is_empty())
            .ok_or_else(|| format!("unknown native compute program: {entry}"))?;
        self.dispatch_with_shader(shader, None, bindings, grid)
    }
    pub(crate) fn dispatch_with_shader(
        &mut self,
        shader: &'static NativeShaderArtifact,
        native_source: Option<std::rc::Rc<super::program_shader::NativeSource>>,
        bindings: &[(u32, ResourceId)],
        grid: [u32; 3],
    ) -> Result<()> {
        if grid.iter().any(|n| *n > 65535)
            || grid.iter().map(|v| u64::from(*v)).product::<u64>() > u64::from(u32::MAX)
        {
            return Err("native compute dispatch exceeds dimensions/addressing".into());
        }
        let layout = native_source
            .as_ref()
            .map_or(shader.bindings, |s| s.bindings.as_slice());
        let expected: Vec<_> = layout.iter().filter(|b| !b.internal).collect();
        if bindings.len() != expected.len() {
            return Err("native compute binding count mismatch".into());
        }
        let mut ordered = Vec::new();
        for &binding in expected {
            let mut matches = bindings.iter().filter(|(slot, _)| *slot == binding.slot);
            let id = matches.next().ok_or("missing native compute binding")?.1;
            let size = self.size(id)?;
            if matches.next().is_some()
                || (binding.kind != BindingKind::TextureTable && size < binding.size as usize)
            {
                return Err("duplicate or undersized native compute binding".into());
            }
            if binding.kind == BindingKind::Write
                && binding.size > 4
                && !size.is_multiple_of(binding.size as usize)
            {
                return Err("structured buffer is not a whole number of records".into());
            }
            if binding.kind == BindingKind::TextureTable {
                if !matches!(&self.resources[id.index], Resource::TextureTable(images) if images.len() == binding.count as usize)
                {
                    return Err("native texture table descriptor count mismatch".into());
                }
            } else {
                if matches!(&self.resources[id.index], Resource::TextureTable(_)) {
                    return Err("unexpected native texture table".into());
                }
                let mesh_table = binding.kind == BindingKind::Read && binding.count > 1;
                if mesh_table
                    && !matches!(&self.resources[id.index],Resource::Acceleration(a) if super::ray::fits_mesh_table(a.meshes,binding.count))
                {
                    return Err("ray mesh descriptor capacity exceeded".into());
                }
                if (binding.kind == BindingKind::Acceleration || mesh_table)
                    != matches!(self.resources[id.index], Resource::Acceleration(_))
                {
                    return Err("native acceleration structure kind mismatch".into());
                }
                if (binding.kind == BindingKind::Sampler)
                    != matches!(self.resources[id.index], Resource::Sampler(_))
                {
                    return Err("native compute sampler kind mismatch".into());
                }
                let texture_binding = matches!(
                    binding.kind,
                    BindingKind::Texture
                        | BindingKind::TextureWrite
                        | BindingKind::TextureReadWrite
                        | BindingKind::TextureArray
                );
                if texture_binding != matches!(self.resources[id.index], Resource::Texture(_)) {
                    return Err("native compute resource kind mismatch".into());
                }
                if let Resource::Texture(texture) = &self.resources[id.index]
                    && texture.array != (binding.kind == BindingKind::TextureArray)
                {
                    return Err("native compute texture view dimension mismatch".into());
                }
                if let Resource::Texture(texture) = &self.resources[id.index]
                    && matches!(
                        binding.kind,
                        BindingKind::TextureWrite | BindingKind::TextureReadWrite
                    )
                    && texture.format.bytes_per_pixel() != binding.size as usize
                {
                    return Err("native writable texture format mismatch".into());
                }
            }
            if ordered
                .iter()
                .any(|(other, other_id): &(Binding, ResourceId)| {
                    let images = match &self.resources[id.index] {
                        Resource::TextureTable(images) => images.as_slice(),
                        _ => std::slice::from_ref(&id),
                    };
                    let other_images = match &self.resources[other_id.index] {
                        Resource::TextureTable(images) => images.as_slice(),
                        _ => std::slice::from_ref(other_id),
                    };
                    (binding.kind.writable() || other.kind.writable())
                        && images.iter().any(|image| other_images.contains(image))
                })
            {
                return Err("aliased native writable bindings".into());
            }
            ordered.push((binding, id));
        }
        if grid.contains(&0) {
            return Ok(());
        }
        self.commands.push(Command::Dispatch(self.passes.len()));
        #[cfg(any(feature = "vulkan", feature = "dx12"))]
        let accel_variant = |prefix: &str, enabled: fn(&super::ray::Acceleration) -> bool| {
            let uses_variant = ordered.iter().any(|(binding, id)| {
                binding.kind == BindingKind::Acceleration
                    && matches!(&self.resources[id.index], Resource::Acceleration(m) if enabled(m))
            });
            uses_variant.then(|| {
                let key = native_source
                    .as_ref()
                    .map_or(shader.entry, |s| s.key.as_str());
                format!("{prefix}/{key}")
            })
        };
        #[cfg(feature = "vulkan")]
        let partition_key = accel_variant("ptlas", |m| m.partition.is_some());
        #[cfg(feature = "dx12")]
        let omm_key = accel_variant("omm", |m| m.native.has_omm);
        self.passes.push(Pass {
            #[cfg(feature = "dx12")]
            omm_key,
            #[cfg(feature = "vulkan")]
            partition_key,
            initialization: None,
            dispatch_args: None,
            shader,
            native_source,
            bindings: ordered,
            grid,
        });
        Ok(())
    }
    /// Restricted to internal producers. Argument storage must be populated by
    /// an earlier compute pass, never a packed uniform or a simultaneous UAV.
    pub(in crate::native) fn indirect(&mut self, id: ResourceId, offset: u64) -> Result<()> {
        if !offset.is_multiple_of(4)
            || offset
                .checked_add(12)
                .is_none_or(|end| end > self.size(id).unwrap_or(0) as u64)
            || !matches!(self.resources[id.index], Resource::Scratch(_))
        {
            return Err("invalid indirect dispatch range".into());
        }
        let (last, prior) = self
            .passes
            .split_last_mut()
            .ok_or("missing indirect consumer")?;
        if last.bindings.iter().any(|(_, r)| *r == id)
            || last.dispatch_args.is_some()
            || !prior.iter().any(|p| {
                p.bindings
                    .iter()
                    .any(|(b, r)| *r == id && b.kind.writable())
            })
        {
            return Err("missing or aliased dispatch producer".into());
        }
        last.dispatch_args = Some((id, offset));
        Ok(())
    }
    pub fn readback(&mut self, id: ResourceId) -> Result<usize> {
        self.size(id)?;
        if matches!(
            self.resources[id.index],
            Resource::Sampler(_) | Resource::TextureTable(_) | Resource::Acceleration(_)
        ) {
            return Err("descriptor-only resources have no byte readback".into());
        }
        if let Some(index) = self.outputs.iter().position(|old| *old == id) {
            return Ok(index);
        }
        let index = self.outputs.len();
        self.outputs.push(id);
        Ok(index)
    }
    pub fn resources(&self) -> &[Resource] {
        &self.resources
    }

    pub fn passes(&self) -> &[Pass] {
        &self.passes
    }
    pub fn outputs(&self) -> &[ResourceId] {
        &self.outputs
    }
}
#[cfg(test)]
#[path = "tests/compute.rs"]
mod tests;

#[path = "compute/copy.rs"]
mod copy;
pub use copy::{Command, TextureCopy};

#[path = "compute/buffers.rs"]
mod buffers;
pub use buffers::BufferUpload;
pub(in crate::native) use buffers::PrivateScratch;

#[path = "compute/image_storage.rs"]
mod image_storage;

impl ComputeBatch {
    pub(crate) fn synchronize_target(
        &mut self,
        texture: &crate::NativeTexture,
        synchronization: crate::native::interop::Synchronization,
    ) -> Result<()> {
        let target = self.import_texture(texture)?;
        self.synchronization = Some((target, synchronization));
        Ok(())
    }
}
