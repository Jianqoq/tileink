---
title: 独立采样
---

# 独立采样

`tileink::scene3d::sampling` 负责决定取多少样本、从哪里取、每个样本的概率和权重。仅创建计划不会提交 GPU 任务。在 Studio 中按视口开启光追。

## GPU 光照传输

RR 可独立跟踪光滑电介质上的反射运动。1 SPP 时，在共享 G-buffer、单方向光和集中 HDR 环境的特定 Deferred Local 配置下，粗糙透光薄片的直射日光按像素覆盖单独合成。更高采样数继续使用逐样本覆盖。第三方滤镜只有显式启用 `RayPlugin::separates_sunlight()` 才会接收到这种光学数据。

`scene::GpuTransport` 共用混合、实时路径与参考积分。先运行主可见性，再按视口创建实例。下例用一个储备池分配零到三次反弹的直接连接。

```rust
use tileink::scene3d::sampling::scene::{
    GpuTransport, TransportMode, TransportReuse, TransportSettings,
};
let mut transport = GpuTransport::new(&primary)?;
let mut settings = TransportSettings {
    mode: TransportMode::Hybrid,
    reuse: TransportReuse::Enhanced,
    ..Default::default()
};
settings.rays.max_bounces = 3;
transport.render(scene, &primary, &lights, settings)?.wait()?;
```

跨帧保留实例，每帧更新可见性和 `settings.frame`。Hybrid 使用主命中，也可通过 `render_raster` 提供外部图集。Path 追踪相机射线。复用选项有 Off、Direct、Indirect、Path、Enhanced。开启后使用一个像素中心样本。间接、路径和混合长度复用共享 Enhanced 的材质路径重放。用 `signals(&primary)` 查询匹配的中心样本和引导图。当前输出未降噪。

实时视口可在 `reuse = Off` 时开启 `RaySettings::path_guiding`。运行 `reference_trace live` 时可设置 `TRACE_GUIDING=on`。引导使用上一帧的世界空间方向分布，不会自动打开辐射缓存。固定候选数的 ReSTIR 直接读取场景材质表，仅在插件要求时生成完整的屏幕材质图集。

原生视口的 `pbr::Scene::render_rays` 自动为 Hybrid 光栅化像素中心的实例和图元，再解析为后续阶段共用的主命中。相机、场景和历史代数不变且无需运动数据时，会复用解析结果。Alpha 裁剪和混合覆盖会在写深度前按首命中阈值筛选，和光追使用相同的基础色贴图、顶点及材质透明度。混合覆盖的阴影仍按每层透明度衰减。RR、REBLUR 和 RELAX 复用主命中和光照阶段的引导数据。固定拓扑的变形网格与光追加速结构共用当前姿态，视锥外的实例仍会投射阴影并出现在反射中。混用顶点布局、由 GPU 生成实例变换、缺少图元编号或编号超出打包范围时，保留硬件射线查询。实体介质边界逐像素精确查询。没有时序依赖的 Path 省去单独的中心可见性阶段。

在 Studio 的 Hybrid 相机选择 Direct lighting → Deferred，或设置 `pbr::RaySettings::direct_lighting` 为 `pbr::DirectLighting::Deferred`，可将首表面直接光与散射合并。有效解析光源不超过 64 盏时，方向光、点光和聚光在局部最多 8 盏时逐灯计算，超过局部上限用光源树采样。面光、发光网格和环境继续采样。有多种光源的场景里，漫透射薄片用双面光源树选灯。其他表面逐灯计算后若只剩环境光，直接对环境采样。阴影用射线查询。融合路径无需直接光全屏图。

Hybrid 在固定采样、支持光栅可见性时，可将 Deferred 与 RR、NRD、NRC 或 SHaRC 组合使用。Megakernel 支持 1–4 SPP，Local 配合降噪或缓存也支持更高采样数。混合光源下，分离光照分量的路径通过光源树抽取一个直接光样本，避免重复追踪太阳与天空的阴影。未启用缓存的多采样降噪会在第一个光栅命中之外测试各自的亚像素位置。NRC 和 SHaRC 二选一，训练使用独立的间接漫反射数据，多次采样仍共享首命中。

单个内置 RR、REBLUR 或 RELAX 滤镜可以直接接收光照阶段写入的 SDK 输入。适用条件见下文的 Deferred Local 单样本路径。材质着色、辐射累加和运动计算保持 FP32。滤镜仍会执行重建和合成。自定义插件默认使用完整引导数据。只消费命中距离的滤镜仍可通过 `RayPass::surface_targets` 提供三个半精度纹理，按当帧分量图集高度判断是否启用。

每个视口的 `bounces` 是首表面之后的交互上限，反射、折射和 GI 共用，默认 4。Deferred Hybrid 会根据全场景的材质和灯光跳过无效计算，镜头外的物体仍参与反射。在 Studio 的 **Indirect paths** 中选择 **Russian roulette**，或设置 `path_roulette: true`，可在第一次间接光照后按路径权重随机终止。继续的路径按概率倒数补偿。玻璃透射后的路径不再参与轮盘，但仍受反弹上限约束。此选项不改变相机 SPP，可能增加单帧噪声，默认关闭。深度不足 2 或使用 Integrated 时忽略。

在 Studio 的 Ray tracing → Path schedule 中，Scene 和 Game 相机可分别选择 Local。也可以设置 `pbr::RaySettings::schedule`、`GpuTransport::schedule` 或 `GpuReferenceTracer::schedule` 为 `PathSchedule::Local`。Bevy 项目使用 `rays::Options::local_paths`，不能同时启用 `wavefront`。默认仍为 Megakernel。用 `Renderer3D::ray_schedule()` 或底层对象的 `active_schedule()` 查询当前输出所用的调度。反弹上限低于 2 时没有可压紧的后续路径，使用 Megakernel。

Local 适用于 Hybrid（Integrated 和 Deferred）、Path 和离线 Reference。每个 40×40 像素区域分别收集存活路径。通常在第二次间接命中后压紧。Vulkan 上使用标准材质、无贴图、无实体介质且只有环境光时，关闭轮盘会把压紧推迟到第三次间接命中。各条带与各样本复用全精度路径缓冲。多采样按原顺序累加，已经分裂的焦散分支留在同一次调度内。分块灯光在屏幕顺序下计算。自适应分配、路径引导、储备池、缓存与降噪仍遵守各自的适用条件。选择 Local 不会改变直接光模式、采样预算或轮盘设置。

单个方向光加环境光、固定层级的基础色贴图和规则二值裁剪是 Local 可以优化的一类场景。优化要求 Hybrid Deferred、1 SPP、关闭轮盘、标准粗糙材质、无镜面透射和体介质。叶片仍可双面漫透射。增加光源、更换材质或改变输出要求时会重新判断。

在支持光追管线、着色器对象和透明度微图的 Windows NVIDIA Vulkan 设备上，符合条件的 RAW、使用漫反射和镜面分量且不另需次级运动的 NRD，以及共享引导的 RR 可以在一次光追调度内完成全部反弹。程序通过内联查询追踪光线，保留滤镜需要的全部信号。此时 `ray_schedule()` 返回 `Megakernel`，设置仍为 Local。省去路径队列后，驱动报告的设备显存仍可能增加。

