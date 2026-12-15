//! Tracked Metal textures can be attached directly. Standard retained
//! command buffers own each encoded resource until the command completes.
use super::super::graphics::Pass;
use super::{Metal, Object, Result, memory};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::*;
use std::{cell::OnceCell, time::Duration};

pub(crate) struct Geometry {
    vertex: Object<dyn MTLBuffer>,
    index: Object<dyn MTLBuffer>,
}

pub(crate) struct Surface {
    multisample: Option<Object<dyn MTLTexture>>,
    state: std::rc::Rc<Pipeline>,
    depth: Object<dyn MTLTexture>,
}
pub(crate) struct Pipeline {
    pso: Object<dyn MTLRenderPipelineState>,
    depth_state: Object<dyn MTLDepthStencilState>,
}

impl Metal {
    pub(crate) fn upload_geometry(&self, vertices: &[u8], indices: &[u8]) -> Result<Geometry> {
        Ok(Geometry {
            vertex: memory::upload(&self.device, vertices)?,
            index: memory::upload(&self.device, indices)?,
        })
    }
    pub(crate) fn supports_samples(&self, samples: u32) -> bool {
        self.device.supportsTextureSampleCount(samples as usize)
    }
    pub(crate) fn graphics_surface(
        &self,
        key: super::super::graphics::SurfaceKey,
        cache: &super::super::graphics::Pipelines,
    ) -> Result<Surface> {
        let super::super::graphics::SurfaceKey {
            size,
            blend,
            samples,
            program,
            hdr,
            ..
        } = key;
        if key.guides {
            return Err("DLSS guide attachments require a reconstruction device".into());
        }
        let format = if hdr {
            MTLPixelFormat::RGBA16Float
        } else {
            MTLPixelFormat::RGBA8Unorm
        };
        let device = &self.device;
        let samples = samples as usize;
        if !device.supportsTextureSampleCount(samples) {
            return Err("unsupported viewport sample count".into());
        }
        let state = cache.get(key, || {
            let slot = &cache.libraries[program as usize];
            if slot.get().is_none() {
                use super::super::graphics::Program;
                let source = if program != Program::Basic {
                    NSString::from_str(
                        &include_str!("../../../shaders/surface.metal")
                            .replace(
                                "/* BLOCKS */",
                                match program {
                                    Program::Blocks => {
                                        "#define HAS_BLOCKS 1\n#define FIXED_MATERIAL 1"
                                    }
                                    Program::GraphBlocks => "#define HAS_BLOCKS 1",
                                    Program::Surface => "#define FIXED_MATERIAL 1",
                                    _ => "",
                                },
                            )
                            .replace(
                                "/* LIGHTING */",
                                include_str!("../../../shaders/lighting.hlsli"),
                            )
                            .replace(
                                "/* BRDF */",
                                include_str!("../../../shaders/surface_brdf.hlsli"),
                            )
                            .replace(
                                "/* SURFACE */",
                                concat!(
                                    include_str!("../../../shaders/probe_visibility.hlsli"),
                                    "\n",
                                    include_str!("../../../shaders/surface.hlsli")
                                ),
                            )
                            .replace(
                                "/* CAMERA DEPTH */",
                                include_str!("../../../shaders/camera_depth.hlsli"),
                            )
                            .replace(
                                "/* SHADOWS */",
                                include_str!("../../../shaders/surface_shadow.hlsli"),
                            )
                            .replace(
                                "/* SUN RAYS */",
                                include_str!("../../../shaders/smrt.hlsli"),
                            )
                            .replace(
                                "/* PAGE BLEND */",
                                include_str!("../../../shaders/page_blend.hlsli"),
                            ),
                    )
                } else {
                    NSString::from_str(include_str!("../../../shaders/viewport.metal"))
                };
                let library = device.newLibraryWithSource_options_error(&source, None)?;
                let _ = slot.set(library);
            }
            let library = slot.get().ok_or("Metal shader library unavailable")?;
            let vs = library
                .newFunctionWithName(&NSString::from_str("vertex_main"))
                .ok_or("missing Metal vertex shader")?;
            let fs = library
                .newFunctionWithName(&NSString::from_str("fragment_main"))
                .ok_or("missing Metal fragment shader")?;
            let desc = MTLRenderPipelineDescriptor::new();
            desc.setRasterSampleCount(samples);
            desc.setVertexFunction(Some(&vs));
            desc.setFragmentFunction(Some(&fs));
            desc.setDepthAttachmentPixelFormat(MTLPixelFormat::Depth32Float);
            // SAFETY: Attachment zero is valid and the view size is device-validated.
            let color = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
            color.setPixelFormat(format);
            color.setBlendingEnabled(blend);
            color.setSourceRGBBlendFactor(MTLBlendFactor::One);
            color.setSourceAlphaBlendFactor(MTLBlendFactor::One);
            color.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            color.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            let pipeline = device.newRenderPipelineStateWithDescriptor_error(&desc)?;
            let state = MTLDepthStencilDescriptor::new();
            state.setDepthCompareFunction(MTLCompareFunction::Less);
            state.setDepthWriteEnabled(true);
            let depth_state = device
                .newDepthStencilStateWithDescriptor(&state)
                .ok_or("Metal depth state allocation failed")?;
            Ok(Pipeline {
                pso: pipeline,
                depth_state,
            })
        })?;
        let depth = MTLTextureDescriptor::new();
        depth.setTextureType(if samples > 1 {
            MTLTextureType::Type2DMultisample
        } else {
            MTLTextureType::Type2D
        });
        depth.setPixelFormat(MTLPixelFormat::Depth32Float);
        // SAFETY: Dimensions match the already allocated color target.
        unsafe {
            depth.setWidth(size[0] as usize);
            depth.setHeight(size[1] as usize);
            depth.setSampleCount(samples);
        }
        depth.setUsage(MTLTextureUsage::RenderTarget);
        depth.setStorageMode(MTLStorageMode::Private);
        let multisample = if samples > 1 {
            depth.setPixelFormat(format);
            let color = device
                .newTextureWithDescriptor(&depth)
                .ok_or("Metal multisample allocation failed")?;
            depth.setPixelFormat(MTLPixelFormat::Depth32Float);
            Some(color)
        } else {
            None
        };
        let depth = device
            .newTextureWithDescriptor(&depth)
            .ok_or("Metal depth texture allocation failed")?;
        Ok(Surface {
            multisample,
            state,
            depth,
        })
    }
}

