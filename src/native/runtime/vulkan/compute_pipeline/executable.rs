//! Compiler statistics, not runtime occupancy. Results are driver-specific.
//! The extension and capture flag are enabled together only on request.
use super::{Probe, Result, vk};
pub(super) fn report(api: &Probe, pipeline: vk::Pipeline, key: &str) -> Result<()> {
    let info = vk::PipelineInfoKHR::default().pipeline(pipeline);
    // SAFETY: capture was enabled when creating this still-live pipeline.
    // Each union is decoded using its driver-provided format.
    unsafe {
        for (index, _) in api
            .get_pipeline_executable_properties(&info)?
            .iter()
            .enumerate()
        {
            let exe = vk::PipelineExecutableInfoKHR::default()
                .pipeline(pipeline)
                .executable_index(u32::try_from(index)?);
            for item in api.get_pipeline_executable_statistics(&exe)? {
                let value = match item.format {
                    vk::PipelineExecutableStatisticFormatKHR::UINT64 => item.value.u64.to_string(),
                    vk::PipelineExecutableStatisticFormatKHR::INT64 => item.value.i64.to_string(),
                    vk::PipelineExecutableStatisticFormatKHR::FLOAT64 => item.value.f64.to_string(),
                    vk::PipelineExecutableStatisticFormatKHR::BOOL32 => {
                        (item.value.b32 != 0).to_string()
                    }
                    _ => continue,
                };
                let name = item.name_as_c_str()?.to_string_lossy();
                eprintln!("executable_stat {key:?} {index} {name:?} {value}");
            }
        }
    }
    Ok(())
}
