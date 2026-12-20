# 原生分辨率光追视口

参见[四个 Blender 场景的动态光照、玻璃接触和 Cycles 对照](dynamic-lighting.md)，其中包含原生 1080p、1440p 和 4K 的逐帧数据。

[风动森林的 Local 路径队列、遮罩和自相交判断](hybrid-local-rough.md)记录了原生 1080p、1 SPP、6 次反弹下的内存、帧耗时和线性图像复核结果。

## 接入

在支持硬件射线查询的 DX12 或 Vulkan 设备上，把场景、同设备的 RGBA8 输出、视口尺寸、相机、`pbr::RaySettings` 和解析光源传给 `pbr::Scene::render_rays`。每个视口持有一个 `Renderer3D`。返回的 `SceneFrame` 记录 GPU 提交。提交完成后，可以通过 `Renderer3D::ray_output()` 读取显示映射之前的线性 HDR。零尺寸、失败和切换渲染路径会使旧输出失效。

每次调用 `render_rays`，CPU 会按行比对提交的材质表和纹理标识。表内容相同就复用已有材质特征。首次绑定或内容变化时，CPU 重新检查全部材质，包括只可能经反射或折射命中的表面。任一 `transmission` 非零都会禁止省略镜面透射。叶片的 `diffuse_transmission` 单独处理。

外部程序已经算好顶点位置和法线时，可用 `deform::Stream::from_evaluated_vertices` 创建每顶点 32 字节的姿态流。固定拓扑下按原顶点顺序调用 `update_vertices`。快照返回零切线。需要让 GPU 蒙皮或形态变形写入切线时，使用 `Deformer::stream` 或 `Stream::from_vertices` 创建每顶点 48 字节的完整姿态流。

多个流一起更新时，在帧间保留一个 `deform::VertexUploads::default()`。每帧只把有变动的流放入 `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`。每个流只传一次，所有顶点按绑定顺序排列。空批次、重复目标、跨设备或无效姿态会在提交前报错。可立即复用 CPU 暂存区，同队列的绘制依次读取新姿态。GPU 蒙皮使用 `deform::evaluate_batch`，共享同一份 `&Pose` 的多个部件只生成一份关节矩阵，仍分别输出顶点。