当视口只需要首个光栅命中时，光照阶段从实例和三角形编号重建表面，随即解码材质。光栅边界存在歧义时仍使用硬件求交。上述裁剪场景中，单个内置滤镜在 DX12 或支持融合执行的 Vulkan 设备上可以直接接收该阶段写出的引导数据。RR 保留独立的表面与反射运动，NRD 使用表面运动。多采样覆盖、其他插件读取引导数据或材质不满足条件时，继续使用独立解析和滤镜准备阶段。

DX12 保留分段调度。符合条件的 RAW 路径将区域内像素位置和实例槽无损合并，最多支持 2²⁰ 个实例槽，超出时使用常规记录。NRD 在第一次间接命中时压紧路径。仅待续追的像素临时借用自身的全精度输出位置保存反照率与粗糙度，续追完成后写回辐射值。

Local 根据整个场景决定保存哪些路径状态。标准无贴图材质只需保存已命中的实例、三角形、重心坐标和距离，恢复时直接重建几何，无需重复追踪。纯环境光下已命中的路径可省去上一个接收点的信息。多层标准玻璃保留有序的实例栈，从材质表恢复折射率。需要贴图足迹、材质图或介质自由程时仍保存对应的完整状态。

`indirect_denoise` 按 GI、反射、折射分别设置空间降噪强度（0 到 1），默认全部关闭。三个分量共用相机完整采样预算。仅适用于固定 1 到 4 SPP、Raw、Megakernel 或 Local 的 Deferred Hybrid。同时请求空间降噪与辐射缓存时使用 Integrated。实际自适应分配、时域复用、路径引导、焦散分支或不支持光栅可见性的场景沿用 Integrated。若同时请求非零空间降噪强度和 SDK 降噪，使用 Integrated 和 SDK 降噪。

点光、聚光和矩形支持 `Light::lumens`，方向光支持 `Light::lux`。点光可绑定 Type C、TILT=NONE 的 IES 文件。全景贴图可用 `GpuEnvironment::from_hdr` 读取 Radiance RGBE。

`PathSampling::Stratified` 对相机、选灯、散射分量和方向等用途分别扰动二维 Sobol 序列。固定种子、像素、帧号和路径配置时，从 128 增加到 144 SPP 会沿用前 128 个样本的取样值。每次渲染仍从头计算。单张图的误差可能因少数高亮路径而波动。

在 Hybrid Deferred 的 Local 路径上，使用分层采样和分离光照信号的降噪器时，如果 HDRI 的能量集中在很小的区域，环境光采样会把更多样本分给这些高亮区域。首个交点的光源方向和散射方向分别在 2 × 2 像素内分层。环境光的纬度采样沿横纵两个方向交错，减少相机移动时沿像素列聚集的阴影误差。选灯仍使用完整的环境光功率，采样数和反弹次数不变。

路径传输选择 `PathSampling::Adaptive` 时，可在 `GpuTransport` 或 `pbr::RaySettings` 设置 `adaptive_target_error`。默认值 0.01 约束预计保留样本的 `log2(1 + Y)` 标准误差，Y 是线性亮度。0 禁用提前停止。1、2 SPP 固定使用完整分层预算，3 SPP 起只在历史可靠时减少路径。诊断纹理 `allocation_history()` 的第四分量记录实际配额，未启用分配时返回 `None`。历史预测可能遗漏罕见高光。

在 DX12 或 Vulkan 上先提交主可见性、材质和光源，再调用 `GpuReferenceTracer::new(&primary)` 与 `render(scene, &primary, &lights, settings)`。等待末次提交后读取 `output()` 的浮点线性 RGB。Alpha 为有效样本比例，低于 1 时不能用作参考。每次调用从零开始，支持最多 32 次次级命中。

仓库根目录运行 `python scripts/reference/run.py --blender blender` 可生成原始模型、Cycles 对照、两端 EXR、PNG 和误差报告。`--scene` 支持 workshop、automotive、interior、machine、glass。默认三帧，使用 OptiX。可加 `--cpu` 让 Cycles 在 CPU 上运行。Tileink 的路径仍在 GPU 上计算。

## 用地址取样

一次取样由种子、帧号、像素、用途、反弹层、维度和样本序号确定。把需要独立的随机变量放到不同维度。标量与二维取样的第一坐标相同，复用时直接取二维结果。Z++ 的三维点使用独立的三维构造。

```rust
use tileink::scene3d::sampling::{
    Address, Allocation, Domain, SamplingError, SamplingPlan, Sequence, Sequences,
    distribution::Direction,
};

fn draw() -> Result<Option<[f32; 3]>, SamplingError> {
    let routes = Sequences::default()
        .with(Domain::Camera, Sequence::ZPlusPlus)
        .with(Domain::Reservoir, Sequence::Pcg);
    let plan = SamplingPlan::new(42, routes, Allocation::Fixed(8))?;
    let frame = plan.frame(7);
    let addr = Address::new([310, 120], Domain::ScatterDirection).at(1, 0);
    Ok(frame.sample_2d(addr, 3)
        .and_then(|uv| Direction::Cosine.sample(uv))
        .map(|s| s.value))
}
```

默认序列为 Owen 扰动的 Sobol。还可按用途选择 PCG、时空蓝噪声 STBN 或 Z++。同一次取样只运行所选序列。STBN 使用三张独立的标量秩掩码，适合小样本数，固定平铺周期为 32。使用前通过 `SamplingDevice::blue_noise` 上传，多个视口可以共享同一设备的不可变表。

## 选择分布和权重

| 需求 | 接口 |
| --- | --- |
| 取圆盘、球面、半球或余弦方向 | `distribution::disk`、`Direction` |
| 按权重选一项 | `Cdf` 用一维查找，`AliasTable` 用二维常数时间查找 |
| 二维权重图 | `Grid` 先选行再选列，`Slices` 用等质量矩形连续取样 |
| 合并不同策略 | `Mis` 在同一测度下计算平衡或幂启发式权重 |
| 随机终止 | `roulette` 返回存活补偿系数，终止时返回零 |
| 复用候选 | `Reservoir` 维护权重和代表样本，`Gate` 检查表面兼容性 |

`Slices::sample` 直接接收 `sample_bits` 的 32 位结果。它返回矩形内部的实际面积密度。计算 MIS 时，应反查同一分布的 `pdf`。合并候选要在接收点重算目标函数。重复来源、支持集不同或遮挡变化可能引入偏差。

## 预算与历史

固定模式不需要分配缓冲。自适应模式按 8×8 块分配，边界只统计有效像素。开发者设置最小值、目标均值、最大值、探索下限和变化增益。块内预算总数等于有效像素数乘目标均值。容量决定帧间地址跨度，调整目标不会让两帧共用地址。

