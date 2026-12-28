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
    let attachments = [color, depth];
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
                .attachments(&attachments)
                .subpasses(&[subpass])
                .dependencies(&dependencies),
            None,
        )?
    })
}

use crate::native::runtime::graphics::Program;
pub(super) fn create(
    surface: &Pipeline,
    properties: &vk::PhysicalDeviceProperties,
    key: crate::native::runtime::graphics::SurfaceKey,
) -> Result<vk::Pipeline> {
    let (vs, ps, hash) = key.stages();
    let (program, blend) = (key.program, key.blend);
    let device = &surface.device;
    let module = |bytes: &[u8]| -> Result<vk::ShaderModule> {
        let words = ash::util::read_spv(&mut std::io::Cursor::new(bytes))?;
        // SAFETY: The embedded SPIR-V is compiled and validated at build time.
        Ok(unsafe {
            device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)?
        })
    };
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
    // Visibility needs position, plus UVs and vertex alpha for cutouts.
    let cutout = [
        attributes[0],
        attributes[2],
        attributes[4],
        attributes[5],
        attributes[6],
    ];
    let (stride, used) = match program {
        Program::Basic => (32, &attributes[..3]),
        Program::Visibility => (32, &attributes[..1]),
        Program::VisibilityExtended => (88, &attributes[..1]),
        Program::Cutout | Program::CutoutSequential => (32, &cutout[..2]),
        Program::CutoutExtended => (88, &cutout[..]),
        _ => (88, &attributes[..]),
    };
    let bindings = [vk::VertexInputBindingDescription::default().stride(stride)];
    let input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_attribute_descriptions(used)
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
    let vert = module(vs)?;
    // SAFETY: The modules and descriptors live through cache lookup and compilation.
    unsafe {
        let frag = module(ps).inspect_err(|_| device.destroy_shader_module(vert, None))?;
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
        let result = super::super::compute_pipeline::cache::create(
            device,
            properties,
            &hash,
            b"native-forward-v1",
            |cache| device.create_graphics_pipelines(cache, &[info], None),
        );
        device.destroy_shader_module(vert, None);
        device.destroy_shader_module(frag, None);
        Ok(result?.0)
    }
}
