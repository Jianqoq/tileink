# H60 · 毛玻璃多次内反射的残余斑

结论：收益有限，已撤回内侧方向分层并恢复 H59 快照。以下保留光路诊断、候选结果和对照供复查。

基于 H59 本地工作树，重建分支提交 `8923f5ef`。沿用 RTX 4090、原生 1920 × 1080、硬件求交、固定相机第 31 帧、原曝光和现有 Cycles 8192 SPP + OIDN 参考。分解使用 Vulkan 线性读回，画质验收按后端分别运行。

## 修复后的路径分类

用同一帧、像素和种子，把相机透射的累加项拆为命中发光面、显式直射光、光源侧密度、深度上限处的方向采样和其他项。分量相加与原始透射的最大通道差为 `4.77e-7`，RMS 为 `5.49e-9`。对线性亮度减去 19 × 19 局部均值，以各分量与总残差的协方差占总残差二阶矩的比例估计贡献。它反映该帧空间波动，和显示图的跨种子 RMS 是不同测量。

| 选区 | ≥2 次内部反射后命中灯 | 1 次内部反射后命中灯 | 显式直射光 | 深度上限处的方向采样 |
| --- | ---: | ---: | ---: | ---: |
| 左 | 64.5% | 0.0% | 20.2% | 14.7% |
| 右 | 61.8% | 0.1% | 21.9% | 15.6% |
| 底 | 74.9% | 0.0% | 21.8% | 2.9% |
| 左上 | 26.0% | 0.5% | 32.9% | 39.6% |
| 右上 | 37.0% | 4.7% | 26.9% | 30.1% |

左右和底边直接侧出射均约 0.0%，首次命中暗背板为 0.3%、0.1%、0.0%，光源侧密度为 0.3%、0.3%、0.1%。侧面出射和接收面是交叉分类。保留真实的内部反射，因为命中灯面的波动会随种子变化，而这条光路也贡献了实际照明。

原先每个光学维度都用同一对 R2 斜率，维度仅有固定的随机平移。固定像素的两个跨帧光学事件在取模前共享相同增量。多次粗糙界面的联合方向不能只由各自二维分布的均匀性保证。先用现有四条相机透射光路，在每次内部粗糙界面独立重排其 2 × 2 方向分层。第二项试验同时独立抖动内部微法线样本，并对反射/透射分支独立做一维分层。两种试验都使用已有的可见微法线映射、实际网格、Fresnel、MIS 密度及样本预算。相同的物理条件决定适用范围。

## 固定种子的分层试验

比较 Vulkan 默认种子的显示图。在 Cycles 参考中，取 19 × 19 局部亮度残差绝对值小于 0.5 的周边像素，避开参考中的高对比轮廓。以和 Cycles 的高频亮度残差 RMS 检查暗边和底边，另检查整图 RGB MAE。码值范围 0–255。

| 试验 | 左 | 右 | 底 | 最小场景 MAE | 原展柜 MAE |
| --- | ---: | ---: | ---: | ---: | ---: |
| H59 | 0.365 | 0.384 | 0.434 | 0.9925 | 1.3220 |
| 只重排内侧 2 × 2 方向 | 0.358 | 0.371 | 0.420 | 0.9909 | 1.3219 |
| 方向分层加独立抖动及分支分层 | 0.372 | 0.388 | 0.426 | 0.9817 | 1.3134 |
| 再分层灯选择及明确的面灯点位 | 0.368 | 0.384 | 0.431 | 0.9829 | 1.3188 |
| 内侧方向分层，并改用 MIS balance heuristic | 0.357 | 0.366 | 0.417 | 0.9892 | 1.3285 |

连续命中灯面的多次反射只在左右各约 10.5% 和 10.7%、底边约 5.2% 的像素非零。其 99.9 百分位的线性亮度分别为 1.162、1.167、1.181。显式直射项对应为 0.524、0.544、0.577。跨种子收益另行测量。