CPU 可用 `budget::History`，GPU 可使用 `GpuBudget` 的两个实例交替读写。首帧使用独立的先导样本。后续提供从当前像素指向上帧的像素位移。运动纹理的 W 通道大于零表示通过了接收面的验证。镜头切换、视图重建或不连续帧必须重新开始。各个视口独立持有历史和 `TimeController`，只向控制器提供已完成的 GPU 耗时。

低样本数下，历史可能从未命中稀有亮点。自适应分配对此没有误差保证。建议以固定模式作对照。

## ReSTIR 路径复用

每个视口独立持有 `Restir` 或 `GpuRestir`。策略使用相同的帧、表面和候选接口，选择时先确定要估计的积分。

| 策略 | 适用范围 |
| --- | --- |
| `Direct` | 同一端点测度的直接贡献 |
| `Indirect` | 次级顶点重连，按立体角变化校正 |
| `Path` | 随机重放与几何重连 |
| `Enhanced` | 直接与间接路径同池，互选邻居、双向足迹、双运动矢量及重复分数 |

```rust
use tileink::scene3d::sampling::restir::{Frame, Restir, Settings, Strategy};

fn estimate(input: &Frame) -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = Settings::new(Strategy::Enhanced);
    settings.duplication = None;
    let mut view = Restir::new(settings)?;
    let estimates = view.run(input)?;
    println!("{:?}", estimates[0].rgb);
    Ok(())
}
```

连续帧要复用同一个视图实例，切换相机或重新分配候选标识时更新 `generation`。候选密度应包含选中路径类别的概率，随机终止也要计入次数。增强版的 RGB 已按各候选的贡献合成。不要再乘一次样本权重或叠加独立的直接光估计。

小型可枚举候选表可用 `GpuRestir` 与 CPU 逐像素核对。大候选域用 CPU 的 `Restir::run_with` 或 GPU 的 `GpuSparse`，按需计算 32 位 key 对应的路径。接入方提供生成、重放和求值函数，处理实际场景求交、可见性和概率。

### GPU 常驻模式

- 在 `resident` 中用 `GpuDistribution` 从纹理权重构建 CDF、二维网格、别名表或等质量切片。别名表最多 1024 项，切片最多 16 层。`GpuTiles` 用整表有效标记拒绝概率丢失的候选池。
- `GpuController` 接收已完成的时间，再把目标直接传给 `GpuBudget::controlled`。分配图可以交给 `GpuSparse`。
- 纹理按高度堆叠单位法线与深度、表面标识、两组运动向量和自定义数据。动态场景交替使用两张纹理，直到下一帧提交前保留前一张。路径候选只保存当前代表，开启时间历史时每像素三个池共 192 字节，重复评分另占 16 字节。
- `compact_replay` 可在每个 8×8 组内按深度压缩未完成的任务。短路径上同步成本可能超过收益，默认逐线程重放。`settings.enhancements = Enhancements::ALL.without(Enhancements::FOOTPRINTS)` 可单独停用足迹判定。其他开关包括 `PAIRS`、`FORCE_NEE`、`ALTERNATE` 和 `MARGINALIZE`。

默认增强策略根据样本复制情况缩短历史，有偏差风险。设为 `None` 可关闭此项并固定历史上限。更多原理见 [ReSTIR PT Enhanced 论文](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/)。

## GPU 场景查询

用 `device.supports_ray_queries()` 检查 DXR 1.1 或 Vulkan 内联射线查询能力。Vulkan 还需要存储缓冲区数组的非统一索引，呈现设备需请求 `PresentationOptions::ray_queries`。示例中的 `scene` 就是绘制时使用的 `Scene3D` 或 `pbr::Scene`，`target_id` 是目标实例的场景 ID 或 `motion_id`。相机需使用有限远平面，裁剪深度为 0 到 1。

对于共用同一张重复纹理、带正 Alpha 裁剪阈值的变形网格，Tileink 可以用透明度微映射提前排除完全透明的区域。叶缘和其他不确定的区域仍执行原始着色器测试。只改变顶点位置时可复用微映射，透明区域改变时重建。连续混合保持原有计算。

Vulkan 需要在创建设备时启用透明度微映射扩展。DX12 需要 DXR 1.2 和支持现有着色器管线标志的运行库。宿主程序在启动时选择运行库。Blender 构建脚本的 `-AgilitySdk` 参数接收解包后的微软 Agility SDK 1.620 目录。脚本为 DX12 程序导出 SDK 版本和路径，并在其旁边部署 `Tileink.D3D12.620/D3D12Core.dll`。导入设备仍使用宿主运行库。不支持微映射时保留原有逐次命中测试。

```rust
use tileink::scene3d::sampling::{
    SamplingDevice,
    restir::{Settings, Strategy},
    scene::{CameraFrame, GpuSceneSampler, QueryCache, QueryFlags},
};

let device = SamplingDevice::new(&context);
let mut cache = QueryCache::new(&device);
let settings = Settings { compact_replay: true, ..Settings::new(Strategy::Enhanced) };
let mut sampler = GpuSceneSampler::new(&device, [640, 360], settings, 3)?;
for (i, view_projection) in cameras.into_iter().enumerate() {
    let view = scene.queries(&mut cache, |id| QueryFlags {
        endpoints: id == target_id,
        ..QueryFlags::default()
    })?;
    let _job = sampler.run(view, CameraFrame {
        view_projection, number: i as u32, generation: 0,
        draws: 4, candidates: 1, allocation: None,
    })?;
    let reservoirs = sampler.texture();
}
```

绘制和查询共享索引网格。先提交骨骼或形态变形，再准备查询视图。用 `view.instance_id(hit)` 还原场景 ID，槽位可能变化。遮罩为零会排除实例。`Scene3D::tracked_queries` 可按改动日志更新默认策略下的刚体。带回调的接口会逐一检查实例。`RayLod` 可限制距离、误差和页预算，磁盘缺页时在后台读入，期间继续用完整粗层。需要精确拓扑时先轮询 `mesh.prefetch_exact()?`，直接请求未预取的原网格可能等待磁盘。

### 选择光追几何

`pbr::RaySettings::geometry` 默认使用 `RayGeometry::Tileink`。选择 `RayGeometry::RtxMegaGeometry` 后，DX12 经 NVAPI、Vulkan 经 `VK_NV_cluster_acceleration_structure` 构建三角形簇和簇 BLAS。先用 `SamplingDevice::supports_rtx_mega_geometry()` 查询当前逻辑设备。未支持时会返回错误。独立查询使用 `cache.set_ray_geometry(...)?`，实际模式和唯一簇数分别由 `view.ray_geometry()` 和 `view.ray_clusters()` 给出。

加载新资产时用 `Mesh::with_spatial_ray_clusters(ctx, vertices, indices, attributes)?` 预先做空间分组。已有分组时用 `Mesh::with_ray_clusters(ctx, vertices, indices, attributes, ids)?`，每个原始三角形对应一个 `u32`。相同编号的面可不连续，每簇最多 256 个三角形和 256 个不同的顶点索引。给普通网格打开簇光追时沿用连续三角形范围。两种后端都保留原始命中编号。分簇本身不改变精度，不会主动删减反射、阴影或间接光需要的屏幕外几何。

