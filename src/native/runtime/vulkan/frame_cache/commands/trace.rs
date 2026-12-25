//! Record the stable part of a hit launch once per command slot. Repeated
//! vkCmdTraceRaysKHR calls can otherwise stall the recording thread even
//! when the pipeline, shader table and launch dimensions have not changed.
use super::{Result, compute_pipeline, vk};

pub(super) struct Trace {
    device: ash::Device,
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
}

pub(super) struct Recording<T = Trace> {
    grid: [u32; 3],
    launch: T,
}

impl<T> Recording<T> {
    fn for_grid(
        cached: &mut Option<Box<Self>>,
        grid: [u32; 3],
        record: impl FnOnce() -> Result<T>,
    ) -> Result<&T> {
        if cached.as_ref().is_none_or(|old| old.grid != grid) {
            *cached = Some(Box::new(Self {
                grid,
                launch: record()?,
            }));
        }
        Ok(&cached.as_ref().ok_or("missing recorded launch")?.launch)
    }
}

impl Recording {
    pub(super) fn prepare(
        cached: &mut Option<Box<Self>>,
        device: &ash::Device,
        family: u32,
        pipeline: &compute_pipeline::Pipeline,
        set: vk::DescriptorSet,
        grid: [u32; 3],
    ) -> Result<vk::CommandBuffer> {
        let trace = Self::for_grid(cached, grid, || {
            Trace::record(device, family, pipeline, set, grid)
        })?;
        Ok(trace.command)
    }
}

impl Trace {
    fn record(
        device: &ash::Device,
        family: u32,
        pipeline: &compute_pipeline::Pipeline,
        set: vk::DescriptorSet,
        grid: [u32; 3],
    ) -> Result<Self> {
        let kernel = pipeline.ray_generation().ok_or("expected ray generation")?;
        // SAFETY: The primary pool resets every frame, so this slot owns a
        // separate pool on the same queue family. The frame retains the
        // pipeline and table. All bindings are update-after-bind and are
        // rewritten only after the prior submission has completed.
        unsafe {
            let pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(family),
                None,
            )?;
            let mut trace = Self {
                device: device.clone(),
                pool,
                command: vk::CommandBuffer::null(),
            };
            let command = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::SECONDARY)
                    .command_buffer_count(1),
            )?[0];
            let inherit = vk::CommandBufferInheritanceInfo::default();
            device.begin_command_buffer(
                command,
                &vk::CommandBufferBeginInfo::default().inheritance_info(&inherit),
            )?;
            pipeline.bind(command, set);
            kernel.dispatch(command, grid)?;
            device.end_command_buffer(command)?;
            trace.command = command;
            Ok(trace)
        }
    }
}
impl Drop for Trace {
    fn drop(&mut self) {
        // SAFETY: The owner slot is retired or was never submitted.
        unsafe {
            self.device.destroy_command_pool(self.pool, None);
        }
    }
}

#[test]
fn hit_execution_records_only_on_first_use_or_grid_change() -> Result<()> {
    let mut cached = None;
    let mut records = 0;
    let mut record = || {
        records += 1;
        Ok(records)
    };
    for (grid, expected) in [
        ([8, 4, 1], 1),
        ([8, 4, 1], 1),
        ([4, 8, 1], 2),
        ([4, 8, 1], 2),
    ] {
        assert_eq!(
            *Recording::for_grid(&mut cached, grid, &mut record)?,
            expected
        );
    }
    // A failed resize must not mark the previous recording as resized.
    assert!(
        Recording::for_grid(&mut cached, [3, 8, 1], || Err("recording failed".into())).is_err()
    );
    assert_eq!(
        *Recording::for_grid(&mut cached, [4, 8, 1], &mut record)?,
        2
    );
    assert_eq!(
        *Recording::for_grid(&mut cached, [3, 8, 1], &mut record)?,
        3
    );
    Ok(())
}
