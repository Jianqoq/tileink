# 面灯半影的固定斑块

三维联合提议、独立选灯试验及其快照均已撤回。以下保留两项试验的结果及 NRD 输入复查。后续 SIGMA 接入以日光阴影修复 89976440 为基线。

## 复现与测量

基线 `89976440` 包含已推送的日光阴影修复。用户的全图与 `bounce/vulkan.hybrid.png` 逐像素一致。裁图约为 x 1367–1862、y 350–553。场景的矩形发光面由两个三角形组成，挡板遮住部分灯面。本文主要观察右侧绿墙由亮到暗的半影。

用 64 × 40 个灯面采样点积分其直接光。按两侧余弦、距离和有限射线与挡板的交点计算贡献。将加权灯面可见率在 10% 至 90% 且落在裁图中的绿墙像素纳入比较。这个积分给出半影掩码和独立的直射光参考。画面参考使用原有 Cycles 8192 SPP 降噪 PNG。

RTX 4090，原生 1920 × 1080，硬件求交，默认四级级联和 32 个基级方向区间。固定相机预热 30 帧，读回随后 49 帧。合成图用 RELAX、REBLUR 和 DLAA。拆层视图关闭最终 AA，以线性光照验证。此场景没有 SIGMA 独立处理的方向光。

## 两种可见变化

单帧的斑块会随级联间接光起伏。Vulkan 在绿墙半影的逐帧亮度 RMS，RELAX 后的直射光为 0.000558，间接光为 0.000954。先在隔离副本限制变量，检查更多二次光源样本、更多间接方向和不同重建方式。RMS 相对于各像素的 49 帧均值计算，帧差使用同一像素相邻帧。

| Vulkan 隔离试验 | 间接光 RMS | 最终画面 RMS | 最终画面相邻帧 RMS |
| --- | ---: | ---: | ---: |
| 原版 | 0.000954 | 0.000666 | 0.000463 |
| 二次光源采样增加到八次 | 0.000720 | 0.000550 | 0.000263 |
| 按方向样本的等效数量加权探针插值 | 0.000961 | 0.000611 | 0.000440 |
| 末级重建使用二次 B 样条 | 0.001134 | 0.000646 | 0.000412 |
| R2 使用独立的全帧偏移 | 0.001016 | 0.000642 | 0.000406 |
| 每像素两条 R2 探针输入射线 | 0.000769 | 0.000590 | 0.000269 |

双方向试验降低了相邻帧变化，Vulkan 半影宽度在生产版双样本复核中为 127.17 → 126.98 像素。它未解决复查指出的固定斑块。离线同平面 65 像素盒式卷积对间接光 RMS 仅改善约 8%，并改变平均光照场。插值、宽滤波、独立帧偏移和增采样均留作试验。

## 固定斑块的根因

分别计算相对物理参考的平均直射光误差和相对 Cycles 的平均完整图误差。用归一化的 7 × 7 与 45 × 45 盒式滤波之差抽取斑块尺度，滤波核只归一化同一面绿墙上的值。原版 Vulkan 的直射误差在前 24 帧与后 24 帧的空间图案相关性为 0.843。关掉直射时空复用后，固定图案相关性升为 0.967。间接光在分离视图中有更大的逐帧扰动，但其均值残差的带通 RMS 为 0.000312，直射光为 0.000867。把间接方向增到两条，完整图固定残差仍约为 0.000855，原版为 0.000853。

旧的 `choose_light` 给灯 ID 和灯面的一个坐标分别调用 `sample_square`，使用同一个样本序号。两次调用的 R2 第一维只有固定的环形偏移。对一个像素，知道灯 ID 后，那个灯面坐标必然落在被截取的一段范围。重放时使用独立灯权与面内密度的乘积，实际条件采样却不覆盖面内的所有位置。时间累积会保留这种偏移。PBRT 的低差异采样章节用选灯和采灯面说明了同一问题。

复算着色器中的固定点序列，用 32 个固定像素种子，每个取 4,096 个两灯等权样本。旧序列选中第一盏灯时，灯面第一坐标的平均值在 0.2562–0.7442 之间，理想值为 0.5，部分像素在某些八分之一的灯面区间没有样本。三维联合序列下，范围为 0.4966–0.5030，条件均值 RMS 误差从 0.14665 降至 0.00197。

## 已撤回的联合提议

