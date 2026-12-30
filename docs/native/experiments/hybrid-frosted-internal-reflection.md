# H59 · 毛玻璃周边的内部反射

基线为 H58 完成后的本地快照，分支 `codex/hybrid-rebuild` 当时的提交为 `8923f5ef`。RTX 4090，原生 1920 × 1080，硬件求交，六个光学事件，固定相机第 31 帧。沿用既有 Cycles 8192 SPP 加 OIDN 参考。测量时固定同一显示变换与曝光。

## 光路拆分

在现有 `frosted_receiver_edges` 的相机透射一侧记录实际入射面法线、第一反射或出射界面，以及首次看见的非玻璃对象。出射法线与入射面的几何法线平行时记为正向穿出。非平行时记为侧面出射。在第一次出射或接收面前发生内部反射的路径归入内部反射。首次看见背板、其他非玻璃对象、直接看见天空和在界面结束是另一组独立划分。最终命中灯面与显式连灯分别记录。所有读回使用相同光学随机数，只有累加掩码改变。四个终点分量之和与未拆分线性 RGB 的最大通道差为 `4.77e-7`。

用 19 × 19 局部均值残差比较亮度。数字为各分量与总透射残差的协方差除以总残差方差。两组路径划分有交集，不能跨列相加。

| 选区 | 先内部反射 | 未先反射直接侧面出射 | 首次命中背板 | 先内部反射再命中发光面 |
| --- | ---: | ---: | ---: | ---: |
| 左 | 100.0% | 0.0% | 0.4% | 94.9% |
| 右 | 99.9% | 0.0% | 0.3% | 95.4% |
| 下 | 99.9% | 0.0% | 0.1% | 97.9% |
| 上左 | 99.1% | 0.1% | 1.2% | 84.2% |
| 上右 | 99.4% | 0.1% | 0.1% | 88.1% |

旧的相机光路在第一次漫反射前绕过粗糙玻璃内侧的专用 Fresnel 评估和分支概率校正。改变这一处，在相同路径预算内复用已有的玻璃界面 MIS，显式连灯和玻璃内反射命中现在按相同的介质比例与反射提议计算。单改 MIS 时，Vulkan 的最小场景整图 RGB MAE 从 2.110 降到 0.939，原展柜从 2.266 降到 1.294。最小场景底边残差从 1.558 降到 1.259，但左、右边分别升到 0.509 和 0.555。说明光路估计与滤波引导都需要处理。

保留四个相机折射分层样本，记录其在第一内侧界面的反射能量份额。将这份记录用作 REBLUR 的角宽引导。第一次试验按反射比例线性混合两瓣面积，左、右残差下降到 0.284、0.299，白球上缘却增宽 1.28 px。小比例的宽瓣不该支配主像。最终按两个分布的峰值密度求等效面积。设直接透射相对于反射的有效立体角为 `A`，内部反射能量份额为 `q`，等效面积为 `A / (1 − q + qA)`。比例来自真实 Fresnel 和遮蔽后的分支权重。主传输保持窄瓣，有强内部反射支撑的周边恢复反射角宽。只变更滤波的物理输入，沿用 H58 可见面灯的分离与合成。

新增 `frosted_internal_emitter` 检查独立的光路。场景仅有玻璃和一盏偏心面灯，参考由 Blender 5.3.1 和 RTX 4090 烘焙一次，采用 Cycles 8192 SPP 和高质量 OIDN。

## 双后端结果

原生 1080p 的同一组静态快照。灯和白球记录亮度 10%–90% 的过渡宽度，误差为 RGB 平均绝对误差，以 8 位显示码值计。

| 场景与后端 | 灯沿 px | 白球上缘 px | 整图 MAE |
| --- | ---: | ---: | ---: |
| frosted_receiver_edges / DX12 | 13.95 → 13.54 | 18.90 → 19.10 | 2.1101 → 0.9925 |
| frosted_receiver_edges / VULKAN | 13.95 → 13.55 | 18.92 → 19.08 | 2.1097 → 0.9925 |
| frosted_receiver_edges / Cycles | 11.02 | 13.02 | 0 |
| vitrine_frosted / DX12 | 13.13 → 12.93 | 20.74 → 20.98 | 2.2568 → 1.3203 |
| vitrine_frosted / VULKAN | 13.13 → 12.95 | 20.73 → 20.96 | 2.2664 → 1.3220 |
| vitrine_frosted / Cycles | 10.93 | 14.72 | 0 |

周边亮度指标与 H58 补查一致。取当前亮度减 19 × 19 局部均值的标准差。整图色调和真实轮廓也影响该数值，另与同一区域的 Cycles 对比。