**几何精度与光追结构可独立选择。** 用 `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?` 为网格创建层级。`pbr::Scene::max_error_pixels` 为零时保留原始三角形。正值允许光栅和光追共用一组完整的细化页。`Renderer3D::ray_scene()` 返回上一次光追绘制实际用到的几何，独立的 `Scene::queries` 仍遵循调用方的查询策略。简化后，命中实例 ID 仍指向原对象，三角形编号属于当前页。

`Renderer3D::set_lod_cache_budget(bytes)` 约束空闲页和对应静态底层加速结构的总字节数。默认 64 MiB，零表示不保留空闲页。预算不会降低在用几何的精度。投影误差只衡量相机空间的几何近似，无法约束放大反射或阴影位移。对照渲染请使用零误差。

外部求值的动态网格可用 `deform::Stream::from_lod_vertices(&mesh, vertices)?` 跟踪相对绑定姿态的位移范围。共享姿态的实例按每个细化组取最高需求。没有有效位移范围时使用完整网格。RTX 动态网格可复用簇模板，带透明度微贴图的簇直接构建。两条路径都只更新位置发生变化的簇。

外部程序已经算好顶点位置和法线时，可用 `deform::Stream::from_evaluated_vertices` 创建每顶点 32 字节的姿态流。固定拓扑下按原顶点顺序调用 `update_vertices`。快照返回零切线。需要让 GPU 蒙皮或形态变形写入切线时，使用 `Deformer::stream` 或 `Stream::from_vertices` 创建每顶点 48 字节的完整姿态流。

多个流一起更新时，在帧间保留一个 `deform::VertexUploads::default()`。每帧只把有变动的流放入 `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`。每个流只传一次，所有顶点按绑定顺序排列。空批次、重复目标、跨设备或无效姿态会在提交前报错。可立即复用 CPU 暂存区，同队列的绘制依次读取新姿态。GPU 蒙皮使用 `deform::evaluate_batch`，共享同一份 `&Pose` 的多个部件只生成一份关节矩阵，仍分别输出顶点。

普通 TLAS 构建完成后，如果只更新姿态，实例变换、材质和可见性等都没变，场景会同时复用实例描述符和着色器实例表。此时 `SceneStats::upload_bytes` 可以为零。这个计数不包含单独提交的顶点数据。变化的网格仍会更新包围盒和加速结构，时序重投影仍可读取上一帧顶点。

Hybrid 与 Path 可通过 `pbr::RaySettings::tlas` 传入 `TlasPolicy`，与 `geometry` 及几何精度独立。`renderer.ray_scene()` 返回的快照可以查询 `tlas_mode()`、`partition_count()` 和 `acceleration_bytes()`。`stats().partitions_touched_upper_bound` 为更新分区数量的上界。顶层分区可减少未变化区域的更新，但仍会影响光线遍历成本。对比时应把构建、光照和整帧分开计时。

每个查询缓存通过 `cache.policy.tlas.mode` 选择顶层结构，默认 `TlasMode::Standard`。需要 PTLAS 时显式指定 `TlasMode::Partitioned`，分组容量 `group_size` 默认为 256。可用 `device.supports_partitioned_queries()` 检查能力，设备不支持或分区数超限会返回错误。通过 `view.tlas_mode()`、`view.stats().partitions_touched_upper_bound` 和 `view.acceleration_bytes().total()` 检查模式、更新范围及显存。

每个查询缓存默认使用普通 TLAS。游戏可以在加载关卡时检查设备能力，明确选择 PTLAS。只要调用方没有更改模式，实例数量、运动比例和帧时间都不会改变选择。实例更新、容量不足或达到更新次数上限时，仍可更新或重建同类型的结构。开发者显式更改模式需要完整构建，建议放在加载阶段。

两种结构共享 BLAS。增删一批刚体时可以复用空槽，只上传受影响的实例。PTLAS 在完整构建时按 Morton 码分组，在容量内增量更新。大量实例同时移动时建议实测两种模式。

`cache.policy.growth` 可选 `Growth::Exact`、`Step`、`Balanced`（默认增长 12.5%，向上对齐 4 个槽位）或 `Percent(100)`（翻倍）。`min_capacity` 单独设置最低容量。预留槽引用有效 BLAS 并设置零遮罩，扩容时重建 TLAS。用 `view.capacity()` 和 `view.stats()` 查看容量、更新类型与上传量。GPU 大小报告就绪后可用 `cache.compact_static()?` 安排静态 BLAS 压缩。连续帧中通过上一帧变换和变形顶点计算重投影，储备池仍会复查已选路径。结构变化会重置历史。

### 独立主可见性

只需要最近命中时，创建一次 `GpuVisibility::new(&device, size)?`，逐帧调用 `run(view, camera)`。设置 `PrimaryCamera::reverse_z` 支持反向深度和无限远投影。`hits()` 在四个竖排平面中保存法线与距离、实例与三角形编号和重心坐标、像素运动、世界位置和有效位。

- `enable_motion()` 记录刚体、骨骼和形态变化。`enable_surfaces()?` 输出 3×3 图集，包含世界空间切线基、顶点色、四套 UV 与梯度。
- `set_materials(atlas, materials)?` 同时开启表面重建并生成 4×4 参数图集。材质变化后重新设置。这里不计算光照或降噪。
- `inspect(Some(DebugView::Barycentrics))?` 启用单独诊断图，`inspect(None)?` 关闭。以上阶段共享一次主查询。

完成首次提交后，固定拓扑实例可用 `cache.gpu_transforms(&rows)?` 接收三层 RGBA32F 仿射行，按命中槽顺序排列。变形角色应先提交骨骼与形态更新。GPU 检测变化并生成原生描述符，PTLAS 更新只提交变换或姿势改变的记录。普通 TLAS 在容量匹配时复用顶层存储，队列屏障保证之前的查询先完成读取。超出容量或切换布局需要重建。PTLAS 的 Morton 分组也在 GPU 上执行，分区内次序可能变化。稀疏更新统计给出触及分区数的上界。CPU 仍负责拓扑、资源分配和调度。

配置阶段可以用 `set_packed_surfaces(true)?` 选择四平面压缩属性，或用 `request_materials` 选择四平面 `MaterialOutput::Core` 和按像素需求掩码。对大范围 UV 或精度敏感数据保留全精度。把可见性对象传给 `GpuSceneSampler::with_visibility` 后，每帧只调用采样器，`visibility()` 返回共用结果。可选 `detail_budget(Some(min))?` 使用粗糙度和法线偏差分配采样次数，不能同时指定外部预算。

固定拓扑可用 `edit_transforms` 按槽提交稀疏变换。`run_queued` 在不透明或仅常量裁切场景直接查询。使用透明度贴图时，GPU 抽取 64 个位置。有效射线少于 16 条且覆盖至少三个有符号主轴时，压缩射线并按区间和方向分组。其他情况按屏幕坐标追踪。两条路径都会检查完整输入。建议与直接查询对比成本。