按命中光路的两侧 PDF 再分。没有前一顶点 BSDF PDF，或无法查到灯 PDF 的分量，在三个目标选区均为零。MIS 权重大于 0.75 的有效 BSDF 命中分别占 55.54%、54.45% 和 67.12% 的总高频残差。其余有效命中占 8.96%、7.35% 和 7.80%。四组之和与原多次反射输出的高频 RMS 差为 `1.29e-10`。这说明当前问题主要出现在真正落在面灯范围内的稀有方向，现有的显式连灯有对应提议。现有可见性和 MIS 共同定义了两种提议的支持范围。

## 跨种子检查

Vulkan 使用 0、1477、2819 三个独立种子和同一相机帧。先在每个像素计算三个种子的 19 × 19 局部残差方差，再按选区平均并开方。单位为 8 位显示码值。

| 试验 | 左 | 右 | 底 | 左上 | 右上 |
| --- | ---: | ---: | ---: | ---: | ---: |
| H59 | 0.3018 | 0.3259 | 0.4292 | 0.2823 | 0.2865 |
| 只重排内侧方向 | 0.3021 | 0.3149 | 0.4229 | 0.2751 | 0.2907 |
| 另加独立抖动和分支分层 | 0.3054 | 0.3228 | 0.4404 | 0.2899 | 0.2903 |
| 只在已有一次粗糙内部反射后分层 | 0.3027 | 0.3204 | 0.4369 | 0.2857 | 0.2815 |

固定种子下加入灯光分层没有在目标选区带来一致收益。暂未复测其余种子。蓝噪声文献用于区分空间相关噪声和单条高维光路的罕见命中，现有混合光追没有沿用全路径的蓝噪声绑定。本次未移植蓝噪声。

## 候选实现

完成双后端验证的候选使用内侧微法线的 2 × 2 分层。利用已有的四条宽瓣透射路径，每个粗糙出射事件共享一个随机的四格置换，各路径仍用现有 R2 产生格内点。导引条件沿用原来的闭合介质宽瓣入口和第一次漫反射之前的范围。材料、样本数、分支概率、MIS 与 REBLUR 维持原配置。分层只改变估计的点集，保留原 PDF 支持的所有真实反射。额外独立抖动及分支分层在底边回退，连灯分层未带来一致收益，balance heuristic 在原展柜增加整图误差。另测只在上一步为粗糙反射时分层，默认种子下原展柜 MAE 为 1.3154、最小场景 0.9857，但最小场景左、右默认种子的残差上升，且三种子底边波动升至 0.4369。其他试验均已撤除。

## 双后端验收

每个后端执行单线程 release 快照，包含最小毛玻璃、原展柜、偏心灯、液态玻璃、水柜及各自接收面近邻。DX12 载入 Agility SDK 620。两个求交布局的光学编译测试、格式检查、差异空白检查通过。Release Clippy 仍有工作树原有警告。核对了 14 张 1920 × 1080 候选快照。候选输出保留在实验目录，测试快照已恢复到 H59，参考图沿用已有文件。

| 场景 | DX12 整图 RGB MAE | Vulkan 整图 RGB MAE |
| --- | ---: | ---: |
| frosted_receiver_edges | 0.9925 → 0.9911 | 0.9925 → 0.9909 |
| vitrine_frosted | 1.3203 → 1.3212 | 1.3220 → 1.3253 |
| frosted_internal_emitter | 0.4601 → 0.4642 | 0.4600 → 0.4639 |
| vitrine_liquid_glass | 1.2395 → 1.2385 | 1.2322 → 1.2321 |
| vitrine_water | 1.6055 → 1.6054 | 1.5962 → 1.6003 |
| water_receiver_edge | 0.9807 → 0.9811 | 0.9826 → 0.9844 |
| liquid_glass_emitter | 0.2204 → 0.2204 | 0.2204 → 0.2204 |

| 灯沿和白球 10%–90% 的过渡宽度 | DX12 px | Vulkan px | Cycles px |
| --- | ---: | ---: | ---: |
| 最小场景灯沿 | 13.54 → 13.53 | 13.55 → 13.54 | 11.02 |
| 最小场景白球上缘 | 19.10 → 19.19 | 19.08 → 19.16 | 13.02 |
| 原展柜灯沿 | 12.93 → 12.94 | 12.95 → 12.95 | 10.93 |
| 原展柜白球上缘 | 20.98 → 21.05 | 20.96 → 21.04 | 14.72 |

