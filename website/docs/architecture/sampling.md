---
title: 独立采样
---

# 独立采样

`tileink::scene3d::sampling` 负责决定取多少样本、从哪里取、每个样本的概率和权重。仅创建计划不会提交 GPU 任务。在 Studio 中按视口开启光追。

## GPU 光照传输

RR 使用 RTXPT 引导。表面运动和镜面反射运动单独传递，平滑界面可以提供透射路径的信息。

`scene::GpuTransport` 共用混合、实时路径与参考积分。每个视口保留一份实例。下例使用已经提交的主命中，最多追踪三次次级命中。

```rust
use tileink::scene3d::sampling::scene::{
    GpuTransport, TransportMode, TransportSettings,
};
let mut transport = GpuTransport::new(&primary)?;
let mut settings = TransportSettings {
    mode: TransportMode::Hybrid,
    ..Default::default()
};
settings.rays.max_bounces = 3;
transport.render(scene, &primary, &lights, settings)?.wait()?;
```

跨帧保留实例，每帧更新可见性和 `settings.frame`。Hybrid 使用主命中，也可用 `render_raster` 提供匹配的外部图集。Path 从相机发射射线，在首命中生成所需引导数据。`signals(&primary)` 提供匹配的信号，输出辐射度保留原始采样结果。

原生视口可开启 `RaySettings::path_guiding`。运行 `reference_trace live` 时可设置 `TRACE_GUIDING=on`。引导使用上一帧的世界空间方向分布，与当帧辐射缓存分开选择。

原生视口的 `pbr::Scene::render_rays` 自动为 Hybrid 光栅化像素中心的实例和图元，再解析为后续阶段共用的主命中。相机、场景和历史代数不变且无需运动数据时，会复用解析结果。Alpha 裁剪和混合覆盖会在写深度前按首命中阈值筛选，和光追使用相同的基础色贴图、顶点及材质透明度。混合覆盖的阴影仍按每层透明度衰减。RR 复用主命中和光照阶段的引导数据。固定拓扑的变形网格与光追加速结构共用当前姿态，视锥外的实例仍会投射阴影并出现在反射中。混用顶点布局、由 GPU 生成实例变换、缺少图元编号或编号超出打包范围时，保留硬件射线查询。实体介质边界逐像素精确查询。没有时序依赖的 Path 省去单独的中心可见性阶段。

在 Studio 的 Hybrid 相机选择 Direct lighting → Deferred，或设置 `pbr::RaySettings::direct_lighting` 为 `pbr::DirectLighting::Deferred`，可将首表面直接光与散射合并。有效解析光源不超过 64 盏时，方向光、点光和聚光在局部最多 8 盏时逐灯计算，超过局部上限用光源树采样。面光、发光网格和环境继续采样。有多种光源的场景里，漫透射薄片用双面光源树选灯。其他表面逐灯计算后若只剩环境光，直接对环境采样。阴影用射线查询。融合路径无需直接光全屏图。

固定预算且支持光栅可见性时，Hybrid 可将 Deferred 与 RR 组合使用。Megakernel 支持 1–4 SPP，Local 配合降噪支持更高采样数。首样本复用光栅命中，其他样本分别测试亚像素位置。混合光源下，分离光照分量的路径通过光源树抽取一个直接光样本。

内置 RR 只接收一份合并的 HDR 图像以及反向 Z 深度、两种运动、两种反照率和法线与粗糙度。第三方滤镜可独立请求分离光照。

每个视口的 `bounces` 是首表面之后的交互上限，反射、折射和 GI 共用，默认 4。Deferred Hybrid 会根据全场景的材质和灯光跳过无效计算，镜头外的物体仍参与反射。Path 和 Deferred Hybrid 可在 Studio 的 **Indirect paths** 中选择 **Russian roulette**，在 Blender 勾选同名开关，或设置 `path_roulette: true`，按路径权重随机终止。在 1 SPP 的 Path 融合降噪模式下，如果没有发光表面、面光源、介质、镜面透射和缓存，粗糙表面反弹的光线命中下一个表面后，就可以在着色前做第一次轮盘。首表面直接光和这段反弹直接看到的天空完整保留。其他路径沿用着色后的轮盘。继续的路径按概率倒数补偿。只有当前采到的玻璃或水面透射跳过本次轮盘。连续透射逐次保护，后续反射或漫反射恢复正常判断。反弹上限不变。此选项不改变相机 SPP，可能增加单帧噪声，默认关闭。反弹上限低于 2 或 Hybrid 使用 Integrated 时忽略。Path 可以与 ORCA 同开。种子路径不参加轮盘，复用成功的路径直接采用缓存的间接光，其余路径按设定的阈值参与轮盘。

**Threshold (%)** 决定哪些间接路径一定继续。Studio 用百分比，默认 25%，对应 Blender 和 Rust 的 `roulette_threshold` 为 `0.25`。例如填 5%（`0.05`）时，吞吐量最大通道达到 0.05 的路径一定继续，0.025 的路径有一半机会继续，最低继续概率为 1/8。降低阈值会保留更多弱路径。

