---
title: NativeRenderer API
---

# NativeRenderer API

## 渲染图与 3D 视口

原生设备上可用 `NativeContext::capabilities()` 查询资源限制、图形管线和时间戳支持。在创建渲染器前对上下文调用 `set_gpu_timing(true)?`。提交的 `wait_with_gpu_time()?` 返回可选的 GPU 执行时长，未计时或无 GPU 工作的帧返回 `None`。`FrameProfile` 仍记录 CPU 耗时。

用 `RenderGraph::new` 声明资源和有序 Pass。每个输出只写一次。`execute` 按声明顺序接收导入纹理，回调负责提交 Graphics、Canvas 和 Compute 工作。Copy 和 Composite 由图执行。合成输入按底图、前景排序，采用预乘 Alpha 的 source-over。静态 UI 使用 Persistent，底图变化时仍执行合成。等待返回的每个提交凭据。中途出错时，已提交的写入仍然生效。

`scene3d::Mesh` 保存顶点和索引缓冲，`Instance` 引用网格和纹理。`Renderer3D::render` 使用透视相机、方向光和深度测试，任一尺寸为零时暂停。运行 `model_viewer` 示例查看圆角视口，或运行 `canvas_material` 查看 Canvas 作为网格材质的效果。

## 物理材质与光照

`Renderer3D::render_lit` 接收 `LitInstance` 和 `Lighting`。先在同一上下文提交材质纹理和等距柱状投影环境图。材质的基色、金属度、粗糙度和透明裁切阈值均在 0 到 1 之间。相机和方向光的阴影通道使用相同的裁切阈值。设置 `Lighting::shadow` 时，阴影范围须覆盖投影物体和接收面。

光照先在 RGBA16F 中计算，再按曝光值和电影色调曲线映射到预乘 sRGB RGBA8。环境光采样次数为 1 到 64。零尺寸返回空列表，其他帧须等待所有返回的提交凭据。运行 `cargo run --release --example material_studio` 比较完整光照、仅直接光、无阴影和低曝光四种结果。

## 大场景和资源预算

`NativeTexture::upload_rgba8` 接收从上到下紧密排列的预乘 sRGB RGBA8 字节。静态材质只需上传一次。使用 `TextureContent::Tracked` 的画布也能看到同一队列随后提交的更新。

`Scene3D` 按宿主提供的 ID 保存实例。用 `set` 插入或替换，`remove` 删除，`revision` 查询实例修改版本。多个视图可以共用场景和几何，每个视图使用自己的 `Renderer3D` 和目标纹理。

- `LodChain::new` 接收原始网格。`push` 追加三角形更少、相对原始网格的物体空间误差上限更大的网格。所有资源必须属于同一设备。
- `RenderSettings::max_error_pixels` 默认为零，保留原始几何。大于零时，相机和阴影投影共同约束细节选择。只有确认在两个范围外的实例才会被剔除。
- `scene3d::attachment_bytes(size, shadows)` 计算当前视图所需的附件字节数。`surface_budget` 限制这一数值。只有明确设置 `allow_shadow_fallback`，预算不足时才允许关掉阴影。仍超出预算时，提交前返回错误。
- `SceneFrame::wait()` 等待全部通道，返回实际阴影开关、剔除数、简化数、三角形数和附件用量。零尺寸暂停提交并保留已有内容。
- `NativeContext::memory_usage()` 可在提交后采样驱动报告的用量和预算。查询不可用时返回 `None`。采样包含进程中的其他分配，无法捕捉两次采样之间的瞬时峰值。

运行 `cargo run --release --example scene_scale` 对比全细节与简化画面。追加 `-- --gpu` 测量 GPU 时间，或追加 `-- --stress 16384` 验证双视图缩放、暂停恢复和预算降级。

## NativeRenderer

使用 `NativeRenderer::new(NativeBackend::Dx12, width, height)` 或 `NativeRenderer::with_context(&context, width, height)` 构造。Immediate 方法包括 `render`、`render_with_text`、`render_to_image`、`render_to_texture`、`render_to_target`。Retained 对应方法以 `render_retained` 开头。图像提交的 `readback()` 等待并返回 `Image`；GPU 提交返回同步凭据。`insert_image`、`remove_image`、`clear_images` 管理图像资源；`set_clear_color` 和 `invalidate_retained_history` 更新渲染状态。

Metal 后端要求 Apple7 或更新的 Apple GPU、Tier 2 argument buffers 和至少 256 线程的 compute threadgroup。最终绘制使用硬件 TBDR render pass：覆盖完整目标的 fine pass 由 tile shader 直接读写片上 imageblock，局部裁剪和增量绘制只栅格化活动 tile，并通过 framebuffer fetch 读取目标颜色。路径覆盖、裁剪、文本和混合保持原有解析语义，几何准备和邻域滤镜继续使用 compute。

Metal 支持局部裁剪调度：保守地选择裁剪范围内的 tile；无文本的纯裁剪计划复用预分配粒子空间，减少重复计数、前缀扫描和整屏绘制。增量更新仍考虑移除或重设父级造成的损伤区域，混合分组和文本保留常规分配路径。

Metal compute dispatch、纹理拷贝和绘制保留独立的 encoder 边界，保证裁剪发射与绘制之间的资源依赖。

宿主导入的纹理若作为绘制目标，必须同时带有 `ShaderRead | ShaderWrite | RenderTarget` usage。增量更新、背景混合及大于视口的目标会加载原有内容，保留未覆盖的像素；整目标替换无需加载旧颜色。

### Retained motion and tile-bin reuse

The dense-update heuristic compares changed draw/tile memberships against the current full index's membership count, rather than a small fraction of viewport tiles. Local motion therefore stays incremental when that costs less than a full rebuild. Transient/persistent transitions also retain per-tile vector capacities. These changes address index rebuild and allocation spikes during settling animations; draw ordering, coverage, and rendered pixels are unchanged.

A retained root-layer removal fast path applies only when the transaction has no changed live nodes. Mixed removal/insertion or removal/update transactions reconcile the full execution plan; removing a page must not discard the new page’s draw operations. CPU plan coverage and native GPU fresh-render comparison cover successive clipped-page replacements. This fixes missing first-activation content at the plan-classification root cause.

滤镜录制直接返回原始错误，包括 graph 的缺失或前向输入引用；分配或原生 shader 录制失败会中止该帧，释放已取得的临时表面，并保留最先发生的错误。原生帧直接在调用者持有的批次中录制，目标拷贝和提交由对应输出与同步接口负责。

Vulkan 的 pipeline／驱动缓存创建错误直接返回，不再当作缓存失效重试。不兼容的驱动缓存数据由 Vulkan 处理；缓存导出或写盘失败时，释放本次创建的原生对象。

DX12 调试层启用和设备创建共享进程级锁。创建期间的 panic 若使该锁中毒，后续启用调试层或创建设备会返回初始化错误，在调用 D3D12 前停止，避免继续使用未完成的创建状态。