内置场景采样器的单段和多段路径每个蓄水池都用三层。第二层输出估计可见性和年龄，第三层缓存选中的端点编号和重放签名。多段路径在新接收点重放前缀并复查遮挡。自定义回调用四层。

首次采样前可调用 `sampler.prewarm_transforms(TransformStream::Local)`，把下一帧的变换管线编译移至首帧。按实际提交方式选择 `Local`、`LocalDirty`、`World` 或 `WorldDirty`。

每帧一次提交覆盖主射线、接收点、候选、重放、遮挡和时空复用。可将分配纹理传给 `allocation`。结果第二个平面存放可见率估计和历史年龄，`read()` 仅供调试。改变相机机位时可复用历史，切镜时递增 `generation`。

内置估计器把标有 `endpoints` 的实例三角形作为连接目标，按均匀方向重放中间线段，双面求交，材质场景支持 MASK 裁切。BLEND 的最近命中阈值默认为 0.5，终点按覆盖率加权，连接线段和 `GpuQueries::transmittance` 逐层累乘 1 − α。直接、间接、路径、增强四种配置分别使用一段、两段、固定段数和混合段数。独立查询可用 `GpuQueries`。自定义采样可用 `GpuSparse::new_scene` 和 `run_scene`。这些接口只计算几何采样，不给场景添加光照或降噪。

### 在已有命中上抽取一盏灯

DX12 和 Vulkan 使用同一套接口。先建立光源列表，再为每个视口分别选择抽样方式和是否复用。灯、网格和相机须使用相同的场景原点。下面假设已有采样设备 `device`、查询视图 `view` 和连续帧号 `frame`。

```rust
use tileink::scene3d::sampling::{
    Domain, Sampler, Sequence, Sequences,
    scene::{CandidateBudget, LightStrategy},
    scene::{LightReuse, GpuLights, GpuLightSampler, GpuVisibility, Light, LightDraw,
            LightKind, LightClipmap, LightSelection, PrimaryCamera, RestirLights},
};

let lamp = Light::new(
    LightKind::Point { position: [0., 2., 0.] },
    [5., 3., 1.],
);
let mut lights = GpuLights::new(&device, &[lamp])?;
let mut primary = GpuVisibility::new(&device, [1280, 720])?;
primary.enable_motion();
let mut draws = GpuLightSampler::new(&primary)?;
draws.selection = LightSelection::ReGirClipmap(LightClipmap::default());
draws.reuse = LightReuse::Restir(RestirLights {
    strategy: LightStrategy::Direct,
    budget: CandidateBudget::Fixed(4),
    history_limit: 32, neighbors: 4,
});
let routes = Sequences::default()
    .with(Domain::LightChoice, Sequence::OwenSobol)
    .with(Domain::LightSurface, Sequence::Stbn);
let sampler = Sampler::new(42, routes, 4)?;

// 每帧提交。使用本帧的相机，切镜时增加 generation。
let _hits = primary.run(view, PrimaryCamera::default())?;
let _draw = draws.run(view, &primary, &lights, LightDraw {
    sampler: sampler.frame(frame), index: 0, mask: 255,
})?;
let candidates = draws.output();
```

| 选灯方式 | 行为 |
| --- | --- |
| `LightSelection::LightBvh` | 默认方式。按当前命中的位置和法线逐层遍历光源树 |
| `LightSelection::ReGir(LightGrid::default())` | 在固定世界网格预选候选灯，`origin` 是网格最小角 |
| `LightSelection::ReGirClipmap(LightClipmap::default())` | 跟随相机，对齐世界格点。默认 4 层，层间格宽翻倍 |

ReGIR 每格保留 `slots` 个样本，每个样本从 `candidates` 次抽取中重采样而来。格内允许重复选中同一盏灯。两种网格均在覆盖范围外回退到光源树。多层网格支持 1 到 12 层，`refresh_period` 表示轮换所有槽位需要的帧数，不能超过槽位数。新进入的格子或灯表发生变化时立即刷新。纹理宽度是 X 格数乘槽位数，高度是 Y 格数乘 Z 格数乘层数，均需在设备限制内。

每种选灯方式都能搭配 `LightReuse::Independent` 或 `LightReuse::Restir`。独立抽样是默认行为。复用模式从 `index` 开始取 1 到 64 个初始候选，不能超出每帧采样块。把 `history_limit` 设为 0 可关闭时间复用，最大为 65535。把 `neighbors` 设为 0 可关闭空间复用，最大为 8。两项都关闭时仍对当前像素的多个候选做一次重采样。

重采样的目标值估计几何贡献。空间复用后会重新检查当前遮挡。时间历史保存在 `draws.reservoirs()`，增强模式保留空间复用后的结果，其他模式保留空间复用前的结果。相机切换、跳帧、更新灯表和更换视口会使历史失效。场景变化后要重新提交主可见性，单独修改解析灯只需 `lights.update(&list)?`。

### 自发光网格和天空

可以在提交抽样前附加网格灯和线性 HDR 图。下面的 `instance` 是查询场景中的实例 ID，`pixels` 是从顶部到下方逐行排列的线性 RGB，类型为 `&[[f32; 3]]`。

```rust
use tileink::scene3d::sampling::scene::{GpuEnvironment, MeshLight};

lights.set_mesh_lights(&[MeshLight {
    instance,
    emission: [6., 2., 1.],
    two_sided: false,
}])?;
let sky = GpuEnvironment::from_latlong(&device, [width, height], pixels)?;
let q = glam::Quat::from_rotation_y(yaw_radians);
lights.set_environment(Some(sky.rotated(q.to_array())?))?;
```

`rotated` 接收从贴图到世界的绝对旋转四元数，分量顺序为 XYZW。旋转复用 GPU 上的经纬图与重要性分布，采样方向和反查密度使用同一朝向。使用原生光追视口时，将贴图传给 `Renderer3D::set_ray_environment`，传入 `None` 恢复 `RaySettings::environment`。

网格灯支持每个实例一种发光颜色，直接读取场景中已变形的三角形。天空采用经纬图，顶端朝 +Y，经度从 +X 向 +Z 增加。传入空网格列表或 `set_environment(None)` 可分别移除。解析灯、网格三角形与天空共用最多 1,048,576 个有效叶子。查询视图变化时，包含网格灯的组合表会重新生成。每盏解析灯的 `importance` 调整选中倾向，不改写发光颜色。

### 输出与复用边界

`draws.output()` 是一张 RGBA32F 纹理，包含与视口同尺寸、上下叠放的三个公共平面。

| 平面 | RGB | A |
| --- | --- | --- |
| 0 | 指向发射点的单位向量 | 距离，方向光与天空用最大有限浮点值 |
| 1 | 线性发光 RGB | 从 1 开始的灯号。依次是解析灯、网格实例、天空，0 表示空样本 |
| 2 | 选灯校正权重 W、条件立体角密度、聚光锥衰减 | 整条路径的透过率。掩码为 0 时跳过遮挡查询 |