在 Studio 的 Ray tracing → Path schedule 中，Scene 和 Game 相机可分别选择 Local。也可以设置 `pbr::RaySettings::schedule`、`GpuTransport::schedule` 或 `GpuReferenceTracer::schedule` 为 `PathSchedule::Local`。Bevy 项目使用 `rays::Options::local_paths`，不能同时启用 `wavefront`。默认仍为 Megakernel。用 `Renderer3D::ray_schedule()` 或底层对象的 `active_schedule()` 查询当前输出所用的调度。反弹上限低于 2 时没有可压紧的后续路径，使用 Megakernel。

Local 适用于 Hybrid（Integrated 和 Deferred）、Path 和离线 Reference。每个 40×40 像素区域分别收集存活路径。通常在第二次间接命中后压紧。Vulkan 上使用标准材质、无贴图、无实体介质且只有环境光时，关闭轮盘会把压紧推迟到第三次间接命中。各条带与各样本复用全精度路径缓冲。多采样按原顺序累加，已经分裂的焦散分支留在同一次调度内。分块灯光在屏幕顺序下计算。自适应分配、路径引导、缓存与降噪仍遵守各自的适用条件。选择 Local 不会改变直接光模式、采样预算或轮盘设置。


单个方向光加环境光、固定层级的基础色贴图和规则二值裁剪是 Local 可以优化的另一类场景。Hybrid Deferred 和符合条件的 Path 都支持 1 SPP、关闭轮盘的标准粗糙材质，无镜面透射和体介质。叶片仍可双面漫透射。不透明表面保留独立的光源选择采样维度。增加光源、更换材质或改变输出要求时会重新判断。

DX12 和 Vulkan 默认用 `PathEntry::Compute` 发射融合的 Local 路径。符合条件的单样本 Path 可以在一次调度中完成相机求交、各次反弹和 RR 引导输出。各路径仍用硬件内联光追。省去队列后，驱动报告的显存用量仍可能增加。

调用 `renderer.set_path_entry(pbr::PathEntry::RayGeneration)` 可请求 RayGen。设备、调度尺寸或算法不支持时使用 Compute。`renderer.ray_entry()` 返回最近一次输出实际使用的入口，切换偏好不会清空历史。`ray_schedule()` 返回调度方式，融合后的单次调度显示为 `Megakernel`，Local 偏好仍保留。

着色器根据当前材质表和光源选择变体。只有确认整个材质表无需实体介质栈时才省去体积计算，只有没有 IES 配光时才省去配光表查询。更改材质或配光会在下一次渲染时重新选择。

当视口只需要首个光栅命中时，光照阶段从实例和三角形编号重建表面，随即解码材质。光栅边界存在歧义时仍使用硬件求交。

DX12 保留分段调度。符合条件的 RAW 路径将区域内像素位置和实例槽无损合并，最多支持 2²⁰ 个实例槽，超出时使用常规记录。

Local 根据整个场景决定保存哪些路径状态。标准无贴图材质只需保存已命中的实例、三角形、重心坐标和距离，恢复时直接重建几何，无需重复追踪。纯环境光下已命中的路径可省去上一个接收点的信息。多层标准玻璃保留有序的实例栈，从材质表恢复折射率。需要贴图足迹、材质图或介质自由程时仍保存对应的完整状态。

`indirect_denoise` 按 GI、反射、折射分别设置空间降噪强度（0 到 1），默认全部关闭。三个分量共用相机完整采样预算。仅适用于固定 1 到 4 SPP、Raw、Megakernel 或 Local 的 Deferred Hybrid。实际自适应分配、路径引导、焦散分支或不支持光栅可见性的场景沿用 Integrated。若同时请求非零空间降噪强度和 SDK 降噪，使用 Integrated 和 SDK 降噪。

点光、聚光和矩形支持 `Light::lumens`，方向光支持 `Light::lux`。点光可绑定 Type C、TILT=NONE 的 IES 文件。全景贴图可用 `GpuEnvironment::from_hdr` 读取 Radiance RGBE。

`PathSampling::Stratified` 对相机、选灯、散射分量和方向等用途分别扰动二维 Sobol 序列。固定种子、像素、帧号和路径配置时，从 128 增加到 144 SPP 会沿用前 128 个样本的取样值。每次渲染仍从头计算。单张图的误差可能因少数高亮路径而波动。

在 Hybrid Deferred 的 Local 路径上，使用分层采样和分离光照信号的降噪器时，如果 HDRI 的能量集中在很小的区域，环境光采样会把更多样本分给这些高亮区域。首个交点的光源方向和散射方向分别在 2 × 2 像素内分层。环境光的纬度采样沿横纵两个方向交错，减少相机移动时沿像素列聚集的阴影误差。选灯仍使用完整的环境光功率，采样数和反弹次数不变。

路径传输选择 `PathSampling::Adaptive` 时，可在 `GpuTransport` 或 `pbr::RaySettings` 设置 `adaptive_target_error`。默认值 0.01 约束预计保留样本的 `log2(1 + Y)` 标准误差，Y 是线性亮度。0 禁用提前停止。1、2 SPP 固定使用完整分层预算，3 SPP 起只在历史可靠时减少路径。诊断纹理 `allocation_history()` 的第四分量记录实际配额，未启用分配时返回 `None`。历史预测可能遗漏罕见高光。

