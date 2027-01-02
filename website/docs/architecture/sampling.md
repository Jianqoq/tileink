---
title: 独立采样
---

# 独立采样

`tileink::scene3d::sampling` 负责决定取多少样本、从哪里取、每个样本的概率和权重。仅创建计划不会提交 GPU 任务。在 Studio 中按视口开启光追。

使用单张最近邻颜色图集的应用可以调用 `pbr::Atlas::set_point_path_program`，通过应用内置的 HLSL 定义材质细节、纹素发光、天空辐射和介质边界。每帧可更新八行参数和可选数据表。需要动态特效倒影时，可用 `TI_POINT_REFLECTION` 和 `ti_program_reflection` 在最近表面前合成反射段。资源包只提供数据，不提供可执行代码。详见源码中的 `docs/native/point-path.md`。

## 混合光追

设备支持当前派发尺寸时，光学阶段和部分间接光阶段优先使用 RayGen。其他设备和软件求交使用 Compute。

在 DX12 和 Vulkan 中，每个相机维护一个 `scene3d::hybrid::Renderer`。将 PBR 场景、输出纹理、视图、`hybrid::Settings` 和光源传给 `render`。从返回帧的 `linear()` 读取显示变换前的 HDR，用 `report()` 查看实际求交方式、OMM 三角形数、降噪器、抗锯齿、内部与输出尺寸。切镜时调用 `reset()` 或递增 `generation`。

首交优先光栅化，缺少相应能力时用主光线。ReSTIR DI 复用直接光候选，主光单独追踪阴影。漫射间接光可选 ReSTIR GI、ORCA + SHaRC 或 NVIDIA NRC。反射可复用本帧匹配的屏幕命中，遮挡或离屏时查询场景。设 `Reflections::screen_steps` 为 0 可关闭屏幕复用。支持硬件光追时优先使用硬件，静态与刚体网格也可走软件 BVH。软件路径需保留源网格，暂不支持纯 GPU 变形。

混合光追支持闭合介质的 RGB 折射色散。`Material::dispersion` 指定中心折射率到红、蓝两端的偏移量。设置物理色散时，改用 `Material::abbe_number` 传入有效阿贝数，保留 `dispersion = 0`。全路径和渐进参考使用中心折射率。

全路径和渐进参考可以计算薄玻璃对点光、聚光等仅由直接连接采样的解析光源的彩色透射，多个薄片逐层累乘透射率。

全路径默认开启 `RaySettings::thin_glass_direct_lighting`。运行时关闭可切回普通阴影着色器，并重新开始光照历史。渐进参考始终计算这项透射。

`Reflections::max_optical_bounces` 可额外限制从相机开始的连续反射和折射次数。进入介质、全反射和出射各算一次，最后一次仍能看到发光面。省略时沿用 `transmission_layers` 决定的内部步数上限。

`Reflections::max_roughness` 限制光泽反射射线的预算。符合条件的清玻璃透射仍独立使用后方接收面的深度、法线和运动做 NRD 引导，保留玻璃前表面的独立反射。

被遮挡的面光源采样向漫反射降噪传递实际遮挡距离，在物体接触面保留窄阴影。

可见漫反射表面会利用当前帧的平面镜方向采样网格光源。两个光段都检查遮挡。

轮换骨骼姿态缓冲时，`with_stream` 可传入上次提交的姿态。渲染器核对来源和布局，再按像素检查表面朝向，保留静止区域的历史。

间接光在末端碰到理想镜面时，沿反射方向检查发光面或天空，保留漫反射与解析灯光。

裁切几何的混合光追保留出发面的标识，透明微图未能判定的部分继续检查纹理。软件求交从三角形重建着色点，保留相邻表面的真实投影。

镜中漫反射物体可以接收经最后一块平面镜反射的小网格灯照明。两段都检查遮挡，并保留镜面边界、颜色和未注册发光体的普通光路。

连续理想镜面的引导沿光路到达漫反射物体，再按相反顺序展开位置、法线和运动。发光或模糊反射面仍由原光路处理。

透过粗糙玻璃看漫反射物体时，渲染器在内部首个漫反射方向上取四个分层样本，减少偶尔命中小光源产生的颗粒。只对这部分光路增加计算，直接看到的细灯带仍使用折射引导。

混合光追在粗糙封闭玻璃上分别追踪反射和折射。两者共用一个镜面降噪信号时，按折射角估算模糊范围，并用较近的有效命中距离。

光线在透明介质内部发生平滑全反射时，后方漫射引导继续追到实际受光面。运动矢量会考虑前后两帧的反射平面。

相机光线在闭合玻璃内遇到部分反射时，混合渲染器会沿反射和折射两个方向追踪前三次符合条件的次级分支。再往后按反射与透射的相对能量抽取一个方向。玻璃后方的漫射引导只接管穿透路径，内部倒影仍然可见。

混合光追在均匀闭合介质中计算直接入散射。启用间接光后，介质内还会计算多次散射。每段散射的最高阶数取决于剩余的光学反弹预算，至少计算一次。相函数光线遇到表面停止。

用 `ViewMode::Reflections` 和 `ViewMode::Transmission` 分别排查倒影和透射。合成视图启用镜面 NRD 时，玻璃的两项光照可以共用一次重建。启用间接光后，清晰倒影还可复用本帧同一接收面上的漫反射照度，最多额外占用 10 MiB，不保留跨帧照度表。薄玻璃按双界面计算，封闭介质仍逐层追踪。原生材质使用绝对折射率。Blender 单独的 Glass BSDF 使用 `pbr::Workflow::GlassBsdf`，按面朝向解释相对折射率，适用于嵌套玻璃和相机位于介质内部的场景。

清晰镜面里看到的材质可以同时有光泽和漫反射底色。启用本帧照度复用时，渲染器按两者的反射能量选择一个采样方向。匹配的接收面可以复用漫反射照度，高光保留在原像素。

合成视图同时启用间接光和两路 NRD 光照降噪时，完全透光的清晰薄玻璃可以借用后方不透明漫射面的深度、法线和运动来引导漫射 REBLUR。运行镜面 REBLUR 前会恢复玻璃的引导信息。两层仍使用已有的降噪器。多层玻璃、高光占优的接收面和不支持的运动使用原有光学路径。移动时窄高光仍可能有噪点。