独立 BVH 抽样时 W 是选中概率的倒数。ReGIR 和 ReSTIR 提供经过重采样的校正权重。后续估计要乘以 W，矩形、网格三角形和天空还要除以条件立体角密度。其他灯的密度字段为 0。空样本和被遮挡的样本都要计入抽取次数。

### 路径空间和候选预算

真实灯表只接受 `LightStrategy::Direct` 与 `LightStrategy::Enhanced(EnhancedLights { .. })`。前者从首个表面直接选灯。后者在 GPU 上抽取包含首尾的 `min_bounces..=max_bounces`，范围为 0 到 7。0 次反弹直接连灯，1 次反弹经过一个中间表面。最后的连灯段不占反弹次数。切换路径域时丢弃旧历史。低层几何测试仍可单独验证间接重连与固定路径重放。

| `CandidateBudget` | 分配方式 |
| --- | --- |
| `Fixed(n)` | 在允许的长度上均匀抽取 n 次 |
| `Split { direct, indirect }` | 直接和间接各用指定数量，间接部分均匀抽取正反弹次数 |
| `Combined { direct, enhanced }` | 一部分只抽直接光，另一部分在含 0 的完整范围抽样。共用一个蓄水池，按混合概率校正重叠 |
| `Adaptive { min, max }` | GPU 读取上一帧候选目标的相对方差、运动长度及可用的材质特征。切镜或遮挡变化导致历史失效时用上限。混合域至少保留两次抽样 |

每个有效分区必须有正预算。每像素最多 64 个候选，预留的最大数量加起始索引不能超过每帧采样块。自适应使用上帧方差提前分配，本帧不按抽样结果中途停止。它是启发式分配，不保证最小方差。

令 L 为允许的长度数。对长度 k，混合概率 q(k) 为各策略选择该长度的概率按候选数加权后的均值。例如直接提案 2 个、统一提案 2 个，允许 0、1、2 次反弹时，三项概率分别为 2/3、1/6、1/6。入池前将 W 乘以 `1 / (L × q(k))`，跨像素和跨帧保留抽中的长度。后续只除以一次输出的规范长度概率 `1/L`。不要再除以 q，也不要把两个覆盖同一域的独立结果直接相加。

`PrefixProposal::Reconnect` 在最后一个中间点按面积重连，立体角密度为距离平方除以活动实例数、实例三角形数、三角形面积和投影余弦绝对值的乘积。更早的中间点与 `Hemisphere` 使用均匀半球。方向重放沿用种子，在当前几何上重新求交。方向射线按二值覆盖率处理透明几何，重连使用线段透过率。掩码为零跳过遮挡查询，仍需找到实际表面。

`Material(Scatter)` 为各次反弹指定同一提案。可选 Lambert 余弦半球、各向同性 GGX 可见法线、理想镜面、介电反射和折射，以及基础层和清漆层的混合。粗糙度取 0 到 1，eta 是入射介质与出射介质的折射率之比。多层提案对同方向连续概率密度求和，对重合的镜面事件单独合并概率质量。落到表面下方的无效反射计为空样本，不能一直重抽到成功。

`PrefixProposal::Surface` 在每个散射顶点使用实际命中的实例、图元和重心坐标。先调用 `request_materials` 或 `set_materials`，然后提交主可见性。Enhanced 可以直接读取完整的首个命中材质。使用 Core、按需遮罩未覆盖当前像素或命中次级表面时，从常驻网格和材质表重新求值。缺少材质行会使该前缀失效。仅采直接光的固定预算无需绑定材质。

Enhanced 追加两层输出。第 3 层是末端表面坐标与总段数。第 4 层 XY 保存种子的低、高 16 位，Y 的第 16 位起为离散事件掩码，最低位对应第一次反弹。Z 是前缀每一步的密度或离散概率质量之积，W 是规范长度概率。求路径和时还要除以这两项。前缀中断输出全零，仍计入样本数。

### 逐次反弹的 GPU 采样

`GpuPathSampler` 沿用主可见性、加速结构和光源表，在每个命中点生成一对候选，供后续阶段使用。这里只生成样本及其概率，不累计辐亮度，不做降噪。

```rust
let mut paths = GpuPathSampler::new(&primary)?;
let budget = PathBudget {
    max_bounces: 5,
    roulette: Some(Roulette { start: 2, survival: 0.8 }),
    exterior_ior: 1.0,
};
let job = paths.run(scene, &primary, &lights, draw, budget)?;
```

`max_bounces` 表示允许到达的次级顶点数，范围为 0–7。值为 0 时仍会在相机命中点生成局部提案。轮盘赌在指定深度生成独立随机数，只有继续路径才把存活概率乘入前缀密度。若已经使用联合前缀密度，不要再除一次存活概率。光源选择、光面位置、散射选择、散射方向和终止各自使用 `Sampler` 对应的维度和序列。

相机按像素的横纵跨度分别初始化位置与方向微分。镜面反射和折射继续传播微分，使用顶点法线的变化近似曲率。粗糙事件及退化方向改用射线锥估计足迹。四组 UV 共享主表面的 mip 和各向异性过滤。法线贴图没有独立微分。透明裁切与材质贴图合计最多绑定 14 页。

粗糙反射和折射使用各向异性 GGX 可见法线，透射使用折射半向量的雅可比。镜面事件的概率质量和立体角密度分开保存。材质提案还包含漫反射、漫透射、独立法线的清漆、Charlie 绒面及三波长薄膜干涉。各层混合比例用于分配样本。只有几何法线允许的方向才能继续，拒绝后保留空样本。

厚度大于零表示闭合介质。首次命中体边界时沿视线反向查询，恢复相机所在的嵌套或相交介质，最多检查 128 个交点。按实例身份保留最多 8 层，后进入的介质优先。离开被覆盖的介质不改变当前折射率。仅透射改变成员。闭合壳体需保持绕序一致，每个体单独实例化。零厚度薄片的透射保持原方向。体吸收和散射尚未建模。

同一顶点的光源和 BSDF 提案共享一次光源 BVH 选取。给定发光体编号，两种方法都对同一方向求值。令 a、b 为选灯概率乘以各自的条件方向密度，光源权重为 `a² / (a² + b²)`。BSDF 提案在自己的样本上交换两项。理想事件只与相同概率测度比较。ReSTIR 的归一化权重不能充当 PDF，不能把两条入口覆盖同一域的结果直接相加。

用 `GpuLightBatch::partitioned` 组合需要相加的不同深度。它检查可见性掩码一致，并要求每个深度恰好有一个策略负责。用 `ContributionPlan::owner` 查询所属请求。重叠提案应在同一 Combined 预算中求混合概率。普通批次仍可单独对照相同深度的不同策略。

主机按深度上限录制命令。GPU 将仍然活动的路径按下一命中点的透射类别从队列两端写入，生成间接调度参数。像素独占路径状态，调度顺序不改变随机地址。`run_with_vertices` 的回调在录制时插入每个深度的 GPU 消费者。读取时检查深度，已经终止的像素保留先前记录。普通 `output()` 仅保留最后一次访问到的顶点。每像素的结果图集占 192 字节，路径状态占 192 字节，两个索引队列合计占 8 字节，另需少量计数器和调度参数。