在 DX12 或 Vulkan 上先提交主可见性、材质和光源，再调用 `GpuReferenceTracer::new(&primary)` 与 `render(scene, &primary, &lights, settings)`。等待末次提交后读取 `output()` 的浮点线性 RGB。Alpha 为有效样本比例，低于 1 时不能用作参考。每次调用从零开始，支持最多 32 次次级命中。

仓库根目录运行 `python scripts/reference/run.py --blender blender` 可生成原始模型、Cycles 对照、两端 EXR、PNG 和误差报告。`--scene` 支持 workshop、automotive、interior、machine、glass。默认三帧，使用 OptiX。可加 `--cpu` 让 Cycles 在 CPU 上运行。Tileink 的路径仍在 GPU 上计算。

Path 的 RR 每帧只使用一个抖动的引导位置。最多三层表面参与引导生成，最后执行一次重建。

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

## 光追视口曝光与色调映射

DX12 和 Vulkan 的光追视口默认使用固定曝光和 ACES 近似曲线。若相机要在室内和室外之间切换，可以在 `Renderer3D` 上选择自动曝光。下例使用 Hable 曲线，并将自动增益限制在 −4 到 +6 档。

```rust
renderer.set_ray_display(pbr::RayDisplay {
    tone_map: pbr::RayToneMap::Hable,
    auto_exposure: Some([-4.0, 6.0]),
})?;
settings.exposure = 0.6;
```

在自动模式下，`RaySettings::exposure` 表示曝光补偿。GPU 在重建后对当帧 HDR 画面缩图测光，计算对数平均亮度，先限制自动增益，再加补偿，总增益限制在 ±6 档。设为 `auto_exposure: None` 时直接使用固定曝光。两种模式都只在显示时转换一次 sRGB，不更改 `ray_output()` 的线性数据或重建历史。

## NEE-AT 直接光选灯

DX12 和 Vulkan 的 `pbr::RaySettings::nee_at`、`GpuTransport::nee_at` 以及 Bevy 的 `rays::Options::nee_at` 默认关闭。开启时使用 Path、1 SPP、分层采样、联合 MIS 和 Local 或 Megakernel。可搭配 RR 和路径轮盘。请关闭 ReSTIR PT、辐射缓存、路径引导、焦散分裂、顶点合并和光子估计。Blender 可在相同条件下勾选 **NEE-AT**。场景播放器接受 `--nee-at` 和 `--no-nee-at`。

全局表结合当前功率和上一帧的反馈。紧邻且能量相近的发光三角形可共享选灯项，每组保留全局采样机会。选中一组后仍按真实三角形、纹理和遮挡求值。同一视图中灯位或功率改变时，更新后的灯优先按当前功率取样。新出现的表面也能通过本帧空间网格找到附近的灯。

物体和深度检查通过后可使用重投影的 8×8 局部表。光线扩散时逐步降低局部占比。首交评估四个候选，失去局部支持的后续反弹评估两个，每次最多检查一次阴影。存在折射材质时，附近面光源还可引导首个漫反射方向，光路仍实际经过玻璃。直接光和反弹命中共享采样概率。历史只影响选灯。`nee_at_history_index()` 返回可用的连续反馈帧数，重置时为 0，关闭或不足两个光源时为 `None`。

PBR 的自发光贴图在两种选灯方式下都进入直接光采样。三角形内四个等面积区域的中心用于估算功率，照明时按实际采样点插值 UV 并读取贴图。底层显式 `MeshLight` 仍使用调用方提供的恒定辐亮度。

## ReSTIR PT Enhanced

在原生 DX12 和 Vulkan 上，`pbr::RaySettings::restir_pt` 和 `GpuTransport::restir_pt` 默认为 `None`。使用 Path、每像素 1 个分层样本、联合 MIS 和 Local 或 Megakernel 时，可以设为 `Some(RestirPtEnhanced::default())`。关闭辐射缓存、路径引导、焦散分裂、顶点合并和光子估计。可与俄罗斯轮盘、RR 配合。独立高采样参考图请保留 `None`。

- `spatial_reuse` 默认开启。8×8 工作组的边界随帧平移，像素可以与原边界另一侧的邻居配对。每个像素只重放对方选中的路径，两端共享正反向权重。屏幕两端不会互相配对。
- 当 `max_history` 大于 1 时，额外统计每个像素周围 17×17 区域中来自同一源像素、同一帧的重复路径，降低重复路径的历史权重。结果直接写入历史记录，无需额外纹理。
- `max_history` 限制历史样本相对于新样本的权重，范围为 0 到 255，默认 1。设置为 0 后仅做空间复用，释放两块历史缓冲。需要至少一种复用方式。开启历史时每像素需要 2 × 64 字节，原生 1080p 约 253 MiB。
- 直射和间接光进入同一蓄水池，保留光源采样与 BSDF 命中天空和发光表面的贡献。重放会重算可见性，介质边界之后沿用原路径。历史和降噪各自维护。运动、遮挡变化和低采样噪声仍可能影响细节。
- 路径会在正反向足迹都满足条件的首个顶点重连。此前没有合适顶点时，直接光样本保留原光源，天空样本保留方向。当前像素重新计算光源概率和遮挡。
- 时间复用按上一帧姿态投影。前景移开时，还会根据遮挡物的运动寻找背景。像素跨过相邻三角形仍可能复用，前提是表面位置和法线相容。动态几何在 RAW 下也可能需要额外的姿态存储。支持的 32 线程波前可分担逆向重放，采样预算不变。
- 用 `Renderer3D::ray_transport_output()` 读取同一帧插件处理前的线性辐射度，用 `ray_output()` 读取处理后的结果。`restir_history_index()` 返回连续历史帧号，重置时为 0，未分配历史时为 `None`。每个像素还要通过重投影检查。