试验着色器使用带每像素平移的三维 R3 固定点序列。两维生成灯面坐标，第三维选择灯。概率以及 ReSTIR 的规范样本与可见性权重沿用同一份定义。只剩一个可抽样灯时，直接选它且概率为一，保留原二维位置样本。已有的预采样池独立产生灯和位置坐标。每个有效像素的级联仍发一条路径，直射光仍对最后的胜者查询一次可见性。未增加历史状态、显存中的图像或降噪强度。

试验的 GPU 采样检查验证了每个种子对两盏灯的灯面四个象限都有正确的覆盖。可视验证使用已有的 `bounce` 场景、原始机位和固定 Cycles 参考。

## 联合提议的同机位验证

下表使用修复前后各 49 帧的线性读回。DX12 诊断使用相同的系统 SDK 616。固定斑块为带通后的 49 帧均值误差 RMS。相邻帧亮度差反映动态变化。宽度中位数沿绿墙九个列段测量，在各自亮暗端点之间取 90% 到 10% 的过渡宽度。

| 后端 | 完整图固定斑块 RMS | 相邻帧 RMS | 半影宽度 |
| --- | ---: | ---: | ---: |
| DX12 | 0.000847 → 0.000717 | 0.000481 → 0.000438 | 126.98 → 127.57 px |
| Vulkan | 0.000853 → 0.000704 | 0.000463 → 0.000459 | 127.17 → 127.85 px |

在 Vulkan 拆出的直射光中，固定斑块从 0.000867 降至 0.000688，约 21%。半影平均线性亮度从 0.05134 到 0.05131。固定斑块变弱，剩余的随机直接与间接光噪声在单帧仍可见。用 NVIDIA RELAX 参数默认值关闭亮点抑制的对照把完整图固定斑块进一步降到 0.000674。这个开关的效果依赖更大场景里的高能样本，未纳入修复。

试验期间两个后端各生成六个原生 1080p 混合光追快照，已随实现撤回。下表以原有 Cycles PNG 为参考，使用显示变换后的 8 位 RGB 平均绝对误差。它包括单帧的采样波动和整图亮度偏差，与上表的 49 帧固定斑块尺度不同。

| 场景 | DX12 | Vulkan |
| --- | ---: | ---: |
| bounce 绿墙半影 | 2.960 → 2.723 | 2.852 → 2.659 |
| bounce 整图 | 5.326 → 5.436 | 5.393 → 5.377 |
| room | 11.083 → 11.054 | 11.078 → 11.061 |
| soft | 1.421 → 1.421 | 1.420 → 1.422 |
| textured_mesh_light | 1.506 → 1.469 | 1.499 → 1.464 |
| indirect_wall_leak | 7.895 → 7.884 | 7.867 → 7.885 |
| furnace_mesh | 0.597 → 0.593 | 0.597 → 0.593 |

未跑性能测试。每次联合提议增加一个采样维度。光路数、可见性查询数量上限和历史缓冲沿用原配置。

## NRD 输入复查

bounce 场景的两块发光三角形构成一盏矩形网格灯。运行报告显示阴影降噪关闭、漫反射由 NRD 处理。因此这面墙的直射光走 RELAX。现有单灯 SIGMA 输入只为方向主灯和内置日光太阳盘打包遮挡距离与半影。接触阴影也仅沿同一主灯，影响局部可见性。平直绿墙使用无贴图的恒定材质。固定机位让这组检查优先隔离辐亮度与滤波输入。

| Vulkan 右墙直射光 | 固定斑块带通 RMS | 相邻帧亮度差 RMS |
| --- | ---: | ---: |
| 原始直射光 | 0.001901 | 0.071215 |
| 基线 RELAX | 0.000867 | 0.000434 |
| 仅旁路 RELAX 空间预滤波 | 0.000939 | 0.000508 |

这些值来自同一裁区、30 帧预热和后续 49 帧。表中三个直射层读回统一关闭最终抗锯齿。关闭预滤波增加了斑块尺度的误差。原始输入中的有限样本差异仍存在，最终截图难以单独归因。