启用漫反射 NRD 时可同时过滤漫射直接光与间接光。Tileink TSR 会在静止表面逐帧提高历史权重，用当前邻域限制色差，并在镜头移动时降低历史权重。重置历史后从当前帧开始重新积累。


启用逐像素 GI 和玻璃后接收面的 REBLUR 引导时，宿主可用 `hybrid::Settings::glass_diffuse_reduction` 缩短薄片或开放折射界面后的漫射续追。默认关闭。玻璃覆盖较大时可减少窗后的间接填光，直接阴影和反射继续按常规处理。玻璃覆盖下降后恢复完整续追。Lumenfold 会根据已完成帧的 GPU 时间调节该参数。

硬件光追的 ReSTIR GI 可用 `hybrid::Settings::rear_matte_queue_mib` 限制窗后漫射续追队列的显存，范围为 0–128 MiB，默认 128 MiB。队列支持关闭漫射和镜面降噪的光学阶段，也支持 DX12 上使用固定续追预算和 NRD 接收面引导的开放界面。设为 0 或队列已满时，原阶段继续执行相同光路。Lumenfold 的滑块在 F7 → 高级 → 反射与透射。

宿主可为 `hybrid::AdaptiveQuality` 提供 30–169 FPS 的目标以及窗后漫射、粗糙反射和 ReSTIR GI 漫射续追的质量上下限。控制器使用已完成帧的 GPU 时间逐项调整，并在负载下降时恢复画质。Lumenfold 在 F7 首页提供目标帧数滑块，「高级」里可以启用功能和编辑范围。

用 `ViewMode::Contact` 检查主方向灯的短距接触阴影。用 `occlusion.contact` 设置搜索长度，为零时关闭。用 `ViewMode::Indirect` 检查间接光。

`restir_gi` 使用本机 RTXDI SDK 的 ReSTIR GI。Rust 默认关闭漫射间接光。启用时需要将 `TILEINK_RTXDI_INCLUDE` 指向外部 SDK 的 Include 目录，并可设置反弹、历史与邻域预算。可启用 `RestirGi::continuation_roulette`，减少多段候选的续追射线。更少的续追样本可能增加间接光的方差，此选项默认关闭。

`orca_sharc` 共用一批种子更新当帧 ORCA 和跨帧 SHaRC。`nrc` 使用可选的 NVIDIA RTXGI NRC SDK，SDK 不可用时关闭漫射间接光。缺少 RTXDI 头文件或硬件求交时，ReSTIR GI 也会关闭。三个预览方案一次只选一个，实际模式见 `report()`。

一次只选一种最终重建。TSR 的宽高比例可设为 50%–100%。DLSS 提供 DLAA、质量、均衡、性能。FSR 3.1.4 提供原生抗锯齿、质量、均衡、性能。`fsr_version` 报告实际运行库返回的版本，无法查询时为空。缺少相应运行库时回退至 TSR，诊断视图直接按输出尺寸绘制。

### 分通道降噪

用 `Settings.shadows`、`diffuse` 和 `specular` 分别设置主光软阴影、直接漫反射与镜面反射。各路可选 `Denoiser::Off` 或 `Nrd`（默认）。混合模式的降噪与最终抗锯齿独立，没有调用 RR。

`Settings.filters.nrd` 下的 `common` 调整通用参数，`sigma` 调整主光阴影，`reblur` 用于漫射与镜面两路。下面的例子设置 REBLUR 最大历史帧数。

```rust
use tileink::scene3d::hybrid::{Denoiser, Settings};

let mut settings = Settings {
    diffuse: Denoiser::Nrd,
    ..Settings::default()
};
settings.filters.nrd.reblur.history_frames = 36;
settings.filters.validate()?;
```

漫射 REBLUR 需要 Tileink NRD 桥接库 ABI 6。库缺失或旧库无法应用参数时，受影响的通道直接用本帧样本合成。用 `report()` 查看实际运行的算法。设置 `filters.nrd.common.split_screen = 0.5` 可在运行 NRD 的通道对照左侧输入与右侧输出。切换参数后会重新积累历史。

## GPU 光照传输

播放器默认等待当前帧。启用 `--queue-ahead` 后，CPU 会先提交下一帧，再等待前一帧。光追、RR 和显示仍在同一 GPU 队列中顺序执行。这样可以提高吞吐量，也可能增加输入延迟。自动曝光会复用视口的测光纹理，每帧根据当前图像重新测光。

RR 使用 RTXPT 引导。表面运动和镜面反射运动单独传递，平滑界面可以提供透射路径的信息。

当镜面只有一条有效的理想反射路径且允许跟随倒影时，主表面替换（PSR）让 RR 跟踪镜中物体。镜面本身的发光图案在重建前分离，在一次 RR 重建后按当前帧的采样位置合成。这个过程不增加历史缓冲。对于需要锁定表面运动的材质，可将运动阻断设为 `Full`。

每个视口保留一份 `scene::GpuTransport`。实时 Path 与离线 Reference 都从相机发射光线。独立光栅渲染仍可用。旧版 Hybrid 请求需要显式迁移到 Path。

```rust
use tileink::scene3d::sampling::scene::{
    GpuTransport, TransportMode, TransportSettings,
};
let mut transport = GpuTransport::new(&primary)?;
let mut settings = TransportSettings {
    mode: TransportMode::Path,
    ..Default::default()
};
settings.rays.max_bounces = 3;
transport.render(scene, &primary, &lights, settings)?.wait()?;
```

跨帧保留实例，每帧更新可见性和 `settings.frame`。Reference 使用独立采样位置，不累积跨帧历史。

原生视口可开启 `RaySettings::path_guiding`。运行 `reference_trace live` 时可设置 `TRACE_GUIDING=on`。引导使用上一帧的世界空间方向分布，与当帧辐射缓存分开选择。

内置 RR 只接收一份合并的 HDR 图像以及反向 Z 深度、两种运动、两种反照率和法线与粗糙度。第三方滤镜可独立请求分离光照。