Blender 选择 **Path → 1 Sample → Radiance cache Off**，勾选 **ReSTIR PT Enhanced**。切换到不兼容的模式会暂停复用，保留已选参数。建议分别比较插件处理前后的误差和帧时间。重采样会增加光线查询，降噪后收益随场景变化。

## ORCA 当帧间接光缓存

`RadianceCache::Native` 为默认值，对应界面里的 Off。试用 `RadianceCache::Orca { seed_percent: 6.25, voxel_size: 0.0625 }` 时，设置 `GpuTransport::set_cache` 或 `pbr::RaySettings::cache`。按比例手动指定种子像素数，`voxel_size` 为世界空间最小单元的边长。所有像素独立追踪相机射线，符合条件的漫反射次级命中可以复用本帧种子的间接光。未命中时继续追踪。共享可能改变局部间接光，参考图请使用 Off。

启用缓存需要 Path、Local、分层采样、1 SPP 和至少两次反弹，关闭轮盘、引导、焦散分裂与光子功能。种子比例大于 0 且不超过 100%。100% 直接走无缓存路径。时间降噪的历史独立维护。

在支持共享 RR 引导的二值裁剪路径上，种子像素独立完成追踪。其他像素到达首次间接命中后，只有仍需追踪的路径进入后续队列。切回 Off 时，不会分配这条路径的缓存网格。

## GPU 场景查询

用 `device.supports_ray_queries()` 检查 DXR 1.1 或 Vulkan 内联射线查询能力。Vulkan 还需要存储缓冲区数组的非统一索引，呈现设备需请求 `PresentationOptions::ray_queries`。示例中的 `scene` 就是绘制时使用的 `Scene3D` 或 `pbr::Scene`，`target_id` 是目标实例的场景 ID 或 `motion_id`。相机需使用有限远平面，裁剪深度为 0 到 1。

对于共用同一张重复纹理、带正 Alpha 裁剪阈值的变形网格，Tileink 可以用透明度微映射提前排除完全透明的区域。叶缘和其他不确定的区域仍执行原始着色器测试。只改变顶点位置时可复用微映射，透明区域改变时重建。连续混合保持原有计算。

Vulkan 需要在创建设备时启用透明度微映射扩展。DX12 需要 DXR 1.2 和支持现有着色器管线标志的运行库。宿主程序在启动时选择运行库。Blender 构建脚本的 `-AgilitySdk` 参数接收解包后的微软 Agility SDK 1.620 目录。脚本为 DX12 程序导出 SDK 版本和路径，并在其旁边部署 `Tileink.D3D12.620/D3D12Core.dll`。导入设备仍使用宿主运行库。不支持微映射时保留原有逐次命中测试。

```rust
use tileink::scene3d::sampling::{
    SamplingDevice,
    scene::{GpuVisibility, PrimaryCamera, QueryCache, QueryFlags},
};

let device = SamplingDevice::new(&context);
let mut cache = QueryCache::new(&device);
let mut primary = GpuVisibility::new(&device, [640, 360])?;
primary.enable_motion();
for view_projection in cameras {
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let camera = PrimaryCamera { view_projection, ..Default::default() };
    let _job = primary.run(view, camera)?;
    let hits = primary.hits();
}
```

绘制和查询共享索引网格。先提交骨骼或形态变形，再准备查询视图。用 `view.instance_id(hit)` 还原场景 ID，槽位可能变化。遮罩为零会排除实例。`Scene3D::tracked_queries` 可按改动日志更新默认策略下的刚体。带回调的接口会逐一检查实例。`RayLod` 可限制距离、误差和页预算，磁盘缺页时在后台读入，期间继续用完整粗层。需要精确拓扑时先轮询 `mesh.prefetch_exact()?`，直接请求未预取的原网格可能等待磁盘。

### 选择光追几何

`pbr::RaySettings::geometry` 默认使用 `RayGeometry::Tileink`。选择 `RayGeometry::RtxMegaGeometry` 后，DX12 经 NVAPI、Vulkan 经 `VK_NV_cluster_acceleration_structure` 构建三角形簇和簇 BLAS。先用 `SamplingDevice::supports_rtx_mega_geometry()` 查询当前逻辑设备。未支持时会返回错误。独立查询使用 `cache.set_ray_geometry(...)?`，实际模式和唯一簇数分别由 `view.ray_geometry()` 和 `view.ray_clusters()` 给出。

加载新资产时用 `Mesh::with_spatial_ray_clusters(ctx, vertices, indices, attributes)?` 预先做空间分组。已有分组时用 `Mesh::with_ray_clusters(ctx, vertices, indices, attributes, ids)?`，每个原始三角形对应一个 `u32`。相同编号的面可不连续，每簇最多 256 个三角形和 256 个不同的顶点索引。给普通网格打开簇光追时沿用连续三角形范围。两种后端都保留原始命中编号。分簇本身不改变精度，不会主动删减反射、阴影或间接光需要的屏幕外几何。