| 周边选区 | DX12 H58 → H59 | Vulkan H58 → H59 | Cycles |
| --- | ---: | ---: | ---: |
| frosted_receiver_edges 左 | 0.463 → 0.302 | 0.463 → 0.302 | 0.208 |
| frosted_receiver_edges 右 | 0.490 → 0.328 | 0.491 → 0.329 | 0.209 |
| frosted_receiver_edges 下 | 1.558 → 1.092 | 1.558 → 1.092 | 0.924 |
| frosted_receiver_edges 上左 | 0.470 → 0.388 | 0.471 → 0.389 | 0.356 |
| frosted_receiver_edges 上右 | 0.479 → 0.399 | 0.478 → 0.399 | 0.358 |
| vitrine_frosted 左 | 0.434 → 0.280 | 0.433 → 0.280 | 0.242 |
| vitrine_frosted 右 | 0.493 → 0.304 | 0.493 → 0.305 | 0.236 |
| vitrine_frosted 下 | 1.515 → 1.516 | 1.512 → 1.514 | 3.046 |
| vitrine_frosted 上左 | 0.452 → 0.326 | 0.452 → 0.326 | 0.374 |
| vitrine_frosted 上右 | 0.411 → 0.329 | 0.410 → 0.328 | 0.379 |

液态玻璃沿用 H58 的四角 RGB 四邻域残差选区。水柜和两项邻近场景列出整图 MAE。

| 回归项目 | DX12 H58 → H59 | Vulkan H58 → H59 |
| --- | ---: | ---: |
| 液态玻璃左上残差 | 0.161571 → 0.160050 | 0.161394 → 0.160664 |
| 液态玻璃右上残差 | 0.220972 → 0.216297 | 0.220648 → 0.216592 |
| 液态玻璃左下残差 | 0.122993 → 0.096972 | 0.122687 → 0.097327 |
| 液态玻璃右下残差 | 0.125605 → 0.118941 | 0.125883 → 0.119094 |
| vitrine_liquid_glass 整图 MAE | 1.237189 → 1.239459 | 1.241494 → 1.232235 |
| vitrine_water 整图 MAE | 1.600141 → 1.605455 | 1.603814 → 1.596249 |
| water_receiver_edge 整图 MAE | 0.982795 → 0.980725 | 0.983416 → 0.982610 |
| liquid_glass_emitter 整图 MAE | 0.219452 → 0.220437 | 0.219445 → 0.220414 |

两端均运行七个场景的单线程 release 快照，DX12 实际载入 Agility SDK 620。光学着色器两种求交布局的编译测试通过。以工作树的原生 PNG 检查整图、玻璃周边、白球边缘及水柜阴影。未测连续镜头运动或性能。

## 修复后的残余斑

沿用最终 Vulkan 二进制，固定 `frosted_receiver_edges` 的相机、曝光、31 帧和采样预算，只把随机种子从默认 0 换为 1477、2819。使用原来的周边选区和 19 × 19 局部亮度残差。三组左右残差分别为 0.302–0.310、0.323–0.329，Cycles 为 0.208、0.209。底边为 1.092–1.120，Cycles 为 0.924。左右和底边仍分别有细小或成片的亮暗波动。

对每个像素在三个种子间计算局部残差的样本方差，再在选区内平均并开方。左、右、底的跨种子 RMS 分别为 0.302、0.326、0.429 个 8 位显示码值。斑块图案随种子变动，平缓的边带位置保持一致。参考 PBRT 的蒙特卡洛方差方法和下述 NRD 输入约定。这个实验确认残余中存在采样噪声，但没有对修复后的贡献重新分路。三个种子的输出都保留在实验目录，固定测试图沿用原配置。

## 研究与署名

| 作者及来源 | 用途 |
| --- | --- |
| Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) | 核对粗糙介质的可见微法线采样、内外 Fresnel 和多界面的概率密度。沿用实际网格与 BSDF。 |
| Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)。Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) 与 [A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) | 核对光源和 BSDF 提议的共同路径与两边的分支概率。独立扩展 Tileink 已有的 MIS 分支。 |
| Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[Improving Efficiency](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) 与 [Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler) | 核对按路径维度分层，以及保持边缘抽样数时可探查的方差来源。 |
| Eric Heitz、Johannes Hanika、Eugene d’Eon、Carsten Dachsbacher，2016，[Multiple-Scattering Microfacet BSDFs with the Smith Model](https://jo.dreggn.org/2016_microfacets.pdf) | 用于区分单个材料界面的微表面多次散射和实际玻璃几何内的宏观反射。未替换材料模型。 |
| Christoph Peters，2021，[BRDF Importance Sampling for Polygonal Lights](https://momentsingraphics.de/Siggraph2021.html) | 核对面灯方位采样与高光的重要性权重。未移植 LTC 或多边形采样算法。 |
| NVIDIA RTX 团队，[NRD v4.18.0 输入约定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#noisy-inputs) | 核对表观粗糙度与反射采样瓣的对应，保留既有 REBLUR 设置。 |