每个视口的 `bounces` 是首表面之后的交互上限，反射、折射和 GI 共用，默认 4。Path 可在 Studio 的 **Indirect paths** 中选择 **Russian roulette**，在 Blender 勾选同名开关，或设置 `path_roulette: true`，按路径权重随机终止。在 1 SPP 的 Path 融合降噪模式下，如果没有发光表面、面光源、介质、镜面透射和缓存，粗糙表面反弹的光线命中下一个表面后，就可以在着色前做第一次轮盘。首表面直接光和这段反弹直接看到的天空完整保留。其他路径沿用着色后的轮盘。继续的路径按概率倒数补偿。只有当前采到的玻璃或水面透射跳过本次轮盘。连续透射逐次保护，后续反射或漫反射恢复正常判断。反弹上限不变。此选项不改变相机 SPP，可能增加单帧噪声，默认关闭。反弹上限低于 2 时忽略。Path 可以与 ORCA 同开。复用命中会直接采用缓存的间接光。启用轮盘时，支持轻量重建的独立 ORCA 种子与普通路径采用相同的存活概率和权重补偿。通用缓存路径和 SHaRC 更新仍不参加轮盘。

**Threshold (%)** 决定哪些间接路径一定继续。Studio 用百分比，默认 25%，对应 Blender 和 Rust 的 `roulette_threshold` 为 `0.25`。例如填 5%（`0.05`）时，吞吐量最大通道达到 0.05 的路径一定继续，0.025 的路径有一半机会继续，最低继续概率为 1/8。降低阈值会保留更多弱路径。

Path 和离线 Reference 统一使用 Local，Studio、Blender 和 Rust 接口都无需选择调度方式。旧版工程中的调度偏好不再生效。反弹上限为 0 或 1 时没有需要压紧的后续路径，着色器直接完成采样。

每个 40×40 像素区域分别收集存活路径。通常在第二次间接命中后压紧。Vulkan 上使用标准材质、无贴图、无实体介质且只有环境光时，关闭轮盘会把压紧推迟到第三次间接命中。各条带与各样本复用全精度路径缓冲。多采样按原顺序累加，已经分裂的焦散分支留在同一次调度内。分块灯光在屏幕顺序下计算。自适应分配、路径引导、缓存与降噪仍遵守各自的适用条件。Local 不会改变直接光模式、采样预算或轮盘设置。

单个方向光加环境光、固定层级的基础色贴图和规则二值裁剪是 Local 可以优化的另一类场景。符合条件的 Path 支持 1 SPP、关闭轮盘的标准粗糙材质，无镜面透射和体介质。叶片仍可双面漫透射。不透明表面保留独立的光源选择采样维度。增加光源、更换材质或改变输出要求时会重新判断。

DX12 和 Vulkan 默认用 `PathEntry::Compute` 发射融合的 Local 路径。符合条件的单样本 Path 可以在一次调度中完成相机求交、各次反弹和 RR 引导输出。各路径仍用硬件内联光追。省去队列后，驱动报告的显存用量仍可能增加。

在 1 SPP 的 Path 中，独立准备 RR 相机引导并通过 Local 队列执行 NEE-AT 时，兼容设备默认用 RayGen 发射首段和续段光照。相机引导仍用 Compute。尺寸检查包含边缘补齐的区块。调用 `renderer.set_path_entry(pbr::PathEntry::Compute)` 可让两段都使用 Compute。不同入口可能有浮点舍入差异。

符合条件的 DX12 原始 1 SPP Path 可用一次 RayGen 追完整条玻璃路径。标准无贴图材质、无 alpha 裁切、无体散射场景可省去续段队列。相机和各次反弹沿用原采样。显式请求 Compute 可以使用原有分段入口。

每条继续追踪的光路只入队一次。对使用独立 RR 引导、全像素单采样、网格灯和分区天空的兼容路径，首段将待追踪的光线入队。续段 RayGen 查询交点，未命中时计算天空贡献，命中时把同一交点交给 ClosestHit。SER 使用下一次是否终止的提示。ClosestHit 负责材质求值、NEE-AT、阴影和下一条光线，后续反弹无需重新入队。采样数和反弹上限保持不变。

命中分发随设备能力自动选择。DX12 需要 DXR 1.2、SM 6.9、硬件重排和兼容的 DXC。Vulkan 需要启用 `VK_EXT_ray_tracing_invocation_reorder` 特性。缺少支持时，或者场景需要体积自由程、解析灯相交等额外状态时，沿用兼容的内联求交路径。不同着色器入口的浮点舍入可能使后续自适应选灯结果不同。

在支持绑定后更新全部所需描述符的 Vulkan 设备上，每个已完成的帧槽可复用同一管线、描述符集和发射尺寸的续段命令。每帧仍更新资源绑定并执行全部光线查询。管线或发射尺寸改变时重新录制。分区加速结构和逐通道分析使用同一着色器直接录制。

支持 SER 的 DX12 续段优先使用已兼容 SM 6.9 的常规 DXC。常规编译器为项目固定的 1.8 时，自动查找并存的 `dxc-v1.9.2609`。Windows x64 在仓库根目录运行 `python .github/actions/setup-dxc/install.py --ser` 即可安装。缺少可用的新版时自动使用普通双段。`TILEINK_NATIVE_SER_DXC_PATH` 可显式指定续段编译器的绝对路径，优先级最高，路径无效会报错。首段、Vulkan 和其他程序继续使用常规编译器。

调用 `renderer.set_path_entry(pbr::PathEntry::RayGeneration)` 可请求 RayGen。设备、调度尺寸或算法不支持时使用 Compute。`renderer.ray_entry()` 返回最近一次输出实际使用的入口，切换偏好不会清空历史。

着色器根据当前材质表和光源选择变体。只有确认整个材质表无需实体介质栈时才省去体积计算，只有没有 IES 配光时才省去配光表查询。更改材质或配光会在下一次渲染时重新选择。

需要分段执行时，符合条件的 RAW 路径将区域内像素位置和实例槽无损合并，最多支持 2²⁰ 个实例槽，超出时使用常规记录。