上传前通过 `ctx.set_mega_geometry_settings(scene3d::MegaGeometrySettings::default())?` 设置参数。上下文的克隆共用设置。自动簇默认最多 128 个三角形和 128 个顶点，简化组目标为 32 簇，连续 LOD 空间树最大分支数为 8。改动这些布局参数后需要重新上传网格。自定义面编号的分组始终优先。使用连续 LOD 时，将 `ctx.mega_geometry_settings().lod_error_pixels` 赋给场景的 `max_error_pixels`，初始为 1。

`clas_pool_mib` 与 `geometry_pool_mib` 默认各 2048 MiB，按需增长。零会关闭对应的闲置保留。当前帧和未完成的命令保留所需资源，可以超过目标。`ctx.mega_geometry_usage()` 分别报告簇加速数据及受管顶点、索引的逻辑字节。纹理、图集、临时缓冲、TLAS 和 RR 另计。

可通过 `SamplingDevice::supports_opacity_micromaps()` 确认硬件能力。受支持的动态镂空网格使用 Tileink 烘焙的不透明度微贴图（OMM）。UV0 各分量为 0 或 1 时，角点顺序可以不规则。只跳过能证明完全透明的区域，其他位置仍由着色器判断。`view.opacity_mapped_triangles()` 不重复统计共享网格和姿态的实例。

**几何精度与光追结构可独立选择。** 用 `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?` 为网格创建层级。`pbr::Scene::max_error_pixels` 为零时保留原始三角形。正值允许光栅和光追共用一组完整的细化页。`Renderer3D::ray_scene()` 返回上一次光追绘制实际用到的几何，独立的 `Scene::queries` 仍遵循调用方的查询策略。简化后，命中实例 ID 仍指向原对象，三角形编号属于当前页。

`Renderer3D::set_lod_cache_budget(bytes)` 约束空闲页和对应静态底层加速结构的总字节数。默认 64 MiB，零表示不保留空闲页。预算不会降低在用几何的精度。投影误差只衡量相机空间的几何近似，无法约束放大反射或阴影位移。对照渲染请使用零误差。

外部求值的动态网格可用 `deform::Stream::from_lod_vertices(&mesh, vertices)?` 跟踪相对绑定姿态的位移范围。共享姿态的实例按每个细化组取最高需求。没有有效位移范围时使用完整网格。RTX 动态网格可复用簇模板，带透明度微贴图的簇直接构建。两条路径都只更新位置发生变化的簇。

外部程序已经算好顶点位置和法线时，可用 `deform::Stream::from_evaluated_vertices` 创建每顶点 32 字节的姿态流。固定拓扑下按原顶点顺序调用 `update_vertices`。快照返回零切线。需要让 GPU 蒙皮或形态变形写入切线时，使用 `Deformer::stream` 或 `Stream::from_vertices` 创建每顶点 48 字节的完整姿态流。

多个流一起更新时，在帧间保留一个 `deform::VertexUploads::default()`。每帧只把有变动的流放入 `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`。每个流只传一次，所有顶点按绑定顺序排列。空批次、重复目标、跨设备或无效姿态会在提交前报错。可立即复用 CPU 暂存区，同队列的绘制依次读取新姿态。GPU 蒙皮使用 `deform::evaluate_batch`，共享同一份 `&Pose` 的多个部件只生成一份关节矩阵，仍分别输出顶点。

Path 使用普通 TLAS 时，同一实例上共同运动的多个材质部件可以共享一个底层加速结构。运动历史为每个这样的实例保存一份变换矩阵，保留各部件的独立命中编号和顶点姿态。如果连续两帧的部件分组改变，重投影按上一帧的分组查找矩阵。DX12 在同一构建阶段批量切换独立姿态副本的资源状态，在复制完成后再构建加速结构。

普通 TLAS 构建完成后，如果只更新姿态，实例变换、材质和可见性等都没变，场景会同时复用实例描述符和着色器实例表。此时 `SceneStats::upload_bytes` 可以为零。这个计数不包含单独提交的顶点数据。变化的网格仍会更新包围盒和加速结构，时序重投影仍可读取上一帧顶点。

Hybrid 与 Path 可通过 `pbr::RaySettings::tlas` 传入 `TlasPolicy`，与 `geometry` 及几何精度独立。`renderer.ray_scene()` 返回的快照可以查询 `tlas_mode()`、`partition_count()` 和 `acceleration_bytes()`。`stats().partitions_touched_upper_bound` 为更新分区数量的上界。顶层分区可减少未变化区域的更新，但仍会影响光线遍历成本。对比时应把构建、光照和整帧分开计时。

每个查询缓存通过 `cache.policy.tlas.mode` 选择顶层结构，默认 `TlasMode::Standard`。需要 PTLAS 时显式指定 `TlasMode::Partitioned`，分组容量 `group_size` 默认为 256。可用 `device.supports_partitioned_queries()` 检查能力，设备不支持或分区数超限会返回错误。通过 `view.tlas_mode()`、`view.stats().partitions_touched_upper_bound` 和 `view.acceleration_bytes().total()` 检查模式、更新范围及显存。