| 3×4 RGBA32F 图块，行优先 | 通道 |
| --- | --- |
| 0 | 命中坐标 XYZ、终止原因。相机未命中时记录全零 |
| 1 | 散射方向 XYZ、局部 PDF 或离散质量 |
| 2 | 着色法线 XYZ、顶点深度 |
| 3 | UV0、射线锥直径和扩散率 |
| 4 | 入射与出射 IOR、入射栈深、透射标记 |
| 5 | 到达当前点的 log₂ 联合前缀密度、累计存活概率、本段存活概率、离散事件位掩码 |
| 6 | 连灯方向 XYZ、距离 |
| 7 | 光源样本的联合光源 PDF、联合 BSDF PDF、MIS 权重、公开光源 ID |
| 8 | 散射样本的联合 BSDF PDF、联合光源 PDF、MIS 权重、到选定光源的距离，未相交为零 |
| 9 | 两条连接的透过率、选灯概率、光源种类 |
| 10 | 线性基础色 RGB、感知粗糙度 |
| 11 | 实例槽、图元、材质行、反向局部 PDF 或离散质量 |

终止码依次为 0 相机未命中、1 达到上限、2 无效散射、3 轮盘赌终止、4 离开场景、5 材质缺失、6 介质边界不合法。第 0 块的 W 为 0 且第 1 块有有效提案时，表示当前波次仍会继续。

### 共享和存储

`GpuLightBatch::new(&primary, &requests)` 合并选灯器、复用参数、采样索引和遮挡掩码均相同的请求。使用同一个采样序列与帧号调用 `run`，按原请求序号读取 `output`。重复项共享纹理与一次历史推进。不同请求仍独立维护历史，批处理不合并任意估计量。共用灯表的采样器复用最近一次匹配网格、种子和帧号的 ReGIR 结果。更换灯表或网格会失效。多个交替网格会重新调度。

`storage_bytes()` 统计输出与历史的逻辑字节数，不含共享网格、场景、属性图、驱动对齐和在途资源。1920 × 1080 时，Direct 带时间历史约 284.8 MiB。默认 Enhanced 将法线压为两个 12 位八面体坐标，种子、长度、计数与面编号保持整数精度。开启固定选灯后不必保留重选随机数，双历史和输出从 474.6 降至 411.3 MiB。关闭时间和空间复用后只分配一份 Enhanced 记录，约 284.8 MiB。

### 使用真实光源的 Enhanced

```rust
use tileink::scene3d::sampling::{
    restir::Enhancements,
    scene::EnhancedLights,
};

draws.reuse = LightReuse::Restir(RestirLights {
    strategy: LightStrategy::Enhanced(EnhancedLights {
        min_bounces: 0, max_bounces: 3,
        enhancements: Enhancements::ALL,
        duplication: Some(0.1),
        ..Default::default()
    }),
    budget: CandidateBudget::Combined { direct: 1, enhanced: 3 },
    history_limit: 32,
    neighbors: 2,
});
```

`neighbors` 指 0 到 8 轮空间复用。默认在半径 4 像素内配对。可用 `Enhancements::ALL.without(Enhancements::PAIRS)` 禁用互选邻居。其余开关同样可单独关闭。

| 选项 | 启用时 | 关闭时 |
| --- | --- | --- |
| `FOOTPRINTS` | 正反向足迹控制路径共享，阈值为主射线足迹的 `footprint_scale` 倍 | 使用最短连接距离 `min_distance` |
| `FORCE_NEE` | 保留选中的真实灯与发射点坐标 | 按原随机数在接收点重新选择并校正权重 |
| `ALTERNATE` | 主重投影失败后尝试备用位移 | 仅使用主运动矢量 |
| `MARGINALIZE` | 保留最后一轮复用的加权 RGB 和 | 只保留代表样本的加权 RGB |

可将视口大小的 RGBA32F 纹理赋给 `draws.alternate_motion`，XY 为上一帧坐标减当前坐标，单位为像素。没有独立的备用位移时，只在有效重投影附近搜索同一图元。切镜和灯表改变会清除历史。

`duplication` 控制重复样本对历史上限的影响。默认在 17×17 邻域内按起源种子计数，重复越多，允许复用的历史越短。此自适应处理可能引入偏差。设为 `None` 可固定上限。`defensive` 是留给本地样本的最低份额。

`draws.reservoirs()` 的第 4 个平面保存加权可见发光 RGB 与代表样本的透过率。关闭 `FORCE_NEE` 才会增加第 5 个平面用于重放选灯。RGB 是用于验证的采样统计，不能再乘 W。

### 增量更新和时间预算

- 首次提交后可用 `cache.gpu_dirty_transforms(&rows, &slots)?`。保留完整的三层变换图，第二张 RGBA32F 纹理的 X 列出全部变化的零基实例槽。负值填充，重复索引只处理一次。布局重建、版本回绕或姿势变化时仍可能读取全表。拓扑变化时重新提交场景。
- `GpuDistribution` 的 Grid 在完整 `update` 后可调用 `update_rows(&weights, &changed)?`。标记图为 1×高度，X 非零表示重算该行。只重扫变动行的水平前缀，再对全部行重算概率与有效性。
- `sampler.adaptive_budget(Some((1, 0.4)))?` 使用最少一次采样和 0.4 ms 软目标。上限来自 `CameraFrame::draws`。GPU 根据上次提交的时间戳、重投影后的方差、历史置信度和运动调节次数，切镜和无效历史回到上限。`sampler.allocation()` 提供次数、均值、方差和缩放。关闭时传 `None`。需要 GPU 时间戳，与 `detail_budget` 和外部分配纹理互斥。

## 独立验证

报告的 ReSTIR 表使用四个可精确求和的 RGB 候选，比较单次抽样和五种复用配置。静止和移动各录 16 帧，运动残差按重投影对齐。独立测试不包含真实场景的求交或光照计算。

运行 `cargo run --release --example sampling_lab -- target/sampling-dx 120`。Vulkan 使用 `cargo run --release --no-default-features --features vulkan --example sampling_lab -- target/sampling-vk 120`。然后用 `python scripts/sampling_report.py target/sampling-dx target/sampling-vk target/sampling-lab.html` 生成本地报告。采样测试中的吞吐量不代表游戏帧率。

Windows 可执行 `./scripts/run_sampling_regression.ps1 -Output target/sample-base`。再指定独立的 `-Output target/sample-new -Baseline target/sample-base` 检查两个后端的误差、GPU 中位与 P95 耗时、吞吐和逻辑显存回退。HTML 另有十组稀疏路径对照，逐项测量每个开关。独立 FP64 公式、有限域穷举和大样本统计测试只验证所覆盖的分布。

## 大世界与长时间回放

