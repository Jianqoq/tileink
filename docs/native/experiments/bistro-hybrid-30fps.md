# Bistro 次级光路的采样与调度

2026-12-30，基线为重建分支 `20686833e`。此实验接续[次级着色优化](bistro-hybrid-secondary-cost.md)，以原生 1080p、DX12 与 Vulkan 都达到 30 GPU FPS 为目标。绝对上限相当于 33.33 ms 平均 GPU 帧时。

## 条件

RTX 4090，NVIDIA 621.47，Windows，Bistro Outside 固定相机，时间 0，固定曝光，7,386,522 个三角形和 191,446 个 OMM 三角形。原生 1920 × 1080。硬件求交，REBLUR 漫射及镜面，DLAA。四级级联，32 个基准方向，0.03125 间距，四层透射和六次光学事件。DX12 实际加载 Agility 620。常规混合入口使用 DXC 1.8.2502。阶段快筛各预热 24 帧及计时 10 帧，使用 GPU 时间戳。对照中上一轮的分段版本是同提交的 30+12 帧回放，两批结果只能用于评估量级。正式帧率需关闭逐派发标记。

历史 [Bistro 工作分配](bistro-hybrid-lanes.md) 和 [次级着色](bistro-hybrid-transport.md) 的百帧版本使用较短的普通光学后缀、稀疏队列和不同的重建。当前全分辨率探针和反射在普通粗糙表面继续积分。照搬历史的硬截断会直接少算光路。

## 快筛

| DX12 候选 | 总帧时 ms | 探针 ms | 反射 ms | 透射续追 ms | 说明 |
| --- | ---: | ---: | ---: | ---: | --- |
| 上轮对照 | 91.318 | 34.487 | 36.672 | 8.192 | 30+12 帧分段，不用于推算同批 P95 |
| 探针后缀轮盘 | 75.190 | 19.505 | 34.779 | 8.752 | 只对粗糙不透明漫反射接收点上的低贡献续追使用存活概率 |
| REBLUR 粗糙反射四像素选择和有效邻居复用 | 94.459 | 38.364 | 34.874 | 9.002 | 现有粗糙度密度原先只用于 Spatial；单独尝试无明确整帧收益 |
| 两段后缀轮盘及反射采样 | 59.242 | 18.394 | 21.437 | 7.212 | 轮盘下限 1/4；完整反射和清玻璃不因低通量规则裁掉 |
| 先接受原生不透明阴影命中，歧义走原查询 | 62.243 | 20.229 | 21.881 | 7.765 | 使用原起点和 T 范围，不移动遮挡边界；无明确收益 |
| 关闭屏幕反射求交的诊断 | 59.434 | 21.003 | 18.855 | 8.065 | 与上一行相比改变屏幕追踪设置，单独记录，未采用 |
| 压紧探针和反射工作列表 | 57.872 | 4.030 + 12.865 | 20.050 | 8.510 | 包含分类，探针重放且缓存首交；收益有限 |
| 向量介质栈与重排粗糙/探针队列 | 60.121 | 19.847 | 19.906 | 8.778 | 位置和方向不改，额外试用有足够角样本的邻域；无明确收益 |
| 维护天空方向、辐射和 PDF 的一次候选池 | 55.763 | 17.914 | 18.903 | 7.189 | 同随机数和混合权重，约 2 MiB 候选池增量 |
| 分离首段照明并只调度续追 | 53.315 | 4.959 + 10.386 | 3.378 + 14.113 | 7.610 | 探针保留首段浮点结果，反射可重放首交；列表与额外派发成本记入整帧 |
| 轮盘下限 1/8 | 57.943 | 17.823 | 19.218 | 8.793 | 帧时无明显收益，存活样本的权重增加 |
| 同 8×4 屏幕块使用一次续追随机数 | 59.500 | 18.655 | 20.519 | 8.041 | 相同边际选择概率，未提高帧率，增加邻像素相关性 |
| 按级联单元的 R2 票号抽一半 | 56.546 | 15.558 | 20.475 | 8.554 | 基本格内有足够角向支持才抽样；合并 numerator 和 count 以概率倒数积累 |

轮盘改变同帧方差。次级粗糙不透明表面的当前直接光和可见发光保留，以近似反射通量估算后缀的存活率。BSDF 端存活后的权重除以概率，并且 BSDF 与选灯的 MIS 使用相同存活概率。此试验没有新增完整路径或每灯额外遮挡查询。列表缓存仅重用已命中的场景记录。阴影尝试可能重跑候选，其额外遮挡查询未单独计数。

## 研究与署名

- Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)；Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e · A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) 与 [Path Tracer Implementation](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation)。用于轮盘概率、MIS 和按方向估计粗糙波瓣。
- Samuli Laine、Tero Karras、Timo Aila，2013，[Megakernels Considered Harmful](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)；Jan Novák、Vlastimil Havran、Carsten Dachsbacher，2010，[Path Regeneration for Interactive Path Tracing](https://jannovak.info/publications/PathRegPT/PathRegPT.pdf)。用于判断首段后缀分离、紧凑工作列表和重放的成本。
- AMD GPUOpen 团队，[FidelityFX SSSR 1.5](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/) 和 [FidelityFX Denoiser](https://gpuopen.com/fidelityfx-denoiser/)；NVIDIA，[NRD](https://github.com/NVIDIA-RTX/NRD#tracing-and-denoising-resolutions)。用于粗糙四像素抽样、确保有完整的来源记录以及在 REBLUR 输入保留实际命中距离。
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026 v2，[Split Radiance Cascades](https://arxiv.org/abs/2607.20384)；Jack Tollenaar，[Split Radiance Cascades](https://www.jacktollenaar.top/articles/split-rc.html)；Daniel G. Horvitz、Donovan J. Thompson，1952，[A Generalization of Sampling Without Replacement from a Finite Universe](https://doi.org/10.1080/01621459.1952.10483446)。用于检查探针起点、角向支持、概率倒数权重。稀疏样本的原始累加量和角向归一化后的画质分开评估。
- NVIDIA Alex Dunn、Juha Sjoholm 等，[RTX 光追指南](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)；Microsoft DirectX 团队，[DXR Functional Spec v1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery)；Khronos Vulkan 工作组，[Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)；Dirk Gerrit van Antwerpen，2023，[Solving Self-Intersection Artifacts](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/)。用于原生不透明标记、自交验证和必要的回退。
- NVIDIA RTXPT 团队，[Step 3 · Ray-traced reflections](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-3.md) 与 [Step 4 · Stochastic direct lighting](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-4.md)。用于区分首段 GGX 与后续事件、显式选灯与遮挡。候选均为 Tileink 原有路径上的独立实现。

## 双后端队列快筛

| 候选 | DX12 ms | Vulkan ms | 决定 |
| --- | ---: | ---: | --- |
| 紧凑反射与透射，级联高支持单元抽样 | 46.568 | 未测 | 加入独立 NEE 轮盘后，Bistro 店面和地面有新亮斑，未接入 |
| DX12 SM 6.9 + SER 调度提示 | 79.747 | 不适用 | 整帧较慢，没做无提示的同编译器对照，不能单独归因给 SER |
| 单事件诊断 | 23.440 | 未测 | 从六事件改为一事件，只用于确认深层续追的成本 |
| 分开空气续追和闭合介质重放 | 39.942 | 39.708 | 快筛约 25 FPS，保留已有介质和可见性逻辑 |
| 用实际采到的 BSDF 吞吐抽样后缀 | 46.643 | 40.430 | 比空气续追快筛慢 |
| 薄片也走空气续追，同时专用未启用主光的照明分支 | 43.101 | 38.545 | Vulkan 略快，DX12 退步 |
| 缓存首次玻璃命中及此前的全部续追状态 | 45.165 | 39.159 | 保存、读取和寄存器开销盖过减少的重放 |
| 薄片透射单独派发 | 42.977 | 41.031 | 薄片和其他透射合计接近原本透射成本，未获明确收益 |
| 同帧天空 CDF 单元缓存、先检查 SSR 深度、复用离开三角形平面 | 41.634 | 40.147 | 整帧收益不明显。未单独归因给任一变换 |
| 薄片与闭合介质单层/多层分开，主表面使用天空池 | 编译失败 | 编译失败 | 只在光学着色器定义的符号被用于探针表达式，后续将判定移至预处理 |

关闭逐派发时戳，60 帧预热后记录 120 帧。空气续追候选保留六次光学事件、四层透射、原生 1080p、同机位和同曝光。DX12 对照 10.86 FPS、101.81 ms P95、5.714 GiB，候选 24.27 FPS、45.88 ms、5.726 GiB。Vulkan 对照 11.95 FPS、94.07 ms、6.625 GiB，候选 25.72 FPS、41.88 ms、6.821 GiB。同显示变换的 Cycles 对比，单张截图的 RGB MAE（0–255）DX12 从 21.672 到 23.217，Vulkan 从 21.431 到 23.324。镜区对应为 43.791 到 45.854 与 42.948 到 44.817。逐帧样本分配会改变截图，不能从单张差异断言时域表现。

### 续追、屏幕求交和复用所参考的工作

- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e · Mapping Path Tracing to the GPU](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Mapping_Path_Tracing_to_the_GPU) 和 [Thin Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF)。前者用于比较阶段拆分和寄存器活跃状态，后者用于判断经过薄片时是否能继续使用外部介质。
- Louis Bavoil，NVIDIA，2025，[Path Tracing Optimization in Indiana Jones](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)。Microsoft，[DXR Functional Spec v1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#maybereorderthread-with-coherence-hint)。用于活跃状态和重排提示的候选。Khronos Vulkan Samples 团队，[Specialization Constants](https://docs.vulkan.org/samples/latest/samples/performance/specialization_constants/README.html)，用于根据实际灯表省去空分支。
- Morgan McGuire、Michael Mara，2014，[Efficient GPU Screen-Space Ray Tracing](https://jcgt.org/published/0003/04/04/)。AMD GPUOpen，[FidelityFX SSSR 1.5](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/)。用于维持透视 DDA 的连续像素顺序和验证层次区间剔除。现有 Tileink 中反向深度剔除的层级不能直接提供光学求交要求的线性区间。
- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz，2020，[Spatiotemporal Reservoir Resampling for Real-Time Ray Tracing with Dynamic Direct Lighting](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)。NVIDIA RTXDI 团队，[Integration · Pre-sample local lights and environment map](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md#5-pre-sample-local-lights-and-environment-map-optional)。用于比较同帧候选和历史样本的分布、目标概率与重用。只缓存本帧已有的精确天空单元可以保留随机数。
- James Arvo，1995，[Stratified Sampling of Spherical Triangles](https://www.cs.cornell.edu/courses/cs667/2005sp/readings/ArvoThesis.pdf#page=143)。Pharr、Jakob、Humphreys，2023，[PBRT 4e · Triangle Meshes](https://pbr-book.org/4ed/Shapes/Triangle_Meshes) 和 [Spheres](https://pbr-book.org/4ed/Shapes/Spheres)。用于验证三角形和球形光源的方向支持范围，完全位于不透光接收面背向时，本次抽样的贡献为零。

各实现均在 Tileink 原有路径上独立编写。未引入第三方代码。
## 独立保留项

次级天空候选池保留原有灯光分布、随机数和 UV。以本帧环境纹理预先求出入射方向、PDF 和辐射，写入原候选池的两块附加区域。命中非天空候选和无有效全景分布时，仍按原方法计算。屏幕空间反射求交提前执行同一个线性深度裁定，随后仍在原顺序检查平面和实际三角形。两项均维持六次光学事件、四层透射及原始几何。

固定机位使用同一个离屏重播输入，关闭逐派发时戳，60 帧预热后记录 120 帧。显存为进程本地峰值，画质是单张固定曝光 PNG 和 Cycles 参考的 RGB 平均绝对误差，单位为 0–255 色阶。P95 按 120 帧的 114 位取值。

| 后端 | GPU FPS | GPU P95 ms | 本地显存 GiB | 相对 Cycles RGB MAE |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 10.86 → 11.27 | 101.81 → 98.15 | 5.714 → 5.716 | 21.67 → 21.44 |
| Vulkan | 11.95 → 12.50 | 94.07 → 88.18 | 6.625 → 6.632 | 21.43 → 21.56 |

对照与保留项的逐像素 RGB MAE 在 DX12、Vulkan 分别为 4.215、3.965。对照重复也会出现由探针分配顺序造成的像素差异。该对比支持固定机位画质接近。它不检测移动相机时的收敛或基于序列的误差。

### 补充快筛

| 候选 | DX12 ms | Vulkan ms | 决定 |
| --- | ---: | ---: | --- |
| 修正编译条件后分开薄片、闭合单层及多层，主表面也使用候选池 | 42.866 | 39.010 | 透射子段合计开销上升，初始选灯阶段减少约 1.25 ms，组合未接入 |
| 二次灯光方向支持裁剪、4×4 SSR 深度区间，叠加精确天空单元复用 | 41.025 | 39.286 | 组合未超过空气续追候选。区间剔除另外以 CPU Float32 随机检验 30 万组，无已知假排除 |
| 单深度介质反射，主表面候选池和邻域目标复用 | 40.381 | 38.571 | 闭合反射路径出现潜在嵌套时完整重放，使用原六个事件。同帧邻域目标会改变方差，整帧收益不足，未接入 |
| 高支持单元按 8 取 1 并重建连续 R2 前缀 | 41.426 | 39.598 | 只对每方向预计有充足样本的单元抽样，仍未取得整帧收益，未接入 |

### 回归验证

DX12、Vulkan 的 release Clippy、ReSTIR 时域采样编译和镜面候选池资源表检查通过。Clippy 仍有仓库已有警告。DX12 实际加载 Agility 620，常规 shader 使用 DXC 1.8.2502.8。

同一 Rust 快照测试在两端分别重跑液态玻璃、运动遮挡镜面、HDR 小光源和大气地平线，比较前版及对应 Cycles 8192 SPP 参考。八张结果均为原生 1080p。液态玻璃及运动镜面的前后 RGB MAE 分别约 0.021–0.023 与 0.029–0.031 色阶，地平线为 0.160–0.176。HDR 小光源场景为 0.270–0.275，新截图对 Cycles 的误差约增加 0.14 色阶。检查灯边、球轮廓、镜面细条及天空没有发现新的可见缺陷。