每个查询缓存默认使用普通 TLAS。游戏可以在加载关卡时检查设备能力，明确选择 PTLAS。只要调用方没有更改模式，实例数量、运动比例和帧时间都不会改变选择。实例更新、容量不足或达到更新次数上限时，仍可更新或重建同类型的结构。开发者显式更改模式需要完整构建，建议放在加载阶段。

两种结构共享 BLAS。增删一批刚体时可以复用空槽，只上传受影响的实例。PTLAS 完整构建时，CPU 根据已有的实例原点沿最宽轴递归切分，每个切点都对齐分区容量。仅在 GPU 上有最新变换时由 GPU 按 Morton 码分组。容量内的增量更新沿用原分区。大量实例同时移动时建议实测两种模式。

DX12 和 Vulkan 的 PBR 视口使用普通 TLAS 时，可以根据形变和 GPU 时间戳维护动态 BLAS。每个符合条件的 BLAS 用 128 个固定角点估算重新划分的收益。可选重建按近期纯增量更新耗时的 P90 调度。超过预算时继续使用新姿态做增量更新，长期满载可能推迟重建。首次构建和拓扑变化仍可能产生耗时尖峰。

未取得可靠反馈或不支持该路径时，Path 视口仍会错开多个动态 BLAS 的周期性重建。每组按实际更新次数单独计数，未变化的组不计次。变动的部件当帧生效。

`cache.policy.growth` 可选 `Growth::Exact`、`Step`、`Balanced`（默认增长 12.5%，向上对齐 4 个槽位）或 `Percent(100)`（翻倍）。`min_capacity` 单独设置最低容量。预留槽引用有效 BLAS 并设置零遮罩，扩容时重建 TLAS。用 `view.capacity()` 和 `view.stats()` 查看容量、更新类型与上传量。GPU 大小报告就绪后可用 `cache.compact_static()?` 安排静态 BLAS 压缩。连续帧中通过上一帧变换和变形顶点计算重投影，储备池仍会复查已选路径。结构变化会重置历史。

### 独立主可见性

只需要最近命中时，创建一次 `GpuVisibility::new(&device, size)?`，逐帧调用 `run(view, camera)`。设置 `PrimaryCamera::reverse_z` 支持反向深度和无限远投影。`hits()` 在四个竖排平面中保存法线与距离、实例与三角形编号和重心坐标、像素运动、世界位置和有效位。

- `enable_motion()` 记录刚体、骨骼和形态变化。`enable_surfaces()?` 输出 3×3 图集，包含世界空间切线基、顶点色、四套 UV 与梯度。
- `set_materials(atlas, materials)?` 同时开启表面重建并生成 4×4 参数图集。材质变化后重新设置。这里不计算光照或降噪。
- `inspect(Some(DebugView::Barycentrics))?` 启用单独诊断图，`inspect(None)?` 关闭。以上阶段共享一次主查询。

完成首次提交后，固定拓扑实例可用 `cache.gpu_transforms(&rows)?` 接收三层 RGBA32F 仿射行，按命中槽顺序排列。变形角色应先提交骨骼与形态更新。GPU 检测变化并生成原生描述符，PTLAS 更新只提交变换或姿势改变的记录。普通 TLAS 在容量匹配时复用顶层存储，队列屏障保证之前的查询先完成读取。超出容量或切换布局需要重建。GPU 上重新分组时，Morton 单元内的次序可能变化。稀疏更新统计给出触及分区数的上界。CPU 仍负责拓扑、资源分配和调度。

配置阶段可以用 `set_packed_surfaces(true)?` 选择四平面压缩属性，或用 `request_materials` 选择四平面 `MaterialOutput::Core` 和按像素需求掩码。对大范围 UV 或精度敏感数据保留全精度。

固定拓扑可用 `edit_transforms` 按槽提交稀疏变换。`run_queued` 在不透明或仅常量裁切场景直接查询。使用透明度贴图时，GPU 抽取 64 个位置。有效射线少于 16 条且覆盖至少三个有符号主轴时，压缩射线并按区间和方向分组。其他情况按屏幕坐标追踪。两条路径都会检查完整输入。建议与直接查询对比成本。

### 在已有命中上抽取一盏灯

DX12 和 Vulkan 使用同一套接口。先建立光源列表，再为每个视口选择抽样方式。灯、网格和相机须使用相同的场景原点。下例假设已有采样设备 `device`、查询视图 `view` 和连续帧号 `frame`。