Local 根据整个场景决定保存哪些路径状态。标准无贴图材质只需保存已命中的实例、三角形、重心坐标和距离，恢复时直接重建几何，无需重复追踪。纯环境光下已命中的路径可省去上一个接收点的信息。多层标准玻璃保留有序的实例栈，从材质表恢复折射率。需要贴图足迹、材质图或介质自由程时仍保存对应的完整状态。

点光、聚光和矩形支持 `Light::lumens`，方向光支持 `Light::lux`。点光可绑定 Type C、TILT=NONE 的 IES 文件。全景贴图可用 `GpuEnvironment::from_hdr` 读取 Radiance RGBE。

使用 `scene3d::sampling::scene::Daylight::bake` 可生成光追使用的地球天空。Y 轴向上，太阳方向指向日盘。日盘已计入环境光。缓存烘焙结果，方位变化时用 `GpuEnvironment::rotated` 旋转。改变太阳高度、海拔或气溶胶浓度后重新烘焙。

`PathSampling::Stratified` 对相机、选灯、散射分量和方向等用途分别扰动二维 Sobol 序列。固定种子、像素、帧号和路径配置时，从 128 增加到 144 SPP 会沿用前 128 个样本的取样值。每次渲染仍从头计算。单张图的误差可能因少数高亮路径而波动。

路径传输选择 `PathSampling::Adaptive` 时，可在 `GpuTransport` 或 `pbr::RaySettings` 设置 `adaptive_target_error`。默认值 0.01 约束预计保留样本的 `log2(1 + Y)` 标准误差，Y 是线性亮度。0 禁用提前停止。1、2 SPP 固定使用完整分层预算，3 SPP 起只在历史可靠时减少路径。诊断纹理 `allocation_history()` 的第四分量记录实际配额，未启用分配时返回 `None`。历史预测可能遗漏罕见高光。

在 DX12 或 Vulkan 上先提交主可见性、材质和光源，再调用 `GpuReferenceTracer::new(&primary)` 与 `render(scene, &primary, &lights, settings)`。等待末次提交后读取 `output()` 的浮点线性 RGB。Alpha 为有效样本比例，低于 1 时不能用作参考。每次调用从零开始，支持最多 32 次次级命中。

仓库的 `tests/transport_quality` 按场景保存 1080p 渲染 PNG。每个场景共用一张降噪后的 Cycles 8192 SPP 参考图。按该目录的 README 运行 Rust 测试，用 `quality-hybrid` 或 `quality-path` 选择混合光追或全路径追踪。用 tests 下的打开脚本启动对照页，复核逐图 Git 变更。

Path 的 RR 每帧只使用一个抖动的引导位置。最多三层表面参与引导生成，最后执行一次重建。

在原生全像素、分层采样的连续 RR F 渲染中，关闭辐射度缓存、路径引导和焦散求解时，场景密度会影响抖动周期。如果历史开始时按实例展开的三角形数超过像素数的 8 倍，相机会依次使用 128 个亚像素位置，前 8 个与常规周期相同。这个估算包含离屏几何，周期在历史重置前不变。每帧路径数保持不变。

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

自动曝光把 `RaySettings::exposure` 作为补偿。设为 `auto_exposure: None` 时使用固定曝光。显示阶段在重建后、叠加界面前测量线性 HDR，保留 `ray_output()` 原值。先限制自动增益，再加入补偿，总增益限制在 ±6 EV。

`renderer.set_ray_metering(None)` 保留对数平均测光。自动曝光开启时，调用 `renderer.set_ray_metering(Some(pbr::RayMetering::default()))?` 可使用 64 档直方图，默认增加画面中心权重，保留加权分布的第 5 至第 95 百分位。`EyeAdaptation` 分别控制从暗处到亮处、从亮处到暗处的速度。`adaptation` 设为 `None` 时立即适应，切镜头可调用 `renderer.reset_ray_exposure()` 直接采用下一帧读数。固定曝光不执行测光。

内置 `RayFilter::Rtxpt` 可通过 `set_super_resolution` 选择 `SuperResolution::Quality`、`Balanced` 或 `Performance`。运行库提供光追输入尺寸，RR 一次重建到输出尺寸。DLAA、Off 和不支持查询尺寸的桥接库保留原生分辨率。切换后重新提交场景。`ray_transport_output()` 给出实际光追尺寸，`RayLightingRate` 独立控制输入范围内的随机光照覆盖率。

`set_path_tuning` 先校验 `PathTuning`，再应用轮盘时机和最低存活率、NEE-AT 候选、ORCA 查询与 SHaRC 更新参数。`PathTuning::default()` 恢复原策略。

## NEE-AT 直接光选灯

`pbr::Material::exclude_from_nee` 默认关闭。明确开启后，直接光阴影射线略过该表面，相机和后续反弹仍可见。用于匹配指定灯罩的美术设置，可能引入能量偏差。

直接光统一采用 NEE-AT。DX12 和 Vulkan 在当前帧按光源功率分配整数区间，正向抽取和反向 MIS 查询使用相同的离散概率。只剩一个光源时直接选择。两灯场景无需历史也可按着色点计算局部概率。分层单样本路径可在缓存更新和查询时继续提供反馈。自适应、引导和离线 Reference 等路径使用不依赖反馈的提议分布。

实时 Path 在 NEE-AT 反馈开启、还有其他光源且灯表容量足够时，会对高亮集中的大幅 HDRI 分块。GPU 为亮区分配更细的天空光源，旋转环境时复用分块。直接光使用块内平均值，背景和反射射线仍可读取原图。窄高光可能产生局部误差。离线 Reference 保留原图逐方向求值。

分层采样、联合 MIS、不使用缓存、引导和焦散分支的 Path 自动使用局部反馈。多 SPP 共用一张当帧表，每帧更新一次反馈。位置紧邻、能量相近且朝向一致的发光三角形可共享选灯项。选中一组后仍按真实三角形、纹理和遮挡求值。灯位或功率改变后会重新按当前功率分配采样机会。