Tileink 为全遮挡的储备池样本查询首个遮挡距离，为有贡献的样本存光源距离。绿墙半影区全遮挡样本约 60%，两组距离中位数分别为 1.08 和 2.06 场景单位。NRD 的 RELAX 预滤波会因这些距离差异调整权重。RTXDI FullSample 的直接光实现只在可见辐亮度有贡献时提供灯距。全遮挡样本的 RGB 和距离均为零。对照只替换这个引导约定，SIGMA 继续使用真实挡板距离。 [RELAX 预滤波](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/RELAX_PrePass.cs.hlsl) · [RTXDI 参考着色](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Samples/FullSample/Shaders/LightingPasses/ShadingHelpers.hlsli)

Vulkan 隔离试验仅给有贡献的漫反射样本提供到灯面的距离。49 帧绿通道原始直接光逐像素一致，全遮挡的 1,253,496 个半影样本距离均为零，保留贡献的样本距离不变。直射斑块带通 RMS 从 0.000867 增至 0.000919。完整图的固定斑块从 0.000853 增至 0.000889，半影线性平均亮度从 0.05134 降至 0.04816。相邻帧差有下降，但更暗的半影偏离参考，因此保留原距离输入。RELAX 预滤波也保留原设置。

## 已撤回的独立选灯试验

RTXDI-Library 的初始局部灯采样与无限远灯采样，分别取得选灯随机数和灯面坐标，再用该样本的提议概率更新储备池。独立实现采用 Tileink 已有的均匀哈希单独生成选灯数，沿用二维 R2 灯面序列及原有概率表。共同的选择函数用于混合光追的首交灯光建议和次级直射采样。储备池选中样本沿用原有的可见性与遮挡距离查询。NRD 参数和历史状态沿用基线。 [NVIDIA 初始采样](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/main/Include/Rtxdi/DI/InitialSampling.hlsli)

用相同的 4,096 次、32 像素条件覆盖诊断单独比较第二套策略。旧方案选中第一盏灯后，灯面第一坐标的均值在 0.2574–0.7475，八等分区间最低计数为零。独立选灯后，均值在 0.4852–0.5102，全部区间得到覆盖。这里只用直方图统计各区域的覆盖。

同一帧范围读取带 DLAA 的最终图。DX12 的基线与试验均为系统 SDK 616。半影宽度用九个绿墙列区的局部亮暗均值归一化，并插值定位各区 90% 与 10% 的亮度交点。宽度报九列区中位数。

| 后端 | 固定斑块 RMS | 相邻帧亮度差 RMS | 半影宽度 | 平均线性亮度 |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 0.000847 → 0.000688 | 0.000481 → 0.000265 | 122.86 → 123.86 px | 0.05126 → 0.05146 |
| Vulkan | 0.000853 → 0.000683 | 0.000463 → 0.000262 | 122.82 → 123.49 px | 0.05134 → 0.05147 |

Vulkan 拆层里的直射光固定斑块 RMS 从 0.000867 降到 0.000754。最终图对 Cycles 的半影均值误差 RMS 为 DX12 0.00842 → 0.00821，Vulkan 0.00839 → 0.00819。单帧仍可见残余斑块。

两个后端各通过六个受影响的原生 1080p 快照生成检查。DX12 快照加载 SDK 620。下表为显示后的 8 位 RGB 单帧平均绝对误差，参考为已登记的 Cycles 8192 SPP。

| 场景或裁区 | DX12 | Vulkan |
| --- | ---: | ---: |
| bounce 绿墙半影 | 2.960 → 2.406 | 2.852 → 2.622 |
| bounce 整图 | 5.326 → 5.401 | 5.393 → 5.381 |
| room | 11.083 → 11.077 | 11.078 → 11.035 |
| soft | 1.421 → 1.423 | 1.420 → 1.421 |
| textured_mesh_light | 1.506 → 1.473 | 1.499 → 1.472 |
| indirect_wall_leak | 7.895 → 7.862 | 7.867 → 7.859 |
| furnace_mesh | 0.597 → 0.597 | 0.597 → 0.597 |

更宽的绿墙裁区均值误差在 Vulkan 由 3.792 到 3.897。半影掩码覆盖的是其中被遮住部分灯面的区域。两种指标都记录，以区分局部半影改善和单帧其他部分的变化。本轮没有计时测试。

## 残余误差与可见性预算