```rust
use tileink::scene3d::sampling::{
    Domain, Sampler, Sequence, Sequences,
    scene::{GpuLights, GpuLightSampler, GpuVisibility, Light, LightDraw,
            LightKind, LightClipmap, LightSelection, PrimaryCamera},
};

let lamp = Light::new(
    LightKind::Point { position: [0., 2., 0.] },
    [5., 3., 1.],
);
let lights = GpuLights::new(&device, &[lamp])?;
let mut primary = GpuVisibility::new(&device, [1280, 720])?;
primary.enable_motion();
let mut draws = GpuLightSampler::new(&primary)?;
draws.selection = LightSelection::ReGirClipmap(LightClipmap::default());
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

要从同一次主命中抽取多组光源，可创建 `GpuLightBatch`。`LightRequest` 的选灯方式、索引和掩码全部相同的请求共用结果。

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

显式 MeshLight 支持每个实例一种发光颜色，直接读取场景中已变形的三角形。天空采用经纬图，顶端朝 +Y，经度从 +X 向 +Z 增加。传入空网格列表或 `set_environment(None)` 可分别移除。解析灯、网格三角形与天空共用最多 1,048,576 个有效叶子。查询视图变化时，包含网格灯的组合表会重新生成。每盏解析灯的 `importance` 调整选中倾向，不改写发光颜色。

### 选灯输出和权重

`draws.output()` 是一张 RGBA32F 纹理，包含与视口同尺寸、上下叠放的三个公共平面。

| 平面 | RGB | A |
| --- | --- | --- |
| 0 | 指向发射点的单位向量 | 距离，方向光与天空用最大有限浮点值 |
| 1 | 线性发光 RGB | 从 1 开始的灯号。依次是解析灯、网格实例、天空，0 表示空样本 |
| 2 | 选灯校正权重 W、条件立体角密度、聚光锥衰减 | 整条路径的透过率。掩码为 0 时跳过遮挡查询 |

独立 BVH 抽样时 W 是选中概率的倒数。ReGIR 提供经过重采样的校正权重。后续估计要乘以 W，矩形、网格三角形和天空还要除以条件立体角密度。其他灯的密度字段为 0。空样本和被遮挡的样本都要计入抽取次数。

### 固定拓扑的 GPU 变形

用 `deform::evaluate_gpu` 在同一次提交中写入多个紧凑姿态流。调用方提供着色器、静态输入和覆盖全程的包围盒。保持顶点顺序与 UV 稳定。DX12 和 Vulkan 可以用 `Mesh::with_pose_levels` 给同一姿态注册多个索引层级，按各实例的投影误差选级，光栅、阴影和反射共用选中的几何。保留全部实例，包括相机外的投影物。误差为零时使用原始网格，先确保源顶点已经驻留。

在 DX12 和 Vulkan 上，`deform::evaluate_gpu_resident` 允许插件直接写入常驻的光追顶点缓冲。每次调用都要逐项匹配 `GpuDestination`。`Atlas` 沿用原来的纹理写法。`Vertices` 绑定可写字节缓冲区，顶点 `i` 的位置和法线分别写到字节偏移 `32 * i` 和 `32 * i + 16`，各占一个 `float4`，末分量分别为 1 和 0。写满最后一行的填充，每行 256 个顶点。资源句柄只在当前批次有效。只支持纹理写入的插件可继续使用 `deform::evaluate_gpu`。

对视锥外的动态实例，`PoseView` 用单像素相机锥在运动包围盒最近距离处的宽度估算几何误差，并计入缩放和剪切。每个实例在提交前选级，反弹途中沿用这一层。像素预算不规定颜色误差。曲面反射会放大细节，制作参考图时请用原始精度。

使用 Rust 风动插件时，把需要独立控制的树干、枝条和叶片分成不同的 `lod::Surface`，仍可共用一个骨架。插件分别计算形变和简化误差，对具备共同转轴且拓扑独立的窄条或折面进行拟合。相机或误差变化后，用全部视图和实例重新调用 `Model::prepare`。传入零误差视图可恢复原始顶点和法线邻域。

`Model::new` 生成的风动层级由通用几何系统选择。选择「连续 LOD」并给出正误差时，具有可用层级的实例可分别选级。普通三角形 BLAS 和 RTX Mega Geometry 都使用该选择。影视渲染时，把 `PoseView` 的误差与场景 `max_error_pixels` 都设为零，重新调用 `prepare` 并绑定原始网格。

首次调用 `Scene::render_rays`。后续只改变姿态、相机或解析光源时，先检查 `Renderer3D::can_render_ray_poses(view)`，通过后调用 `render_ray_poses`。若目标层级未驻留，或形变实例的变换、材质、网格光、目标尺寸、包围盒或渲染设置改变，重新提交场景。

`Renderer3D::render_ray_transforms(&target, view, &lights, &[(index, model)])` 可单独移动刚体。首次用 `Scene::render_rays` 提交无形变流、`max_error_pixels = 0.` 的场景。`index` 从零开始，按最近一次完整提交的 `Scene::instances` 顺序取值。`model` 是完整的局部到世界矩阵。未列出的实例保持上次位置。重复编号、越界、奇异或非仿射矩阵会让整批编辑失败。再次完整提交时以调用方的场景为准。

在 DX12 和 Vulkan 上，`Renderer3D::render_ray_meshes` 可以只替换几个刚体网格。先以 `max_error_pixels = 0.` 和普通 TLAS 提交完整场景。每个替换项是最近一次完整提交中的实例下标和 `&Mesh`。保留变换、材质、运动 ID 和其他实例的动画。只支持独占的普通固定网格槽位，使用标准 `Vertex`，不能有 Alpha 裁剪、变形、运动别名或成组 BLAS。场景有网格光源、虚拟分页或分区加速结构时，请重新提交完整场景。

`scene3d::streaming::GeometryStream` 可在相同条件下按需载入网格。保留跨帧的 `MeshPage` 句柄，调用 `Renderer3D::render_streamed_rays` 时给出本帧所有在用的流式槽位。调用方确定需要哪些网格，包括参与遮挡、反射和间接照明的物体。未命中时会等待完整资源，读取或校验失败会返回错误。可选的 `prefetch` 提示只影响准备时机。

`StreamBudget` 分别控制工作线程、主机暂存和设备缓存。启用 GPU 时间戳并正常回收帧后，调度器按已完成帧的 CPU、GPU 耗时和实际传输成本安排提前上传。缺少计时或余量时，预取只准备主机数据。缓存优先释放未使用的旧页，并计入网格所持的 BLAS。当前必需资源可能超过目标，队列中尚未完成的工作仍保留自己的引用。

DX12 与 Vulkan 可以让同批上传的小型固定网格共享显存页。普通 TLAS 的刚体变换复用原有网格地址和材质数据，每批上传 16 字节头部，每个变动实例上传 52 字节，保留 FP32 精度。PTLAS 仍按分区更新。

Path 视口会自动合并符合条件的重复变形部件。它们共享底层 BVH，保留每个部件的材质和姿态。部件需要成组连续出现，变换和查询策略一致。分开运动时会重新构建。普通 TLAS 的上层更新周期可通过 `BuildPolicy::pose_top_refits` 与底层维护分开。1 SPP 分层采样、无发光表面和实体介质、固定基础纹理层等条件成立时，带引导数据的 Local 路径还可融合执行。这时 `ray_schedule()` 会返回 `Megakernel`。

### 增量更新

- 首次提交后可用 `cache.gpu_dirty_transforms(&rows, &slots)?`。保留完整的三层变换图，第二张 RGBA32F 纹理的 X 列出全部变化的零基实例槽。负值填充，重复索引只处理一次。布局重建、版本回绕或姿势变化时仍可能读取全表。拓扑变化时重新提交场景。
- `GpuDistribution` 的 Grid 在完整 `update` 后可调用 `update_rows(&weights, &changed)?`。标记图为 1×高度，X 非零表示重算该行。只重扫变动行的水平前缀，再对全部行重算概率与有效性。

## 独立验证

运行 `cargo run --release --example sampling_lab -- target/sampling-dx 120`。Vulkan 使用 `cargo run --release --no-default-features --features vulkan --example sampling_lab -- target/sampling-vk 120`。然后用 `python scripts/sampling_report.py target/sampling-dx target/sampling-vk target/sampling-lab.html` 生成本地报告。采样测试中的吞吐量不代表游戏帧率。

Windows 可以用 `./scripts/run_sampling_regression.ps1 -Output target/sample-base` 记录基线，换一个输出目录并传入 `-Baseline target/sample-base` 比较误差、GPU 耗时和内存。

## 大世界与长时间回放

用 `SceneOrigin::near(camera_position, 256.0)?` 选择邻近的世界原点，按场景单位选择网格间隔。初始物体和相机矩阵用 FP64 输入，分别调用 `origin.model` 和 `origin.view_projection`。GPU 动画流可用 `SceneOrigin::world_rows` 生成三行仿射数据和一行平移残差，将它们按槽位分成四个垂直排列的 RGBA32F 平面，交给 `cache.gpu_world_transforms(&rows, origin, dirty)?`。换格后全部槽位重新求值，历史失效。着色器命中位置都相对该原点。世界坐标流为每个活跃实例保留 24 字节的最近有效绝对平移。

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

直接使用 `QueryCache` 时，`BuildPolicy::pose_top_refits` 默认为 `None`，沿用 `max_refits`。只有确认形变长期局限于固定区域时，才建议单独延长顶层更新时间。该选项不影响底层网格的维护。结构始终由调用方选择。

- 逐命令诊断的 `compute_invocations` 包含工作组填充线程。设备未提供统计时该字段为空。构建命令下的 `blas` 与 `tlas` 或 `ptlas` 是子区间，不能再加到总耗时上。
- 对支持驱动编译统计的 Vulkan 设备，可在创建上下文前设置 `TILEINK_QUERY_EXECUTABLE_STATS=1`。驱动报告的寄存器数只能描述编译结果。采集会改变管线创建行为，复测性能前清除该变量。
- 分别运行两个后端的 `sampling_lab`，再用 `python scripts/query_quality.py target/dx-report target/vk-report` 检查统计和收敛。将两个后端的 Release 示例分别存放，再运行 `python scripts/query_scale.py --dx12 target/dx --vulkan target/vk --output target/scale`。两种测试都仅验证采样相关数据。

## Blender 的 GPU 模拟与材质

Tileink Renderer 0.1.11 允许插件用 `GpuPose.step` 标识模拟步，用 `program.state` 在显存里保留两份交替读写的状态。连续帧在提交后交换读写位置，重复帧复用结果，跳帧会从初始数据重新计算一步。`program.material` 让着色和网格变形读取同一次 GPU 计算生成的材质层。

单独安装 Tileink Fluid 后，选中水面，在 **物理属性 → Tileink Fluid** 选择 SWE + PBF 或窄带 FLIP / APIC。水面需要使用固定拓扑和局部 Z 轴朝上的单层网格。后者在浅水模拟上增加表面粒子带，仍无法模拟翻卷水面、脱离水面的飞沫或封闭气泡。