每个 8×8 区块存储 128 个选灯条目，64 个来自区块内像素，另外 64 个从周边的 2×2 邻域反馈中分层抽取。相同条目的出现次数决定局部概率。物体和深度检查通过后才会读取重投影的局部表。表面候选按 BSDF 的方向概率密度和最亮颜色通道加权。发光网格先用预估功率参与竞争，选中后再读取实际发光纹理和透明度。默认每次从五个候选中选择一个检查遮挡。局部表有效时抽取三个局部和两个全局候选。首交若能在世界空间网格找到邻近光源，会预留一个局部名额给它。历史失效时，网格仍可提供这一个候选，其余来自全局表。光锥过宽或发生体积散射后只用全局表。存在折射材质时，附近面光源还可引导首个漫反射方向，光路仍实际经过玻璃。直接光和反弹命中共享采样概率。历史只影响选灯。`nee_at_history_index()` 返回可用的连续反馈帧数，重置时为 0，无反馈或不足两个光源时为 `None`。

PBR 的自发光贴图在所有模式下都进入直接光采样。三角形内四个等面积区域的中心用于估算功率，照明时按实际采样点插值 UV 并读取贴图。底层显式 `MeshLight` 仍使用调用方提供的恒定辐亮度。

## RR 每帧光照采样比例

`pbr::RaySettings::lighting_rate` 控制本帧哪些像素继续追踪光照路径。相机可见性、自发光和 RR 引导仍覆盖原生分辨率。RR 的输入和输出尺寸相同，使用 DLAA。默认每个像素都追踪光照。

| `pbr::RayLightingRate` | 比例 | 每个完整 2 × 2 像素块的光照样本数 |
| --- | ---: | ---: |
| `Full` | 100% | 4 |
| `ThreeQuarters` | 75% | 3 |
| `Half` | 50% | 2 |
| `Quarter` | 25% | 1 |

采样位置会轮换。追踪到的光照按选择概率的倒数补偿。低比例会增加噪声，尤其容易影响运动中的细线、高光和新露出的表面。切换比例会重置 RR 历史。原生 1080p 选 75% 时，每帧最多追踪 1,555,200 条光照路径，仍生成 2,073,600 个像素的引导数据。只有光照的一部分工作量随比例变化。

低于 100% 时需启用 RR，选择 1 SPP、分层采样、联合 MIS 和 Path。关闭辐射缓存、路径引导和焦散分支。第三方插件需要通过 `supports_sparse_lighting` 声明支持。Blender 中用 **Lighting pixels**，场景播放器中按 **F12**，在 **Rendering → Lighting pixels** 中设置。ORCA 的种子占比单独控制用于间接光共享的样本数。

## 交互式 Reference

在 Demo 打开 **F12 → Rendering → Reference → Progressive**。移动时显示实时画面，停稳后锁定同一机位和动画时刻，独立累积 Tileink 的场景线性路径样本。参考沿用当前场景和反弹上限，跳过实时降噪和辐射缓存。用 **Select region** 拖框可只采样局部，投影、纹理过滤和采样地址仍使用原画幅。点击 **Full frame** 恢复全图。

**Wipe** 左边显示冻结的实时图，右边显示参考图。直接拖动画面或调整 **Divider**。切换 **Error heatmap** 查看同一曝光与色调映射下的 sRGB 通道平均绝对差。黑色表示一致，红色表示达到 **Heat scale** 上限，洋红表示无效。低样本参考仍含噪声。

**Target SPP** 默认 4096，旁边的下载图标导出选区线性 EXR。增加样本目标可以续算。**Noise limit** 可按区域亮度的估计标准误提前停止。隐藏面板继续渲染，关闭 **Progressive** 释放参考缓冲。Rust 调用方用 `Renderer3D::begin_ray_reference` 创建会话，调用 `advance` 累积，调用 `present` 比较。提交下一帧后重新创建会话。

- **Noise heatmap** 显示线性亮度标准误与均值的比值。**Heat scale** 决定红色上限。
- **Confidence** 用样本数和噪声相对 **Noise at 50%** 的大小估计稳定性，此项只改变评分。黑色表示高，红色表示低或未知。分数不能反映系统性误差。
- **Pixel Inspector → Pick pixel** 点击选区内的像素查看线性 RGB、噪声、样本数和首交材质。点旁边的导出图标保存 JSON，内含可用的 RR 引导和第 1 条参考路径的独立回放。Esc 退出拾取。

使用 `advance_batch` 时，每次预览之间可为选区内所有像素统一累积 1–8 个样本。用 `ReferencePreview::Noise` 或 `ReferencePreview::Confidence` 查看热力图，按需调用 `inspect_pixel`。

## 渲染分层和线性 EXR

Demo 中按 F12 打开 **Rendering → Diagnostics**。用 **Render layer** 查看最终图、原始路径结果、直接光、间接光、自发光与天空、漫反射、镜面反射或透射。用 **RR inspection** 查看实际的 RR 输入和输出、漫反射率、镜面反射率、法线、粗糙度、深度和两种运动矢量。点击当前下拉框右侧的下载图标，导出显示变换之前的单视图 RGBA32F EXR。深度保留反向设备 Z，运动保留归一化 UV 位移。

光照分量来自同一帧的采样，保留 RR 之前的噪声。选择 100% 光照像素并关闭间接光缓存。引导视图需要 RR。F12 只控制面板显隐，切回 **Beauty** 才关闭诊断并释放额外纹理。Rust 调用方可使用 `Renderer3D::set_ray_view` 和 `capture_ray_view` 检查同一帧，不增加光线或 RR 调用。

## NVIDIA NRC 可选间接光缓存

在 Demo 的 F12 缓存面板或 Blender 勾选 **NVIDIA NRC**，也可设置 `RaySettings.nrc = true`。默认关闭。需要完整光照像素、Path、分层采样、1 SPP、至少两次反弹。单独使用，关闭 ORCA 和 SHaRC。网络从当前视口的路径在线学习，允许部分间接路径提早结束。新场景的间接光可能暂时偏亮或偏暗，训练也会占用显存和 GPU 时间。