单次可见性查询只能观察到灯面上的一个点。联合提议修复了条件覆盖，无法从一帧的单点观测确定整个发光面的可见比例。可以考虑在同一射线预算下按实际空间和时间滤波调整样本的相关性。Donnelly 等的论文验证了环境光遮蔽、体积步进和色彩抖动，2025 年的后续工作支持一般重要性分布，示例为景深。两篇的结果都需对照 Tileink 的 ReSTIR 与 RELAX 验证半影。对可解析积分的面灯，Heitz 等把未遮挡光照与能量加权的可见性分开估计，也可单独重建阴影信号。后者需要匹配灯形、概率和材质积分，且另有求值与滤波开销。当前两种方案都只作研究依据，未纳入代码或测量。

## 研究与致谢

- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026，*Split Radiance Cascades: Real-Time Global Illumination via Sparse Radiance Probes*。以论文和 Chandra 核对基于 R2 的跨级联序号、每条表面射线的区间沉积、全帧偏移和质量加权。试验的双样本序号和调度是独立实现。 [论文 v2](https://arxiv.org/abs/2607.20384) · [Chandra 追踪](https://github.com/entropylost/chandra/blob/main/src/algorithm/trace.rs) · [Chandra 合并](https://github.com/entropylost/chandra/blob/main/src/algorithm/rc.rs) · [Chandra 查找](https://github.com/entropylost/chandra/blob/main/src/algorithm/splat.rs)
- Jack Tollenaar，*Split Radiance Cascades*，2026 年 12 月查阅。说明稀疏探针随可见射线数量的质量差异，及世界空间累积与响应速度之间的取舍。权重用于隔离试验，没有引入持久探针。 [作者讲解](https://www.jacktollenaar.top/articles/split-rc.html)
- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，*Physically Based Rendering, 4th ed.*。用于核对面光源的两侧余弦和距离项、蒙特卡洛方差以及方向覆盖。 [Area Lights](https://pbr-book.org/4ed/Light_Sources/Area_Lights) · [Monte Carlo Basics](https://pbr-book.org/4ed/Monte_Carlo_Integration/Monte_Carlo_Basics) · [Improving Efficiency](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [Sampling and Integration](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Sampling_and_Integration)
- Benedikt Bitterli 等，2020，*Spatiotemporal Reservoir Resampling for Real-Time Ray Tracing with Dynamic Direct Lighting*。NVIDIA RTX 团队，NRD 4.18.0。用于区分直接光估计、RELAX 辐亮度重建和独立 SIGMA 可见性。 [ReSTIR DI](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [NRD 集成指南](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md)
- Matt Pharr、Greg Humphreys，PBRT 初版第 7.4 节。直接给出了把离散选灯和灯面位置绑定到对应的低差异样本时会产生条件覆盖缺失的例子。Martin Roberts，2017–2018，给出基于广义黄金比例的正根和多维加法递推。将三维序列的步长舍入到 32 位并复用 Tileink 的平移，属于独立实现。 [PBRT 低差异采样](https://pbrt.org/chapters/pbrt_chapter7.pdf#page=53) · [Roberts 的推导](https://math.stackexchange.com/questions/2403221/exceptional-lattices-and-discrepancy) · [2018 原文](https://extremelearning.com.au/unreasonable-effectiveness-of-quasirandom-sequences/)
- Brent Burley，2020，*Practical Hash-based Owen Scrambling*。评估复用当前三维 Sobol 实现。此处选择同已有固定点 R2 一致的加法递推。 [论文](https://jcgt.org/published/0009/04/01/)
- NVIDIA RTX 团队，RTXPT 公开仓库与 NRD 参数头文件，2026 年 12 月查阅。RTXPT 主样例以统一全路径着色与 RR 为对照，Split RC 仍以其原作者参考为准。核对 RELAX 的预滤波、命中距离和亮点抑制的职责。此项修复未改变 NRD 设置。 [RTXPT](https://github.com/NVIDIA-RTX/RTXPT#overview) · [NRD 4.18 参数](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)
- Eric Heitz、Stephen Hill、Morgan McGuire，2018，*Combining Analytic Direct Illumination and Stochastic Shadows*。其能量加权遮挡用于考察面灯直射光的诊断。这里的间接光斑由其它路径提供，未引入比率估计滤波或替换面灯。 [论文](https://research.nvidia.com/publication/2018-05_combining-analytic-direct-illumination-and-stochastic-shadows)
- Zander Majercik、Jean-Philippe Guertin、Derek Nowrouzezahrai、Morgan McGuire，2019，*Dynamic Diffuse Global Illumination with Ray-Traced Irradiance Fields*。核对扩大空间重建范围时的跨面漏光风险。Christoph Sigg、Markus Hadwiger，2005，*Fast Third-Order Texture Filtering*，以及 Michael Unser，1999，*Splines: A Perfect Fit for Signal and Image Processing*。用于二次重建试验的样条背景。 [DDGI](https://jcgt.org/published/0008/02/01/) · [GPU Gems 2](https://developer.nvidia.com/gpugems/gpugems2/part-iii-high-quality-rendering/chapter-20-fast-third-order-texture-filtering) · [样条综述](https://bigwww.epfl.ch/publications/unser9902.pdf)
- Christoph Schied 等，2017，*Spatiotemporal Variance-Guided Filtering*。Alan Wolfe 等，2022，*Spatiotemporal Blue Noise Masks*，另查 2021 年的 NVIDIA 实现说明。用于比较时空重建与低样本随机采样。分别对照了同帧方向覆盖和多维序列。 [SVGF](https://research.nvidia.com/publication/2017-07_spatiotemporal-variance-guided-filtering-real-time-reconstruction-path-traced) · [STBN 论文](https://research.nvidia.com/publication/2022-07_spatiotemporal-blue-noise-masks) · [NVIDIA STBN 说明](https://developer.nvidia.com/blog/rendering-in-real-time-with-spatiotemporal-blue-noise-textures-part-1/)

- William Donnelly、Alan Wolfe、Judith Bütepage、Jon Valdés，2024，*Filter-adapted spatiotemporal sampling for real-time rendering*。评估在既有可见性预算内安排采样频谱与重建滤波的可能性。未使用作者的纹理或代码。 [论文](https://arxiv.org/abs/2310.15364)

- Alan Wolfe、William Donnelly、Henrik Halén，2025，*Importance-Sampled Filter-Adapted Spatiotemporal Sampling*。评估把滤波适配采样推广到离散选灯和连续灯面组成的分布。仅参考论文及公开实现说明。 [论文](https://jcgt.org/published/0014/01/08/paper.pdf) · [EA SEED 示例](https://github.com/electronicarts/importance-sampled-FAST-noise)
- Eric Heitz、Laurent Belcour、Victor Ostromoukhov、David Coeurjolly、Jean-Claude Iehl，2019，*A Low-Discrepancy Sampler that Distributes Monte Carlo Errors as a Blue Noise in Screen Space*。复查 D106 的每像素低差异与跨像素蓝噪误差能否兼容，用于判断剩余斑块的采样方案。 [作者页面](https://belcour.github.io/blog/supp/2019-sampling-bluenoise/index.html)

- NVIDIA RTX 团队，NRD 4.18.0 集成指南、资源描述、着色器输入、预滤波和通用权重。用于复查 RELAX 与 SIGMA 的距离定义及预滤波的范围。NVIDIA RTXDI 团队，FullSample 主线，2026 年 12 月查阅。用直接着色参考核对可见光源距离和全遮挡样本的缺省值。 [集成指南](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [接口](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDDescs.h) · [着色器约定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/NRD.hlsli) · [预滤波](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/RELAX_PrePass.cs.hlsl) · [通用权重](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/Common.hlsli) · [RTXDI FullSample](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Samples/FullSample/Shaders/LightingPasses/ShadingHelpers.hlsli)
- NVIDIA OptiX 团队，*OptiX 9.0 API Reference*，以及 Christoph Kubisch、Pyarelal Knowles、Pascal Gautron、Nia Bickford、Jean-Eudes Marvie，2025，*NVIDIA RTX Mega Geometry Now Available with New Vulkan Samples*。用于区分遮挡求交成本与固定射线预算的估计方差。Intel XeSS 团队，*XeSS-SR Developer Guide 2.0*；AMD GPUOpen，*FSR Ray Regeneration*，2026 年 12 月查阅。用于区分超采样抗锯齿与原始光追信号降噪。 [OptiX API](https://raytracing-docs.nvidia.com/optix9/api/OptiX_API_Reference.pdf#page=105) · [Mega Geometry](https://developer.nvidia.com/blog/nvidia-rtx-mega-geometry-now-available-with-new-vulkan-samples/) · [XeSS-SR](https://www.intel.com/content/www/us/en/developer/articles/technical/xess-sr-developer-guide.html) · [AMD Ray Regeneration](https://gpuopen.com/amd-fsr-rayregeneration/)

署名登记见 [H31](../research-credits.md)。这里的数字来自 Tileink 和本机读回。
