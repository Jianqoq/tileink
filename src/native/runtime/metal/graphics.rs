//! Tracked Metal textures can be attached directly. Standard retained
//! command buffers own each encoded resource until the command completes.
use super::super::graphics::Pass;
use super::{Metal, Object, Result, memory};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::*;
use std::{cell::OnceCell, ptr::NonNull, time::Duration};

pub(crate) struct Geometry {
    vertex: Object<dyn MTLBuffer>,
    index: Object<dyn MTLBuffer>,
}

pub(crate) struct Surface {
    multisample: Option<Object<dyn MTLTexture>>,
    pipeline: Object<dyn MTLRenderPipelineState>,
    depth_state: Object<dyn MTLDepthStencilState>,
    depth: Object<dyn MTLTexture>,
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
    ) -> Result<Surface> {
        let super::super::graphics::SurfaceKey {
            size,
            blend,
            samples,
            pbr,
            hdr,
        } = key;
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
        let source = if pbr {
            NSString::from_str(
                &include_str!("../../../shaders/surface.metal")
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
                        include_str!("../../../shaders/surface.hlsli"),
                    ),
            )
        } else {
            NSString::from_str(include_str!("../../../shaders/viewport.metal"))
        };
        let library = device.newLibraryWithSource_options_error(&source, None)?;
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
            pipeline,
            depth_state,
            depth,
        })
    }
}

pub(super) fn record<'a>(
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
    let encoder = command
        .renderCommandEncoderWithDescriptor(&descriptor)
        .ok_or("Metal viewport encoder unavailable")?;
    encoder.setRenderPipelineState(&surface.pipeline);
    encoder.setDepthStencilState(Some(&surface.depth_state));
    for run in pass.runs() {
        // SAFETY: Vertex and index ranges were checked at upload. Metal copies
        // all 128 bytes of the draw block before returning from each call.
        unsafe {
            for (slot, id) in pass.textures(run.texture).enumerate() {
                encoder.setFragmentTexture_atIndex(Some(texture(id.index())), slot);
            }
            if pass.lighting.is_some() {
                encoder.setFrontFacingWinding(MTLWinding::CounterClockwise);
            }
            for draws in run.meshes() {
                encoder.setVertexBuffer_offset_atIndex(Some(&draws[0].geometry.vertex), 0, 0);
                for draw in draws {
                    let data = NonNull::from(&draw.constants).cast();
                    encoder.setVertexBytes_length_atIndex(data, 128, 1);
                    encoder.setFragmentBytes_length_atIndex(data, 128, 1);
                    encoder
                        .drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset(
                            MTLPrimitiveType::Triangle,
                            draw.count as usize,
                            MTLIndexType::UInt32,
                            &draw.geometry.index,
                            0,
                        );
                }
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