Windows 上用 `scripts/ps1/build_nrc.ps1` 构建本地适配器，`TILEINK_NRC` 指向其绝对路径。缺少运行库或硬件不支持时使用原路径。检查 `Renderer3D::nrc_active()` 或跑分报告的 `nrc_active` 确认是否生效。SDK 不随项目分发。

## ORCA 与 SHaRC 间接光缓存

`RadianceCache::Native` 为默认值，对应界面里的 Off。试用 `RadianceCache::Orca { seed_percent: 6.25, voxel_size: 0.0625 }` 时，设置 `GpuTransport::set_cache` 或 `pbr::RaySettings::cache`。按比例手动指定种子像素数，`voxel_size` 为世界空间最小单元的边长。所有像素独立追踪相机射线，符合条件的漫反射次级命中可以复用本帧种子的间接光。未命中时继续追踪。共享可能改变局部间接光，参考图请使用 Off。

启用缓存需要 Path、分层采样、1 SPP 和至少两次反弹，关闭路径引导、焦散分裂与光子功能。种子比例大于 0 且不超过 100%。100% 只绕过 ORCA。时间降噪的历史独立维护。

独立 ORCA 在全像素、单样本、已分离首交引导的 Local 路径上支持轻量重建。它需要 NEE-AT、基础贴图和简单材质分量。每个分区仍选一个种子，在两个对称位置中优先选择漫反射概率较高的表面。首段采到窄反射或透射时保留原光路。对可复用的首次间接命中，先处理自发光、材质贴图和法线，再查当前体素和它的上一级。命中后跳过该点完整的散射计算、直接光采样和后续反弹。未命中时正常着色。其他材质组合和 SHaRC 联合模式按原有五级 ORCA 路径处理。

使用 `RadianceCache::Native.with_orca(true).with_sharc(true)` 同时开启两个缓存。单开 `RadianceCache::Sharc` 时，更新预算约为像素数的 1/64，1080p 每帧额外追踪 32,400 条路径。更新可以复用已准备的首交，按场景亮度抑制异常高亮，并向最近三个顶点回传光照。世界空间网格按位置、距离层级和几何法线方向索引。有效历史可提前结束更新。相机平移时，新单元可从相邻层级补充历史。合并后所有像素照常追踪相机射线，仅当间接命中的材质和光线足迹满足条件时复用缓存。

组合模式用 ORCA 的比例选择更新路径，更新可以继承 SHaRC 历史。出图时先查 ORCA，未命中再查 SHaRC。每条路径最多复用一次。实现独立于 NVIDIA SDK。更新与查询会增加计算量和显存占用，收益取决于能省去多少次反弹。两个缓存都关闭时不分配网格。

## GPU 场景查询

用 `device.supports_ray_queries()` 检查 DXR 1.1 或 Vulkan 内联射线查询能力。Vulkan 还需要存储缓冲区数组的非统一索引，呈现设备需请求 `PresentationOptions::ray_queries`。示例中的 `scene` 就是绘制时使用的 `Scene3D` 或 `pbr::Scene`，`target_id` 是目标实例的场景 ID 或 `motion_id`。相机需使用有限远平面，裁剪深度为 0 到 1。

对于共用同一张重复纹理、带正 Alpha 裁剪阈值的变形网格，Tileink 可以用透明度微映射提前排除完全透明的区域。叶缘和其他不确定的区域仍执行原始着色器测试。只改变顶点位置时可复用微映射，透明区域改变时重建。连续混合保持原有计算。

Vulkan 需要在创建设备时启用透明度微映射扩展。DX12 需要 DXR 1.2 和支持相应管线标志的运行库。Windows x64 MSVC 版 Demo、Blender 工作进程和共用测试程序会优先加载程序旁或用户工具缓存中经过校验的 Agility SDK 1.620.1，缺失或校验失败时使用系统运行库。支持硬件重排的 DX12 续段自动使用可用的 DXC 1.9。不支持重排或微映射的设备保留对应的常规路径。导入设备仍使用宿主运行库。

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

RTX MG 支持保留原始几何，也支持连续 LOD。静止机位可以复用刚体选中的页面，移动或变焦后重新选级。若页面展开会超出 24 位查询编号容量，重复的大型刚体按投影误差选择共享的几何级别。同档满足其中最严格的精度要求。共享后重新核对剩余编号，容量够用的其他网格继续独立换页。部分入镜和离屏的这类实例保留原模，可与选级页共用一个顶层加速结构。

在包含固定簇或形变流的 TLAS 里，原精度的静态连续网格和合成一块的多页刚体可使用普通三角形 BLAS。独立页面和形变流仍使用硬件簇。两种结构共享同一个选级结果。只有合并网格时，显式开启 RTX MG 仍会构建簇。

`clas_pool_mib` 与 `geometry_pool_mib` 默认各 2048 MiB，按需增长。零会关闭对应的闲置保留。当前帧和未完成的命令保留所需资源，可以超过目标。`ctx.mega_geometry_usage()` 分别报告簇加速数据及受管顶点、索引的逻辑字节。纹理、图集、临时缓冲、TLAS 和 RR 另计。

可通过 `SamplingDevice::supports_opacity_micromaps()` 确认硬件能力。Tileink 为符合条件的镂空网格烘焙不透明度微贴图（OMM）。动态网格支持分量为 0 或 1 的 UV0 角点，顺序可以不规则。普通静态三角形可以复用任意形状的 UV 三角形，要求重复率足以抵消微图和索引的存储成本，且所有共享实例的 BC7 透明度测试兼容。仅跳过能证明完全透明的区域。遇到不确定的覆盖、互相冲突的实例或不支持微图的设备，仍由着色器逐次判断。`view.opacity_mapped_triangles()` 不重复统计共享网格和姿态的实例。

共享 UV 表只需硬件光线查询，无需设备支持 OMM。当所有需要透明度测试的网格都能复用静态 UV0、使用重复寻址的块压缩硬裁剪贴图，且附加表平均不超过每三角形 8 字节时，Local 会从共享表读取三个角点的原始浮点 UV。变形网格、顶点透明度和高开销布局继续读取原顶点。