pub(super) fn record<'a>(
    device: &ProtocolObject<dyn MTLDevice>,
    command: &ProtocolObject<dyn MTLCommandBuffer>,
    pass: &Pass,
    texture: impl Fn(usize) -> &'a ProtocolObject<dyn MTLTexture>,
) -> Result<()> {
    let surface = &pass.surface;
    let descriptor = MTLRenderPassDescriptor::new();
    let target = texture(pass.target.index());
    if !target.usage().contains(MTLTextureUsage::RenderTarget) {
        return Err("Metal viewport requires RenderTarget usage".into());
    }
    // SAFETY: Attachment zero is always available.
    let color = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
    if let Some(ms) = &surface.multisample {
        color.setTexture(Some(ms));
        color.setResolveTexture(Some(target));
        color.setStoreAction(MTLStoreAction::MultisampleResolve);
    } else {
        color.setTexture(Some(target));
        color.setStoreAction(MTLStoreAction::Store);
    }
    color.setLoadAction(MTLLoadAction::Clear);
    color.setClearColor(MTLClearColor {
        red: 0.,
        green: 0.,
        blue: 0.,
        alpha: 0.,
    });
    let depth = descriptor.depthAttachment();
    depth.setTexture(Some(&surface.depth));
    depth.setLoadAction(MTLLoadAction::Clear);
    depth.setClearDepth(1.);
    depth.setStoreAction(MTLStoreAction::DontCare);
    let instances = if pass.draws.is_empty() {
        None
    } else {
        Some(memory::upload(
            device,
            bytemuck::cast_slice(&pass.instances()?),
        )?)
    };
    let mut first = 0;
    let encoder = command
        .renderCommandEncoderWithDescriptor(&descriptor)
        .ok_or("Metal viewport encoder unavailable")?;
    encoder.setRenderPipelineState(&surface.state.pso);
    encoder.setDepthStencilState(Some(&surface.state.depth_state));
    for run in pass.runs() {
        // SAFETY: Each mesh run consumes a contiguous range of the instance
        // upload. The command buffer retains both vertex streams.
        unsafe {
            for (slot, id) in pass.textures(&run).enumerate() {
                if (7..=8).contains(&slot) {
                    encoder.setVertexTexture_atIndex(Some(texture(id.index())), slot - 7);
                } else {
                    encoder.setFragmentTexture_atIndex(Some(texture(id.index())), slot);
                }
            }
            if pass.lighting.is_some() {
                encoder.setFrontFacingWinding(MTLWinding::CounterClockwise);
            }
            for draws in run.meshes() {
                encoder.setVertexBuffer_offset_atIndex(Some(&draws[0].geometry.vertex), 0, 0);
                encoder.setVertexBuffer_offset_atIndex(
                    instances.as_deref(),
                    first * super::super::graphics::INSTANCE_BYTES,
                    1,
                );
                encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount(
                    MTLPrimitiveType::Triangle, draws[0].count as usize,MTLIndexType::UInt32,&draws[0].geometry.index,0,draws.len());
                first += draws.len();
            }
        }
    }
    encoder.endEncoding();
    Ok(())
}

#[derive(Default)]
pub(crate) struct Timer(OnceCell<Object<dyn MTLCommandBuffer>>);
impl Timer {
    pub(super) fn attach(&self, command: &Object<dyn MTLCommandBuffer>) -> Result<()> {
        self.0
            .set(command.clone())
            .map_err(|_| "duplicate Metal timing request".into())
    }
    pub(crate) fn elapsed(&self) -> Result<Duration> {
        let command = self.0.get().ok_or("missing Metal timing command")?;
        Ok(Duration::try_from_secs_f64(
            command.GPUEndTime() - command.GPUStartTime(),
        )?)
    }
}