用 `SceneOrigin::near(camera_position, 256.0)?` 选择邻近的世界原点，按场景单位选择网格间隔。初始物体和相机矩阵用 FP64 输入，分别调用 `origin.model` 和 `origin.view_projection`。GPU 动画流可用 `SceneOrigin::world_rows` 生成三行仿射数据和一行平移残差，将它们按槽位分成四个垂直排列的 RGBA32F 平面，交给 `cache.gpu_world_transforms(&rows, origin, dirty)?`。换格后全部槽位重新求值，历史失效。着色器命中位置都相对该原点。世界坐标流为每个活跃实例保留 24 字节的最近有效绝对平移。

默认逐像素反馈。用 `sampler.adaptive_budget_at(Some((1, 0.4)), FeedbackRate::Quad)?` 可以改成每个 2×2 小块共享次数。重投影每帧轮换代表像素，方差跟踪整块均值，每条射线的随机数和可见性仍独立计算。`allocation()` 返回宽高分别除以二并向上取整的预算纹理。细小遮挡变化可能较迟反馈。

在支持硬件射线查询的 Windows 设备上运行 `python scripts/query_regression.py target/query-base`，然后用 `python scripts/query_regression.py target/query-next --baseline target/query-base/summary.json` 比较。每项默认测 1003 帧，记录 FPS、GPU 中位、P95、P99、最大耗时和堆用量，保留每帧计时。按同一台设备、同一驱动和电源配置比较。吞吐量不包含光照积分、降噪和呈现。加上 `--max-frame-ms` 可检查单帧上限，包括飞行场景的预热帧。`--max-first-gap-ms` 单独限制飞行场景第 0 帧和第 1 帧完成时间的间隔，包含 CPU 准备。报告分别列出运动与重建位置误差。

在有 `nvidia-smi` 的 Windows 机器上，可用 `python scripts/query_cold_start.py target/startup-study/final --baseline target/startup-study/before` 检查冷启动。两个目录各需预先放置 `dx12/query_flight.exe` 和 `vulkan/query_flight.exe`，基线目录先独立运行同一脚本生成数据。每次用独立的应用缓存和新进程，保留驱动缓存。默认每端 100 次，报告首帧、每次最慢帧和全部帧的 GPU 分位数，并检查着色器摘要和计算结果。运行时按批准备缺失管线，同一批只验证一次 DXC，最多并行编译六个着色器。独立原生管线可并行创建，全部成功后再发布。

## 加载场景时预编译

DX12 和 Vulkan 可以在资源加载时编译接下来要用的动态计算管线。采集时在同一设备上执行完整的代表性场景，包含动画和打算使用的 TLAS 或 PTLAS。只记录成功提交的动态内核，重复布局只收录一次。预编译不创建场景、不推进采样历史。RGBA32F 初始数据直接通过纹理传输上传。

```rust
// 开发时，在第一笔场景提交之前开始采集。
ctx.begin_pipeline_capture()?;
// 按正常流程加载和运行场景。
let manifest = ctx.finish_pipeline_capture()?;
std::fs::write("forest.pipelines", manifest)?;

// 之后的进程在创建同后端设备后加载可信清单。
let planned = ctx.start_pipeline_warmup(&std::fs::read("forest.pipelines")?)?;
// 同时在主线程创建网格、纹理和实例。
let installed_now = ctx.finish_pipeline_warmup()?;
```

清单含应用提供的着色器源码。仅加载自己构建或验证过的清单，按后端和场景版本管理，着色器或布局变化时重新采集。清单和设备的字节码、驱动管线缓存分开存放。每台逻辑设备只允许一项预热任务。首次提交优先等待本批需要的模块。其他模块可以继续在后台编译。主动调用 `finish_pipeline_warmup` 可以将等待和编译错误留在加载阶段。该调用返回本次安装的数量，已提前安装时为零。DX12 验证模式会立即等待以隔离调试消息。

通过 `start_pipeline_warmup_prioritized(&bytes, &["compose_joints", "deform"])` 指定入口名或布局键的优先顺序。实际提交优先于排队任务，已经进入驱动的编译无法被抢占。`pipeline_warmup_progress()` 返回本轮需要新增的布局数、编译成功数、失败数和已安装数。成功数包含已安装项，任务结束后返回 `None`。

### 采样输入和性能诊断

DX12 和 Vulkan 都可使用 `SamplingDevice::upload_reusable` 加载需要反复访问的静态浮点网格。它在加载时增加一张临时图和一次计算派发。单次上传使用 `upload`，GPU 生成的输入可直接绑定。

- 在创建资源前通过 `NativeContext::track_allocations()` 开始记录。`snapshot()` 包含设备上本线程跟踪到的分配、内存类型、大小、存活量和峰值。较早创建的资源、外部导入和驱动内部开销不计入。
- 在创建采样设备前调用 `ctx.set_pass_profiling(true)?`。用 `submission.wait_with_gpu_profile()?` 在提交完成时取得时间戳、资源和派发屏障区间。逻辑带宽按绑定范围或传输量估算，不能用作硬件带宽计数。性能基线应关闭诊断。
- 给 `query_flight` 指定 `TILEINK_QUERY_PROFILE=flight.json`，再运行 `python scripts/query_profile.py flight.json` 查看第 0 和第 6 帧的 CSV。`TILEINK_QUERY_ALLOCATIONS=memory.json` 可单独导出分配快照。

使用 `query_flight tlas` 复测时先设置 `TILEINK_QUERY_PIPELINE_RECORD` 为可写文件名。下一次启动时取消该变量，将 `TILEINK_QUERY_PIPELINE_MANIFEST` 设为同一文件。若修改为 `ptlas`，请另存一份清单。

### 固定实例和动态网格

场景提交成功后，局部空间中只改变骨骼或 Morph 的帧可用 `cache.gpu_poses()?`。GPU 沿用已提交的实例变换，重新计算网格边界、可见性和运动。普通 TLAS 同时复用已有描述，PTLAS 仍要更新受影响的分区。实例移动时使用 `gpu_transforms` 或脏列表，世界坐标重定位使用 `gpu_world_transforms`。跳帧和切镜后会重新写入完整的历史变换。

`BuildPolicy::pose_top_refits` 默认为 `None`，沿用 `max_refits`。只有确认形变长期局限于固定区域时，才建议单独延长顶层更新时间。底层网格的重建周期保持不变。结构始终由调用方选择。

- 逐命令诊断的 `compute_invocations` 包含工作组填充线程。设备未提供统计时该字段为空。构建命令下的 `blas` 与 `tlas` 或 `ptlas` 是子区间，不能再加到总耗时上。
- 对支持驱动编译统计的 Vulkan 设备，可在创建上下文前设置 `TILEINK_QUERY_EXECUTABLE_STATS=1`。驱动报告的寄存器数只能描述编译结果。采集会改变管线创建行为，复测性能前清除该变量。
- 分别运行两个后端的 `sampling_lab`，再用 `python scripts/query_quality.py target/dx-report target/vk-report` 检查统计和收敛。将两个后端的 Release 示例分别存放，再运行 `python scripts/query_scale.py --dx12 target/dx --vulkan target/vk --output target/scale`。两种测试都仅验证采样相关数据。