**几何精度与光追结构可独立选择。** 用 `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?` 为网格创建层级。`pbr::Scene::max_error_pixels` 为零时保留原始三角形。正值允许光栅和光追共用一组完整的细化页。`Renderer3D::ray_scene()` 返回上一次光追绘制实际用到的几何，独立的 `Scene::queries` 仍遵循调用方的查询策略。简化后，命中实例 ID 仍指向原对象，三角形编号属于当前页。

`Renderer3D::set_lod_cache_budget(bytes)` 约束空闲页和对应静态底层加速结构的总字节数。默认 64 MiB，零表示不保留空闲页。预算不会降低在用几何的精度。投影误差只衡量相机空间的几何近似，无法约束放大反射或阴影位移。对照渲染请使用零误差。

外部求值的动态网格可用 `deform::Stream::from_lod_vertices(&mesh, vertices)?` 跟踪相对绑定姿态的位移范围。共享姿态的实例按每个细化组取最高需求。没有有效位移范围时使用完整网格。RTX 动态网格可复用簇模板，带透明度微贴图的簇直接构建。两条路径都只更新位置发生变化的簇。

外部程序已经算好顶点位置和法线时，可用 `deform::Stream::from_evaluated_vertices` 创建每顶点 32 字节的姿态流。固定拓扑下按原顶点顺序调用 `update_vertices`。快照返回零切线。需要让 GPU 蒙皮或形态变形写入切线时，使用 `Deformer::stream` 或 `Stream::from_vertices` 创建每顶点 48 字节的完整姿态流。

多个流一起更新时，在帧间保留一个 `deform::VertexUploads::default()`。每帧只把有变动的流放入 `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`。每个流只传一次，所有顶点按绑定顺序排列。空批次、重复目标、跨设备或无效姿态会在提交前报错。可立即复用 CPU 暂存区，同队列的绘制依次读取新姿态。GPU 蒙皮使用 `deform::evaluate_batch`，共享同一份 `&Pose` 的多个部件只生成一份关节矩阵，仍分别输出顶点。

Path 使用普通 TLAS 时，同一实例上共同运动的多个材质部件可以共享一个底层加速结构。运动历史为每个这样的实例保存一份变换矩阵，保留各部件的独立命中编号和顶点姿态。如果连续两帧的部件分组改变，重投影按上一帧的分组查找矩阵。DX12 在同一构建阶段批量切换独立姿态副本的资源状态，在复制完成后再构建加速结构。

普通 TLAS 构建完成后，如果只更新姿态，实例变换、材质和可见性等都没变，场景会同时复用实例描述符和着色器实例表。此时 `SceneStats::upload_bytes` 可以为零。这个计数不包含单独提交的顶点数据。变化的网格仍会更新包围盒和加速结构，时序重投影仍可读取上一帧顶点。

Path 可通过 `pbr::RaySettings::tlas` 传入 `TlasPolicy`，与 `geometry` 及几何精度独立。`renderer.ray_scene()` 返回的快照可以查询 `tlas_mode()`、`partition_count()` 和 `acceleration_bytes()`。`stats().partitions_touched_upper_bound` 为更新分区数量的上界。顶层分区可减少未变化区域的更新，但仍会影响光线遍历成本。对比时应把构建、光照和整帧分开计时。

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

固定拓扑可用 `edit_transforms` 按槽提交稀疏变换。需要单独查询一批光线时，用 `GpuQueries::run` 按输入像素位置写回最近命中。无效射线的命中状态为 -1。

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
| `LightSelection::NeeAt` | 默认使用当前帧的 NEE-AT 分布，重要性乘数只影响选灯概率 |
| `LightSelection::ReGir(LightGrid::default())` | 在固定世界网格预选候选灯，`origin` 是网格最小角 |
| `LightSelection::ReGirClipmap(LightClipmap::default())` | 跟随相机，对齐世界格点。默认 4 层，层间格宽翻倍 |

ReGIR 每格保留 `slots` 个样本，每个样本从 `candidates` 次抽取中重采样而来。格内允许重复选中同一盏灯。格内候选与格外采样均来自 NEE-AT。多层网格支持 1 到 12 层，`refresh_period` 表示轮换所有槽位需要的帧数，不能超过槽位数。新进入的格子或灯表发生变化时立即刷新。纹理宽度是 X 格数乘槽位数，高度是 Y 格数乘 Z 格数乘层数，均需在设备限制内。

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

独立 NEE-AT 抽样时 W 是选中概率的倒数。ReGIR 提供经过重采样的校正权重。后续估计要乘以 W，矩形、网格三角形和天空还要除以条件立体角密度。其他灯的密度字段为 0。空样本和被遮挡的样本都要计入抽取次数。

### 固定拓扑的 GPU 变形

用 `deform::evaluate_gpu` 在同一次提交中写入多个紧凑姿态流。调用方提供着色器、静态输入和覆盖全程的包围盒。保持顶点顺序与 UV 稳定。DX12 和 Vulkan 可以用 `Mesh::with_pose_levels` 给同一姿态注册多个索引层级，按各实例的投影误差选级，光栅、阴影和反射共用选中的几何。保留全部实例，包括相机外的投影物。误差为零时使用原始网格，先确保源顶点已经驻留。

在 DX12 和 Vulkan 上，`deform::evaluate_gpu_resident` 允许插件直接写入常驻的光追顶点缓冲。每次调用都要逐项匹配 `GpuDestination`。`Atlas` 沿用原来的纹理写法。`Vertices` 绑定可写字节缓冲区，顶点 `i` 的位置和法线分别写到字节偏移 `32 * i` 和 `32 * i + 16`，各占一个 `float4`，末分量分别为 1 和 0。写满最后一行的填充，每行 256 个顶点。资源句柄只在当前批次有效。只支持纹理写入的插件可继续使用 `deform::evaluate_gpu`。

对视锥外的动态实例，`PoseView` 用单像素相机锥在运动包围盒最近距离处的宽度估算几何误差，并计入缩放和剪切。每个实例在提交前选级，反弹途中沿用这一层。像素预算不规定颜色误差。曲面反射会放大细节，制作参考图时请用原始精度。