普通 TLAS 构建完成后，如果只更新姿态，实例变换、材质和可见性等都没变，场景会同时复用实例描述符和着色器实例表。此时 `SceneStats::upload_bytes` 可以为零。这个计数不包含单独提交的顶点数据。变化的网格仍会更新包围盒和加速结构，时序重投影仍可读取上一帧顶点。受影响的实例继续计入重建阈值，`SceneStats::instance_writes` 仅统计实际写入的原生描述符。详见[动态场景的更新与测量](dynamic-scene-pipeline.md)和[早期风动森林验证](hybrid-local-rough.md#第三十五轮变形网格的加速结构与描述符)。

- Hybrid 先用光栅深度选出像素中心的实例与三角形。符合条件的 Deferred Local 视口会在光照阶段直接解析这些编号。静止且无时序消费者的视口可以复用已有的编号或主命中数据。需要独立解析时，无运动矢量、插件或间接光过滤的 RAW Hybrid 仍可使用[三层主命中缓冲](hybrid-local-rough.md#第十四轮省去-raw-hybrid-未读取的运动矢量)。公开可见性接口仍输出四层。无时序依赖的 Path 直接采样相机射线。见[实测、回退条件与验收记录](hybrid-gbuffer.md)。
- Bevy 实体挂载 `RayLight` 后，系统按可见性和世界变换提取方向光、点光、聚光或矩形光。常量自发光网格参与选灯，贴图自发光仍在命中时求值。
- Studio 的 Ray tracing 页分别设置 Scene 和 Game。项目保存到 `sampling.transport`，默认关闭。旧版 `sampling.rays` 预算不会开启新视口。Vulkan 必须在创建设备时请求射线查询能力。
- 视口选择分层、独立或自适应采样。ReSTIR 可选 DI、GI、PT 或 Enhanced。使用 NRC 或 SHaRC 时关闭储备池，防止两个估计器同时替代同一段路径。缓存依赖本地 SDK 桥和兼容设备，建议先用 Native 作基线。
- 降噪可选 Raw、REBLUR、RELAX 或原生 DLSS RR。各自单独运行，原生 RR 的输入和输出尺寸相同。光追视口不继承光栅视口的超分辨率和 MSAA。独立的光栅海面、天空和雾尚未参与此积分器。

## 路径长度与实时预算

每台相机的 `bounces` 是首个表面之后允许的最大交互次数。GI、反射、折射共用计数。例如上限为 4，经历一次反射、两次折射后还剩一次交互。达到上限时仍计算最后一条射线看到的环境或发光表面。Scene 和 Game 可独立设置。默认值为 4。

兼容 Deferred Hybrid 时，Studio 的 **Indirect paths** 提供 **Full depth** 和 **Russian roulette**。默认使用前者。启用 `path_roulette: true` 保留相机 SPP、首表面和第一次间接照明。随后根据路径的 RGB 权重估计继续概率，继续追踪的路径按概率倒数补偿。弱贡献路径仍有机会命中高亮。路径发生玻璃透射后，剩余段不再参与轮盘，避免放大玻璃后方的亮度波动。需要保留足够的反弹次数才能穿过多层玻璃。开关不改变深度上限。单帧噪声可能上升，尤其是多次反射的暗部。低于两次反弹或回退到 Integrated 时忽略该选项。基准程序可用 `TRACE_ROULETTE=1` 选择相同策略。

Deferred 根据整个场景的材质和光源选择着色器。位于相机背后的物体仍参加光追。更改材质图、介质或灯光时重新判断适用性。详见[原生 1080p 和 1440p 的帧率与画质](hybrid-depth.md)。另见[DX12 与 Vulkan 光照差距排查及逐像素回归](hybrid-parity.md)。

## Hybrid 直接光与间接光

Studio 的 Scene 和 Game 相机各自选择 Hybrid → Direct lighting。默认 **Integrated** 从光源树采样。**Deferred** 在光栅 G-buffer 上求值，首表面的直接光与后续散射共用一次材质解码。阴影使用硬件射线查询。反射、GI 和折射沿路径继续传输。[本轮实测与适用范围](hybrid-fused.md) · [旧版双阶段对照](deferred-direct.md)。

```rust
let settings = pbr::RaySettings {
    mode: TransportMode::Hybrid,
    direct_lighting: pbr::DirectLighting::Deferred,
    samples: 4,
    indirect_denoise: [1.0, 0.6, 0.35],
    ..Default::default()
};
```

`indirect_denoise` 依次设置漫反射 GI、反射、折射的空间降噪强度。每项为 0 到 1，默认全零。各分量使用相机完整的 SPP，开关降噪不改变采样序列或预算。全零时不创建分量图。该空间滤波独立于 NRD 和 RR。

在 Studio 的 Ray tracing → Path schedule 中，Scene 和 Game 相机可分别选择 Local。也可以设置 `pbr::RaySettings::schedule`、`GpuTransport::schedule` 或 `GpuReferenceTracer::schedule` 为 `PathSchedule::Local`。Bevy 项目使用 `rays::Options::local_paths`，不能同时启用 `wavefront`。默认仍为 Megakernel。用 `Renderer3D::ray_schedule()` 或底层对象的 `active_schedule()` 查询当前输出所用的调度。反弹上限低于 2 时没有可压紧的后续路径，使用 Megakernel。

Local 适用于 Hybrid（Integrated 和 Deferred）、Path 和离线 Reference。每个 40×40 像素区域分别收集存活路径。通常在第二次间接命中后压紧。Vulkan 上使用标准材质、无贴图、无实体介质且只有环境光时，关闭轮盘会把压紧推迟到第三次间接命中。各条带与各样本复用全精度路径缓冲。多采样按原顺序累加，已经分裂的焦散分支留在同一次调度内。分块灯光在屏幕顺序下计算。自适应分配、路径引导、储备池、缓存与降噪仍遵守各自的适用条件。选择 Local 不会改变直接光模式、采样预算或轮盘设置。

Local 根据整个场景决定保存哪些路径状态。标准无贴图材质只需保存已命中的实例、三角形、重心坐标和距离，恢复时直接重建几何，无需重复追踪。纯环境光下已命中的路径可省去上一个接收点的信息。多层标准玻璃保留有序的实例栈，从材质表恢复折射率。需要贴图足迹、材质图或介质自由程时仍保存对应的完整状态。

在使用单个方向光与环境光、规则二值裁剪和固定级别基础色的 Hybrid Deferred Local 单样本路径中，若关闭轮盘且不需要额外信号，整帧队列可能一次完成首段和续追两次调度。DX12 还需要使用线性基础色缓存。超过 9 行时，整帧分配受 128 MiB 和设备单缓冲上限共同约束，超出则继续分带复用。通用固定层级记录为 56 字节。DX12 使用光栅编号且场景所有实例槽都能用 20 位表示时，RAW 将区域内的两个像素坐标与实例槽合在一个 32 位字中。记录缩至 52 字节，原生 1080p 整帧队列从 110.74 MiB 降至 102.83 MiB。三角形编号保留完整 32 位，路径浮点数据保持原精度。见[调度与显存实测](hybrid-local-rough.md#减少-local-队列的分批调度)。

开启 RR 或 NRD 时，满足条件的 1 SPP 视图也能使用紧凑队列。固定纹理层级的过滤路径每条 96 字节，需要保留纹理足迹时为 112 字节。RR 单滤镜可以只输出命中距离和材质引导数据，同时保留完整的 HDR、表面运动和反射运动。见[风动森林对照](hybrid-filtered-local.md)。

在 `reference_trace live`、`bench` 或离线参考模式中设置 `TRACE_SCHEDULE=local`，控制台打印实际调度。默认值为 `mega`。参见[功能与性能验证](local-coverage.md)、[最初的对照实验](hybrid-local.md)和[路径状态与调度复测](hybrid-local-reconstruction.md)。

Windows NVIDIA Vulkan 设备支持 `VK_EXT_shader_object` 时，符合条件的 1 SPP 光照可以使用独立计算着色器。见 [Vulkan 连续慢帧验证](vulkan-registers.md)。

单个方向光加环境光、固定层级的基础色贴图和规则二值裁剪是 Local 可以优化的一类场景。优化要求 Hybrid Deferred、1 SPP、关闭轮盘、标准粗糙材质、无镜面透射和体介质。叶片仍可双面漫透射。增加光源、更换材质或改变输出要求时会重新判断。

在支持光追管线、着色器对象和透明度微图的 Windows NVIDIA Vulkan 设备上，符合条件的 RAW、使用漫反射和镜面分量且不另需次级运动的 NRD，以及共享引导的 RR 可以在一次光追调度内完成全部反弹。程序通过内联查询追踪光线，保留滤镜需要的全部信号。此时 `ray_schedule()` 返回 `Megakernel`，设置仍为 Local。省去路径队列后，驱动报告的设备显存仍可能增加。

当视口只需要首个光栅命中时，光照阶段从实例和三角形编号重建表面，随即解码材质。光栅边界存在歧义时仍使用硬件求交。上述裁剪场景中，单个内置滤镜在 DX12 或支持融合执行的 Vulkan 设备上可以直接接收该阶段写出的引导数据。RR 保留独立的表面与反射运动，NRD 使用表面运动。多采样覆盖、其他插件读取引导数据或材质不满足条件时，继续使用独立解析和滤镜准备阶段。

DX12 保留分段调度。符合条件的 RAW 路径将区域内像素位置和实例槽无损合并，最多支持 2²⁰ 个实例槽，超出时使用常规记录。NRD 在第一次间接命中时压紧路径。仅待续追的像素临时借用自身的全精度输出位置保存反照率与粗糙度，续追完成后写回辐射值。见[融合前后逐帧对比](hybrid-cutout-fusion.md)与[前一轮逐反弹诊断](hybrid-cutout-scheduling.md)。

`supports_deferred_direct()` 判断配置是否兼容。固定预算的 Hybrid 支持 Megakernel 或 Local 的 1 到 4 SPP。使用 RR、NRD 或辐射缓存时，Local 也支持更高采样数。可同时选一个降噪器和一个缓存。缓存训练只读取间接漫反射，多样本共用首命中。需要独立亚像素覆盖时关闭缓存。分量空间降噪仅支持无缓存的 Raw、1 到 4 SPP。启用实际自适应分配、路径引导、焦散分支、ReSTIR 或不支持光栅可见性时用 Integrated。用 `SceneFrame` 中的 `Hybrid lighting` 确认实际运行的路径。详见[滤镜对照](hybrid-filtered.md)与[缓存对照](hybrid-nrc.md)。

## HDR 环境

用同设备的 `SamplingDevice` 和 `GpuEnvironment::from_hdr` 上传 Radiance RGBE，或将 EXR 解码为场景线性 RGB 后传给 `from_latlong`。经纬图首行朝 +Y，经度从 +X 向 +Z 增加。

```rust
let map = GpuEnvironment::from_hdr(&device, &bytes)?;
let orientation = glam::Quat::from_rotation_y(yaw_radians);
renderer.set_ray_environment(Some(map.rotated(orientation.to_array())?))?;
```

`rotated` 设置从贴图到世界的绝对旋转，四元数按 XYZW 排列。旋转共享辐射与重要性分布。改变方向会使旧输出和光照历史失效，等效的正负四元数不会重复重置。调整视口大小保留覆盖。调用 `renderer.set_ray_environment(None)?` 恢复 `RaySettings::environment` 的常量 RGB。底层接口直接用 `GpuLights::set_environment`。参见[原生分辨率与 Cycles 对照](native-hdri.md)。

## 路径调度和实验参数

在 `pbr::RaySettings` 或 Bevy 相机的 `rays::Options` 上逐视口设置。下面的高级选项也可以从原生 `GpuTransport` 使用。修改这些选项会影响路径的采样方式或历史，比较时应让两个视口分别积累。

| 设置 | 默认值 | 作用和限制 |
| --- | --- | --- |
| `schedule` | Megakernel | Wavefront 每跳压缩存活路径并间接调度。Sorted 仅把第一次延伸的命中按材质分组，批量查可见性，后续反弹留在同一次着色器调用中。两者都需要路径状态显存。 |
| `joint_mis` | 开启 | 独立采样把光源选中概率和选中后的方向密度相乘。连接和散射命中使用同一概率。储备池重放保持条件权重。 |
| `secondary_motion` | 自动 | 原生 RR 使用次级运动。REBLUR 和 RELAX 默认使用首命中运动，可以显式覆盖。 |
| `path_guiding` | 关闭 | 从上一帧首命中方向增量训练粗、细两层世界空间表。前两个顶点中满足条件的漫反射表面可查询至多两个方向峰，显式连接与散射使用相同的混合密度。视口要求 `reuse = Off`。底层 `GpuTransport` 同开复用时只引导额外的独立路径。详见 [ReSTIR 与引导实验](restir-pg.md)。 |
| `caustics` / `caustic_branches` | 关闭 / 2 | 首次漫反射后遇到低粗糙度金属或透射材质，复用前缀并平均 2 或 4 条后续路径。没有覆盖全部焦散路径。 |
| `nrc_training_percent` | `2.0` | 仅 NRC 使用。手动指定训练候选像素占比，范围为 (0, 100]。修改后重建缓存及视口历史。底层可调用 `GpuTransport::set_nrc_training_percent(2.)`。测试程序读取 `TRACE_NRC_TRAINING_PERCENT=2`。需要 ABI 2 缓存桥。详见[森林实测](hybrid-nrc.md)。 |
| `cache_interval` | 1 | NRC 和 SHaRC 在前九次训练后每 1 到 8 帧更新。预测仍按原分辨率查询，跳帧期间使用实际训练帧的矩阵。几何变化触发提前更新。 |

### 自适应采样的目标误差

`RaySettings::adaptive_target_error` 和 `GpuTransport::adaptive_target_error` 设置 `PathSampling::Adaptive` 的目标标准误差，单位为 `log2(1 + Y)`，Y 为场景线性亮度。默认 0.01。目标为 0 或预算只有 1、2 SPP 时使用完整分层采样，跳过分配，也不产生 `allocation_history()`。负值及非有限目标会被拒绝。

从 3 SPP 起，至少三个有效历史帧才能释放路径。根据历史均值的方差、有效年龄和上一帧第一条路径的亮度偏差，估算满足目标所需的样本数。每个像素至少保留原预算的一半，向上取整。若完整预算也达不到目标，保留全额。相邻像素只能使用已释放的样本。奇数宽度的末列独立处理。按实际路径数归一化，当前帧的亮暗不会改变其自身被纳入估计的概率。

在 Studio 的 Ray tracing 选择 Adaptive 后，用 Target error 设置每台相机的目标，Full 保留完整配额。Bevy 的 `rays::Options::adaptive_target_error` 会随项目保存。缺少该字段的旧项目使用 0.01。对于能量集中在小范围的环境图，窄反射、透射和无亮度历史的表面保留全额，其他像素在历史不足八帧时最多释放四分之一。

这个目标约束的是对减少样本后误差的预测。少量历史可能漏掉罕见高光，实际 RGB 误差仍需对照高采样参考。查看 [HDRI 与目标误差复测](adaptive-hdri.md) 和 [早期分配方法](adaptive-guiding.md)。

原生 `GpuTransport` 还提供实验性 `vertex_merging`。开启后设置正的 `photon_radius`，使用 Megakernel，关闭储备池、缓存和焦散分裂。关闭合并且半径为正时，光子只引导采样。见[固定预算和同误差对照](native-budget.md)。

次级引导在 GPU 分开记录反射、折射的运动和命中对象。运动来自虚像或折射的近似视深。折射链最多跟踪九段，按每段介质修正视深。曲面回退到表面运动时重新检查目标身份。旧投影越界、目标身份不符或镜头切换时丢弃对应向量。每个降噪器最终收到一组主导运动，曲面与多层透明仍可能产生误差。直接调用底层 API 处理移动物体时，需要在可见性阶段先调用 `enable_secondary_motion()` 保留上一帧姿态。

[原生分辨率测量与复现](path-experiments.md)包含分档误差、显存口径和选项取舍。

## 为什么优化有效

在没有实体介质的场景里，原积分器仍从每个首命中点沿视线朝相机回查包围介质，并为嵌套介质保留状态。现在根据材质厚度、实际纹理绑定、是否重放和所需输出选择着色器变体。无纹理时跳过纹理槽查询，无透射的背面光源省去遮挡射线。材质表按编码值和纹理资源身份核对，编辑后可切回通用路径。

实体玻璃仍然需要确定相机所在介质。反查沿固定射线前进，先过滤非介质三角形，再提交边界。这样多个重合金属面和相机背后的遮挡物不会消耗 128 次边界预算。嵌套栈仍有 8 层限制。参考图导出会检查有效样本比例，并报告无效样本的位置。

积分保留互补的直接采样和散射项。间接复用时，在抽样前按路径深度范围给重放估计与独立连接分配权重。GI、PT 和 Enhanced 使用两个候选和一个邻居，DI 仍用四个候选和四个邻居。该策略降低了室内测试的方差，其他分布需要单独评估。

光滑金属和透射面在首样本追踪主导镜面方向，得到与亮度无关的几何距离。全反射改走反射方向。距离写入已有的高光引导平面，后续批次保留首样本。主表面运动、深度和法线仍不能单独描述透过玻璃看到的另一个运动物体。材质、光源和相机代际变化会使相关历史失效。显示曝光在最后应用。

缓存仅尝试替代稳定、漫反射占优的首段间接光。检查中心的世界位置、面编号及四邻域的法线与深度。多 SPP 时只允许首样本使用预测。超过 524288 像素时，训练在每个 2 × 2 区域轮换取样，边缘按实际尺寸处理。查询与输出仍为原尺寸。更新 `build/radiance` 后需重新构建缓存桥。

## 可复现的对照

使用 RTX 4090、驱动 621.47、Blender 5.3.1 和六次反弹。室内固定第一机位，1920 × 1080，关闭自适应采样和降噪，排除启动、场景导出和写图。Cycles OptiX 启用持久数据，去掉每档首次渲染后取墙钟中位数。Tileink 预热 12 帧，按 16 帧串行吞吐量换算平均墙钟耗时。两套材质、采样序列及 API 的计时边界并不完全相同。

| SPP | Cycles 墙钟 ms | DX12 墙钟 ms，前 → 后 | Vulkan 墙钟 ms，前 → 后 |
| --- | ---: | ---: | ---: |
| 16 | 169.46 | 223.96 → 125.66 | 225.73 → 128.07 |
| 64 | 630.94 | 897.67 → 500.75 | 882.61 → 516.53 |

16 SPP 单看 GPU 中位耗时，去除无介质场景的回查和无用重放后，DX12 从 222.77 降到 168.09 ms，Vulkan 从 220.75 降到 170.79 ms。再跳过空贴图槽和零贡献遮挡射线，分别降到 124.13 和 127.61 ms。含纹理、体积或重放的项目会保留相应工作，不能据此推算任意模型的加速幅度。

原生 RR 的移动镜头使用 1 SPP。预热后测 120 帧，包含显示转换，排除 PNG 回读与窗口合成。显存为测得的进程峰值减初始占用，包含驱动和 SDK 分配。

| 尺寸 | 后端 | FPS 前 → 后 | GPU 中位 ms 前 → 后 | P95 ms 前 → 后 | P99 ms 前 → 后 | 增量 MiB 前 → 后 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1080p | DX12 | 54.3 → 83.3 | 17.18 → 11.50 | 17.22 → 11.93 | 17.95 → 11.98 | 1942 → 1698 |
| 1080p | Vulkan | 53.3 → 91.0 | 18.03 → 10.67 | 18.08 → 11.05 | 18.08 → 11.07 | 2064 → 1683 |
| 1440p | DX12 | 32.3 → 48.8 | 30.44 → 20.16 | 30.53 → 20.21 | 30.55 → 20.93 | 3114 → 2870 |
| 1440p | Vulkan | 31.1 → 53.0 | 31.80 → 18.63 | 31.86 → 18.67 | 31.87 → 18.92 | 3235 → 2854 |
| 2160p | DX12 | 14.7 → 21.9 | 67.40 → 45.18 | 67.53 → 45.25 | 67.55 → 45.42 | 6409 → 6166 |
| 2160p | Vulkan | 13.7 → 22.7 | 72.38 → 43.26 | 73.73 → 43.93 | 75.45 → 45.72 | 6546 → 6149 |

同一新积分器在 1080p 下关闭降噪，NRC 减少训练像素后 DX12 和 Vulkan 的 GPU 中位耗时分别从 10.99、14.57 降到 10.30、12.39 ms。SHaRC 从 11.12、10.32 降到 9.54、8.76 ms。无缓存为 8.29、8.53 ms。此场景缓存收益无法抵消更新成本，保留 Native 默认值。

## 画质与局限

线性 RGB 在显示变换前对照同机位的 Cycles。运动残差取相邻帧误差变化的平均绝对值，包含遮挡和视差。它不能单独区分闪烁与拖影。

- 室内 360 × 240、8 帧、Cycles 1024 SPP。原始分层采样在 1 和 16 SPP 的序列 RMSE 分别为 0.19767 和 0.04036。优化前后的这两项结果保留五位小数一致。DX12 的 40 张浮点图完全一致，Vulkan 最大线性差约 0.03288，平均绝对差约 2.51 × 10⁻⁸。
- 1 SPP 下，DX12 的 GI、PT、Enhanced 序列 RMSE 分别从 0.2042、0.2334、0.2882 降至 0.1904、0.1922、0.1807。Enhanced 运动残差从 0.1461 降到 0.1246。仍有低采样噪声。引导数据单项测试中，REBLUR 误差下降，RELAX 和 RR 变化小，多出的引导射线有成本。
- 16 SPP 室内 NRC 的 DX12 能量偏差从 +4.62% 降至 +0.38%。SHaRC 从 −1.67% 降至约 +0.10%，但 RMSE 从 0.04648 升至 0.04739。
- 相机展台有 245764 个三角形，测试使用 540 × 360、8 帧、Cycles 512 SPP。相机横移经过遮挡板，主灯在第 2–4 帧降至八分之一。DX12 原始分层采样从 1 到 16 SPP 的 RMSE 从 0.12067 降至 0.02428。原生 RR 从 0.03009 降至 0.02137，低采样下滚花和镜片细节变软，RGB 总量比参考低约 5%。

## 运行

从仓库根目录执行。先按[测量流程](transport-sweep.md)构建对应 SDK 桥。可用 `scripts/reference/benchmark.py` 的 `--stress --scenes optics` 生成带遮挡与灯光变化的展台。相机展台也可通过 `scripts/reference/run.py --scene optics` 单独运行。

```powershell
blender -b target/lt9-interior/interior.blend --python-exit-code 1 -P scripts/reference/cycles_timing.py -- 1920x1080x1x5 1920x1080x16x5 1920x1080x64x3
$env:TRACE_SPP = '1'
$env:TRACE_FRAMES = '120'
$env:TRACE_FX = 'rr'
$env:TRACE_TIMINGS_ONLY = '1'
cargo run --release --example reference_trace -- target/scene-1080 live target/live-1080
cargo run --release --no-default-features --features vulkan --example reference_trace -- target/scene-1080 live target/live-1080
```

`live` 会在输出目录写入 `<backend>-<SPP>-frames.csv`。首帧包含管线准备。从首帧起记录原有的 12 帧启动序列，然后连续测量 `TRACE_FRAMES` 帧。需要图像时，在测量结束后用新视口从头回放相同的相机与采样序列，并在原来的帧号读回。时间线分别标为 `prefix`、`measure` 和 `capture`。通过 Python 测量脚本启动时，着色器缓存默认放在 Cargo 目标目录的 `reference-shaders` 下。可用 `TILEINK_NATIVE_SHADER_CACHE_DIR` 指定目录。详见[中庭复测](hybrid-atrium.md)。

`target/scene-1080` 是导出目录的副本，保留 `triangles.bin`，将 `scene.json` 的 width、height 设为 1920 和 1080。固定机位对照时只保留 cameras 的第一项，用 `bench` 替换 `live`，设置 `TRACE_FX=off`、`TRACE_SAMPLING=stratified` 和对应的 `TRACE_SPP`。改变尺寸后需另行渲染同尺寸参考图才能计算误差。
