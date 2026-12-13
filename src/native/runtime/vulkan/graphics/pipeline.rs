use super::*;

pub(super) fn render_pass(
    device: &ash::Device,
    samples: vk::SampleCountFlags,
    format: vk::Format,
) -> Result<vk::RenderPass> {
    let color = vk::AttachmentDescription::default()
        .format(format)
        .samples(samples)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
    let depth = vk::AttachmentDescription::default()
        .format(DEPTH)
        .samples(samples)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    let colors = [vk::AttachmentReference::default()
        .attachment(0)
        .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
    let depth_ref = vk::AttachmentReference::default()
        .attachment(1)
        .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    let subpass = vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&colors)
        .depth_stencil_attachment(&depth_ref);
    let stages = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
        | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
        | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
    let dependencies = [
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::ALL_COMMANDS)
            .dst_stage_mask(stages)
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::MEMORY_READ)
            .dst_access_mask(
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE
                    | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
            ),
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::TRANSFER)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ),
    ];
    // SAFETY: Descriptors live through creation and match the paired framebuffer.
    Ok(unsafe {
        device.create_render_pass(
            &vk::RenderPassCreateInfo::default()
                .attachments(&[color, depth])
                .subpasses(&[subpass])
                .dependencies(&dependencies),
            None,
        )?
    })
}

use crate::native::runtime::graphics::Program;
pub(super) fn create(surface: &Pipeline, blend: bool, program: Program) -> Result<vk::Pipeline> {
    let pbr = program != Program::Basic;
    let device = &surface.device;
    let module = |bytes: &[u8]| -> Result<vk::ShaderModule> {
        let words = ash::util::read_spv(&mut std::io::Cursor::new(bytes))?;
        // SAFETY: The embedded SPIR-V is compiled and validated at build time.
        Ok(unsafe {
            device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)?
        })
    };
    let bindings = [vk::VertexInputBindingDescription::default().stride(if pbr { 88 } else { 32 })];
    let attributes = [
        (0, 0, vk::Format::R32G32B32_SFLOAT),
        (1, 12, vk::Format::R32G32B32_SFLOAT),
        (2, 24, vk::Format::R32G32_SFLOAT),
        (3, 32, vk::Format::R32G32B32A32_SFLOAT),
        (4, 48, vk::Format::R32G32B32A32_SFLOAT),
        (5, 64, vk::Format::R32G32_SFLOAT),
        (6, 72, vk::Format::R32G32B32A32_SFLOAT),
    ]
    .map(|(location, offset, format)| {
        vk::VertexInputAttributeDescription::default()
            .location(location)
            .offset(offset)
            .format(format)
    });
    let input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_attribute_descriptions(&attributes[..if pbr { 7 } else { 3 }])
        .vertex_binding_descriptions(&bindings);
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&states);
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.);
    let samples =
        vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(surface.samples);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::LESS);
    let targets = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)
        .blend_enable(blend)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&targets);
    let vert = module(if pbr {
        include_bytes!(concat!(env!("OUT_DIR"), "/surface_vertex_main.spirv"))
    } else {
        include_bytes!(concat!(env!("OUT_DIR"), "/vertex_main.spirv"))
    })?;
    // SAFETY: The module pair and all descriptors stay live through pipeline creation.
    // The pipeline retains the compiled programs independently of these modules.
    unsafe {
        #[allow(
            clippy::large_include_file,
            reason = "Offline SPIR-V for all material slots avoids a runtime shader compiler. Only block materials create this pipeline."
        )]
        let frag = module(match program {
            Program::Basic => include_bytes!(concat!(env!("OUT_DIR"), "/fragment_main.spirv")),
            Program::Surface => {
                include_bytes!(concat!(env!("OUT_DIR"), "/surface_fragment_main.spirv"))
            }
            Program::Blocks => {
                include_bytes!(concat!(env!("OUT_DIR"), "/blocks_fragment_main.spirv"))
            }
            Program::Graph => {
                include_bytes!(concat!(env!("OUT_DIR"), "/graph_fragment_main.spirv"))
            }
            Program::GraphBlocks => include_bytes!(concat!(
                env!("OUT_DIR"),
                "/graph_blocks_fragment_main.spirv"
            )),
        })
        .inspect_err(|_| device.destroy_shader_module(vert, None))?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .name(c"vertex_main")
                .module(vert),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .name(c"fragment_main")
                .module(frag),
        ];
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .dynamic_state(&dynamic)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .layout(surface.layout)
            .render_pass(surface.render_pass);
        let result = device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
        device.destroy_shader_module(vert, None);
        device.destroy_shader_module(frag, None);
        Ok(result.map_err(|(partial, e)| {
            for p in partial {
                device.destroy_pipeline(p, None);
            }
            e
        })?[0])
    }
}