使用 Rust 风动插件时，把需要独立控制的树干、枝条和叶片分成不同的 `lod::Surface`，仍可共用一个骨架。插件分别计算形变和简化误差，对具备共同转轴且拓扑独立的窄条或折面进行拟合。相机或误差变化后，用全部视图和实例重新调用 `Model::prepare`。传入零误差视图可恢复原始顶点和法线邻域。

`Model::new` 生成的风动层级由通用几何系统选择。选择「连续 LOD」并给出正误差时，具有可用层级的实例可分别选级。普通三角形 BLAS 和 RTX Mega Geometry 都使用该选择。影视渲染时，把 `PoseView` 的误差与场景 `max_error_pixels` 都设为零，重新调用 `prepare` 并绑定原始网格。

首次调用 `Scene::render_rays`。后续只改变姿态、相机或解析光源时，先检查 `Renderer3D::can_render_ray_poses(view)`，通过后调用 `render_ray_poses`。若目标层级未驻留，或形变实例的变换、材质、网格光、目标尺寸、包围盒或渲染设置改变，重新提交场景。

`Renderer3D::render_ray_transforms(&target, view, &lights, &[(index, model)])` 可单独移动刚体。首次用 `Scene::render_rays` 提交无形变流、`max_error_pixels = 0.` 的场景。`index` 从零开始，按最近一次完整提交的 `Scene::instances` 顺序取值。`model` 是完整的局部到世界矩阵。未列出的实例保持上次位置。重复编号、越界、奇异或非仿射矩阵会让整批编辑失败。再次完整提交时以调用方的场景为准。

用 `pbr::Material::ray_visibility` 区分主相机和后续光路。`RayVisibility::All` 是默认值。`Secondary` 适合第一人称角色的世界模型，保留反射、透射、间接光和阴影。`CameraOnly` 适合相机前的手持模型，仅在镜头中显示，自发光也不参与世界选灯。两份模型使用不同的 `motion_id`。此设置用于渲染器管理的光路，独立的场景查询仍使用调用方的掩码。

对于会增删刚体的连续世界，可以在首次提交前调用 `renderer.set_ray_streaming(true)`。默认关闭。使用稳定、唯一的 `motion_id`，不要把数组下标用作身份。带有次级运动引导的 RR 在实例集合变化时，通过标识、几何、材质索引及可见性匹配仍在场的实例，按上次成功提交的行号读取变换。新对象不会读取其他对象的旧姿态。这个优化只适用于无形变流、无分组和无分页的标准刚体场景。切换世界、跳切镜头或重新分配标识时仍需调用 `reset_history()`。

**流式场景的首次提交**

在 DX12 和 Vulkan 上，应用可以把已经上传的静态三角网格按批交给 `renderer.prepare_ray_meshes(&[&mesh_a, &mesh_b])?`。每批返回一个 `NativeSubmission`。应用负责限制在途批数并回收提交。保留原来的网格对象，在同一渲染器上提交完整场景。同一队列按顺序执行，应用不必在每批之后阻塞等待。预构建不发布半个场景，也不生成相机历史。空批次会报错。网格被替换、从缓存淘汰或使用不同的加速结构格式时仍可能需要重建。

`set_ray_streaming(true)` 与上述接口可分别使用。流式模式下，可用部分绑定且资源上限充足的 Vulkan 设备为几何描述符表预留容量。表超过预留容量后正常增长。着色器可以在执行时选择读取紧凑 UV 表或原始顶点。未开启流式模式、设备缺少所需能力时沿用按需选择的布局。应用仍然负责加载顺序和每次提交的工作量。

应用可在创建设备或启动编译线程前调用 `NativeContext::set_runtime_cache_directory(&absolute_path)?`。目录由当前进程中同一份链接的渲染器共享。选择可信的本地绝对路径，`runtime-shaders` 存放编译产物，`native-pipelines` 存放设备相关的管线缓存。`TILEINK_NATIVE_SHADER_CACHE_DIR` 和 `TILEINK_NATIVE_PIPELINE_CACHE_DIR` 分别优先。未配置的应用保持原默认路径。在同一个进程内再次指定不同的根目录会返回错误。

在 DX12 和 Vulkan 上，`Renderer3D::render_ray_meshes` 可以只替换几个刚体网格。先以 `max_error_pixels = 0.` 和普通 TLAS 提交完整场景。每个替换项是最近一次完整提交中的实例下标和 `&Mesh`。保留变换、材质、运动 ID 和其他实例的动画。只支持独占的普通固定网格槽位，使用标准 `Vertex`，不能有 Alpha 裁剪、变形、运动别名或成组 BLAS。场景有网格光源、虚拟分页或分区加速结构时，请重新提交完整场景。

`scene3d::streaming::GeometryStream` 可在相同条件下按需载入网格。保留跨帧的 `MeshPage` 句柄，调用 `Renderer3D::render_streamed_rays` 时给出本帧所有在用的流式槽位。调用方确定需要哪些网格，包括参与遮挡、反射和间接照明的物体。未命中时会等待完整资源，读取或校验失败会返回错误。可选的 `prefetch` 提示只影响准备时机。

`StreamBudget` 分别控制工作线程、主机暂存和设备缓存。启用 GPU 时间戳并正常回收帧后，调度器按已完成帧的 CPU、GPU 耗时和实际传输成本安排提前上传。缺少计时或余量时，预取只准备主机数据。缓存优先释放未使用的旧页，并计入网格所持的 BLAS。当前必需资源可能超过目标，队列中尚未完成的工作仍保留自己的引用。

DX12 与 Vulkan 可以让同批上传的小型固定网格共享显存页。普通 TLAS 的刚体变换复用原有网格地址和材质数据，每批上传 16 字节头部，每个变动实例上传 52 字节，保留 FP32 精度。PTLAS 仍按分区更新。

Path 视口会自动合并符合条件的重复变形部件。它们共享底层 BVH，保留每个部件的材质和姿态。部件需要成组连续出现，变换和查询策略一致。分开运动时会重新构建。普通 TLAS 的上层更新周期可通过 `BuildPolicy::pose_top_refits` 与底层维护分开。1 SPP 分层采样、无发光表面和实体介质、固定基础纹理层等条件成立时，带引导数据的 Local 路径还可融合执行。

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
