//! Produce native build inputs from the resident object table. Only the small
//! address/flags stream crosses the bus, never a second array of transforms.
use super::super::gpu::program;
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid,
};
use crate::native::runtime::buffer::{Buffer, State};
use crate::{ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources};
use std::{cell::Cell, rc::Rc};
impl QueryView {
    pub(super) fn prepare(&self, b: &mut NativeShaderBatch, objects: Res) -> Result<Option<Res>> {
        let records = &self.map.native.metadata;
        let stream = self.motion.as_ref();
        if records.is_empty() && stream.is_none() {
            return Ok(None);
        }
        if let Some(m) = stream {
            m.apply(self, b, objects)?;
        }
        let partitioned = self.map.partition.is_some();
        let n = stream.map_or(records.len(), |_| self.capacity()) as u32;
        let bytes = if partitioned {
            n as usize * 104
        } else {
            self.capacity() * 64
        };
        // Full builds write all slots including spare ones. Sparse updates only
        // target an initialized descriptor array belonging to the previous build.
        let dest = Buffer {
            adapter: self.map.adapter.clone(),
            state: Rc::new(State {
                allocation: self
                    .map
                    .native
                    .descriptors()
                    .ok_or_else(|| invalid("missing scene build input"))?,
                size: u32::try_from(bytes).map_err(|_| invalid("scene build input too large"))?,
                initialized: Cell::new(true),
            }),
        };
        let dst = Res(b
            .batch
            .import_buffer(&dest, &[])
            .map_err(NativeError::Recording)?);
        let mut bytes = Vec::with_capacity(16 + 16 * records.len());
        bytes.extend_from_slice(bytemuck::bytes_of(&[n, u32::from(partitioned), 0, 0]));
        bytes.extend_from_slice(bytemuck::cast_slice(records));
        let packet = if let Some(m) = stream {
            let init = if records.is_empty() {
                vec![]
            } else {
                vec![(0, bytes.as_slice())]
            };
            Res(b
                .batch
                .import_buffer(&m.layout, &init)
                .map_err(NativeError::Recording)?)
        } else {
            b.buffer(bytes)?
        };
        let groups = n.div_ceil(64);
        let mut kinds = vec![R::Buffer; 3];
        let mut slots = vec![
            (0, "packet", B::ReadBuffer),
            (1, "objects", B::ReadBuffer),
            (2, "output_records", B::ReadWriteBuffer),
        ];
        let mut args = vec![packet, objects, dst];
        let mut source = String::new();
        if partitioned {
            let indices = self.group(b, objects)?;
            source.push_str("#define PARTITIONED 1\n");
            kinds.push(R::Buffer);
            slots.push((3, "assignment", B::ReadBuffer));
            args.push(indices);
        }
        source.push_str(include_str!(
            "../../../../shaders/sampling/scene/prepare.hlsl"
        ));
        let pipeline = program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "scene_prepare",
            [groups.min(65535) * 8, groups.div_ceil(65535) * 8],
            &kinds,
            slots,
        )
        .map_err(|e| invalid(&e.to_string()))?;
        b.record(&pipeline, &args)?;
        Ok(Some(dst))
    }
}
