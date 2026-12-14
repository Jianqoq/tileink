//! Metal acceleration structures use the same mesh and placement order as
//! the software hierarchy. Tracked resources and separate encoders order the
//! bottom-level builds, the instance build and subsequent ray queries.
use super::{Metal, Object, Result, memory};
use crate::native::runtime::ray::Build;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::NSArray;
use objc2_metal::*;

struct Level {
    descriptor: Retained<MTLAccelerationStructureDescriptor>,
    structure: Object<dyn MTLAccelerationStructure>,
}
pub(crate) struct Storage {
    top: Level,
    bottom: Vec<Level>,
    scratch: Object<dyn MTLBuffer>,
}
impl Metal {
    pub(in crate::native::runtime) fn ray_queries(&self) -> bool {
        self.device.supportsRaytracing()
    }
    pub(in crate::native::runtime) fn acceleration(&self, data: &Build) -> Result<Storage> {
        let device = &*self.device;
        let vertices = memory::upload(device, bytemuck::cast_slice(&data.vertices))?;
        let mut max_scratch = 0;
        let mut level = |descriptor: Retained<MTLAccelerationStructureDescriptor>| -> Result<_> {
            let sizes = device.accelerationStructureSizesWithDescriptor(&descriptor);
            max_scratch = max_scratch.max(sizes.buildScratchBufferSize);
            let structure = device
                .newAccelerationStructureWithSize(sizes.accelerationStructureSize)
                .ok_or("Metal acceleration allocation failed")?;
            Ok(Level {
                descriptor,
                structure,
            })
        };
        let mut bottom = Vec::new();
        for range in &data.meshes {
            let triangles = MTLAccelerationStructureTriangleGeometryDescriptor::new();
            triangles.setVertexBuffer(Some(&vertices));
            // SAFETY: each range indexes the validated packed position array.
            unsafe {
                triangles.setVertexBufferOffset(range.start as usize * 12);
            }
            triangles.setVertexStride(12);
            triangles.setVertexFormat(MTLAttributeFormat::Float3);
            triangles.setTriangleCount(range.len() / 3);
            triangles.setOpaque(true);
            let descriptor = MTLPrimitiveAccelerationStructureDescriptor::new();
            let entries =
                NSArray::<MTLAccelerationStructureGeometryDescriptor>::from_slice(&[&triangles]);
            descriptor.setGeometryDescriptors(Some(&entries));
            bottom.push(level(descriptor.into_super())?);
        }
        // MTLAccelerationStructureInstanceDescriptor uses packed column-major
        // float4x3 followed by options, mask, intersection offset and BLAS id.
        let packed = data
            .instances
            .iter()
            .map(|p| {
                let mut words = [0u32; 16];
                for col in 0..4 {
                    for row in 0..3 {
                        words[3 * col + row] = p.transform[row][col].to_bits();
                    }
                }
                words[13] = 255;
                words[15] = p.mesh as u32;
                words
            })
            .collect::<Vec<_>>();
        let buffer = memory::upload(device, bytemuck::cast_slice(&packed))?;
        let array = NSArray::from_slice(&bottom.iter().map(|l| &*l.structure).collect::<Vec<_>>());
        let descriptor = MTLInstanceAccelerationStructureDescriptor::new();
        descriptor.setInstancedAccelerationStructures(Some(&array));
        descriptor.setInstanceDescriptorBuffer(Some(&buffer));
        descriptor.setInstanceCount(packed.len());
        let top = level(descriptor.into_super())?;
        let scratch = memory::buffer(
            device,
            max_scratch.max(1),
            MTLResourceOptions::StorageModePrivate,
        )?;
        Ok(Storage {
            top,
            bottom,
            scratch,
        })
    }
}
impl Storage {
    pub(super) fn record(&self, command: &ProtocolObject<dyn MTLCommandBuffer>) -> Result<()> {
        for level in self.bottom.iter().chain([&self.top]) {
            let encoder = command
                .accelerationStructureCommandEncoder()
                .ok_or("Metal AS encoder unavailable")?;
            // SAFETY: all input and output resources are retained by the
            // submitted frame, with a scratch range sized for the largest build.
            encoder.buildAccelerationStructure_descriptor_scratchBuffer_scratchBufferOffset(
                &level.structure,
                &level.descriptor,
                &self.scratch,
                0,
            );
            encoder.endEncoding();
        }
        Ok(())
    }
    pub(super) fn bind(&self, encoder: &ProtocolObject<dyn MTLComputeCommandEncoder>, slot: usize) {
        for level in &self.bottom {
            encoder.useResource_usage(
                ProtocolObject::from_ref(&*level.structure),
                MTLResourceUsage::Read,
            );
        }
        // SAFETY: the slot was checked against reflected Metal arguments.
        unsafe {
            encoder.setAccelerationStructure_atBufferIndex(Some(&self.top.structure), slot);
        }
    }
}