原展柜左上在 Vulkan 默认种子的局部 RGB MAE 由 1.812 升至 2.144，平均亮度由 75.323 变为 74.973。换种子 1477 时局部 MAE 为 2.220 → 2.278，整图 MAE 为 1.3340 → 1.3325。局部变暗幅度随种子而变，两个种子的左上误差都有所增加。液态玻璃四角中右上、左下的局部残差下降，另外两角上升 0.0008–0.0025 个码值。水柜整图改动的绝对通道差均值分别为 0.0361、0.0383，两端 99 百分位都是 1。检查了水柜轮廓和阴影与液态玻璃四角的原生裁切。最小场景波动仍高于 Cycles，尤其是左边和底边。没有运行帧时或镜头运动测试。

输出在本工作树的 `artifact/h60`（整图与四周对照）和 `artifact/h49/h60-final`（原始尺寸快照）。各选区使用早先 H59 固定的区域，亮度和误差均用原曝光的图。

## 研究与署名

| 作者及来源 | 用途 |
| --- | --- |
| Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) | 核对可见微法线、Fresnel 与连续粗糙介质边界的物理采样空间。 |
| Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，PBRT 第四版 [Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler) 与 [A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) | 参考随机重排低维分层与按共同定义域计算 MIS。独立调整 Tileink 的样本映射。 |
| Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，PBRT 第四版 [Sobol Samplers](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Sobol_Samplers) 与 [Halton Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Halton_Sampler) | 核对联合高维序列和重复低维样本的区别。用于判断是否改用更高维序列。 |
| Wojciech Jarosz、Afnan Enayet、Andrew Kensler、Charlie Kilpatrick、Per Christensen，2019，[Orthogonal array sampling for Monte Carlo rendering](https://cs.dartmouth.edu/~wjarosz/publications/jarosz19orthogonal.html) | 核对不同子空间分层的限制。本试验只承诺维度内的分层。 |
| Christoph Peters，2021，[BRDF Importance Sampling for Polygonal Lights](https://momentsingraphics.de/Siggraph2021.html) | 核对给定界面位置和视向后的面灯条件分布。未复用其代码。 |
| Ivo Kondapaneni、Petr Vévoda、Pascal Grittmann、Tomáš Skřivan、Philipp Slusallek、Jaroslav Křivánek，2019，[Optimal Multiple Importance Sampling](https://cgg.mff.cuni.cz/~ivo/papers/2019-optmis/) | 核对光源提议与 BSDF 提议的方差关系，沿用现有非负 MIS 权重。 |
| Larry Aupperle、Pat Hanrahan，1993，[Importance and Discrete Three Point Transport](https://graphics.stanford.edu/papers/importance/) | 复核光泽路径的入射和出射方向耦合。未移植其传输算法。 |
| Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)，Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[Improving Efficiency](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) | 比较既有幂权重和 balance heuristic。两侧使用同一立体角密度和分支概率。 |
| Alan Wolfe、Nathan Morrical、Tomas Akenine-Möller、Ravi Ramamoorthi，2022，[Spatiotemporal Blue Noise Masks](https://research.nvidia.com/publication/2022-07_spatiotemporal-blue-noise-masks) 及 2021，[Scalar Spatiotemporal Blue Noise Masks](https://research.nvidia.com/publication/2021-12_scalar-spatiotemporal-blue-noise-masks) | 核对时空误差频谱与高维光路积分的区别。本次保持既有纹理和管线布局。 |
| Eric Heitz、Laurent Belcour、Victor Ostromoukhov、David Coeurjolly、Jean-Claude Iehl，2019，[A Low-Discrepancy Sampler that Distributes Monte Carlo Errors as a Blue Noise in Screen Space](https://perso.liris.cnrs.fr/david.coeurjolly/publication/heitz-19/heitz-19.pdf) 与 Eric Heitz、Laurent Belcour，2019，[Distributing Monte Carlo Errors as a Blue Noise in Screen Space by Permuting Pixel Seeds Between Frames](https://doi.org/10.1111/cgf.13778) | 核对低维连续积分与长光路对噪声分布的限制。本次未移植像素种子重排。 |
