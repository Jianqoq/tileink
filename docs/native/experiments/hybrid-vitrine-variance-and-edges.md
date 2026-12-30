# H52 · 展柜透射的颗粒来源与边缘重建

基线为 `c43cb4ad`。同一 RTX 4090、固定三组展柜场景、1920 × 1080、同一随机种子、光学路径最多六个事件。正式对照沿用现有 REBLUR 与原生 DLAA，读回第 31 帧。参考图为版本库里的 Cycles 8192 SPP 降噪 PNG，同机位、同显示变换。

## 分离光路

在透射进入光学 REBLUR 前对贡献分类。同一帧分批求值，每次只保留一个加法组，方向、路径长度、通量和随机数保持一致。各组相加复原完整线性 RGB。在 Cycles 局部平坦的像素上，用像素与四邻域均值之差衡量高频分量。分组的比例是该分量与总量的二阶交叉项除以总量的平方均值，包含组间相关项。

- 液态玻璃背景墙。相机经玻璃看见墙、墙漫反射、一次折射进入玻璃后直达发光面，占 54.41%。墙漫反射后至少经过一次玻璃反射再命中发光面占 23.06%。
- 液态玻璃白球。相机经玻璃看见白球、球面漫反射、经过一次或几次玻璃界面反射、最后命中发光面，占 85.63%。这里的分组未区分全反射与部分反射。
- 水柜的三颗球。在无明显轮廓的测试块里，漫反射后经历玻璃或水界面反射再命中发光面的类别，占原始透射亮度高频残差的 61%–64%。白球下方选区约占 80%。分组允许反射后再次透射。该测量识别噪声来源，无法单独归因最终图上每一块偏暗。

## 同一条边的清晰度

在 Cycles 红球左侧选择 153 行，并按各行在参考图的轮廓对齐。以线性红减绿测量平均色边从 10% 到 90% 的像素宽度。原始透射读回先做五像素一维均值以降低单帧随机过线，最终图与参考按原像素计算。REBLUR 后关闭 DLAA 的一栏独立渲染。宽度包含邻近轮廓的低对比颜色过渡。

| 场景 | 原始透射 | REBLUR 后 | 正常输出 | Cycles |
| --- | ---: | ---: | ---: | ---: |
| 液态玻璃 | 3 | 2 | 3 | 1 |
| 水 | 4 | 37 | 39 | 2 |
| 毛玻璃 | 16 | 26 | 27 | 16 |

重新运行 DX12（实际载入 Agility SDK 620）与 Vulkan 的三个场景。两个后端的正常输出均测得 3、39、27 像素。中间阶段的逐项剥离使用 Vulkan。

水和毛玻璃的大部分软化在 REBLUR 及其合成阶段已经出现。毛玻璃在参考图里有物理散射宽度，达到清玻璃的边缘锐度会丢掉材料的真实散射。

## 尝试

- 基于实际灯面和玻璃界面的方向提议。利用折射条件把灯面投回采样点。反射分支用虚拟灯面，第二版用一次现有求交校正真实界面和法线。维持原有方向样本数、实际光路求交及能量，按混合提议 PDF 做 MIS。两版都增加液态玻璃噪声。Vulkan 的白球/墙面 RGB 邻域残差分别从 0.458/0.296 增到 0.637/0.329，校正版为 0.561/0.308。估计器缺少对多界面光路的有效引导，未采用。
- 将粗糙透射后首个漫反射接收点的视深提供给现有 REBLUR。试做用透射距离的现有 alpha 通道传输另一份视深，光学反射含空间内容时仍用原引导。水和液态玻璃轮廓有改善，毛玻璃出现球面分带和邻域噪声。毛玻璃整图 RGB MAE 由 2.554 增到 3.093，液态玻璃平坦背景墙的相邻残差由 0.296 增到 0.398。

- 材质解调。根据四个粗糙透射样本所见的漫反射材质，分离均匀环境反射，对剩余透射做对称材质解调与合成。另测关闭新增深度，只留材质解调的版本。毛玻璃轮廓可从 27 缩到 17 像素，但后一版墙面亮度邻域残差从 0.082 增到 1.555。合用深度的版本也升到 1.388。液态玻璃优化整图误差的同时增加平坦墙面颗粒。两版均撤回。

- 固定光线预算的联合分层。四个相机透射样本共享第一漫反射方向的四个象限，在各象限内独立随机配对到不同的子格。每条相机路径的边缘分布保持不变。水柜白球亮度邻域残差从 0.279 降至 0.231，液态玻璃白球 RGB 残差从 0.458 升到 0.492。轮廓未见普遍改善，未采用。

- 合并的材质响应。用每条透射主路径所见的漫反射材质计算总响应，反射与透射保留在同一个信号。直接用四个样本的材料颜色会把有限采样误差带回合成。再试按像素邻域重建材质颜色，毛玻璃红球边缘改为 17 像素，背景墙相邻亮度残差仍从约 0.08 升至 0.17。液态玻璃红球边缘减少 1 像素，白球与平坦墙面的颗粒未下降。水柜仍有 37 像素的低对比过渡，白球球底的偏暗未消除。

## 双后端候选结果

材质引导加像素邻域重建为最后复测的候选。两个后端测得相同的红球边缘宽度。

| 场景 | 边缘宽度，当前 → 候选 | DX12 整图 RGB MAE | Vulkan 整图 RGB MAE |
| --- | ---: | ---: | ---: |
| 液态玻璃 | 3 → 2 | 1.654 → 1.511 | 1.648 → 1.508 |
| 水 | 39 → 37 | 1.856 → 1.840 | 2.014 → 1.798 |
| 毛玻璃 | 27 → 17 | 2.555 → 2.582 | 2.549 → 2.586 |

MAE 以 8 位显示码值计。水柜完整图的误差会受画面上部的孤立亮块影响。球底另按固定区域测量。Vulkan 白球阴影选区相对参考的平均亮度差，从 −6.44 变为 −6.51。液态玻璃白球的 RGB 相邻残差仍约 0.46，Cycles 为 0.25。候选没有解决颗粒和暗斑，毛玻璃墙面颗粒增加，因此撤回。对比 PNG 保存在本地 `artifact/h52`（重建工作树相对路径）。

双后端还生成了 `vitrine_clear_motion` 和 `refraction_water_backdrop_stripe`。与留档图相比，水槽竖条逐像素相同，移动清玻璃的全图平均差为 0.023 和 0.026 个码值。

## 研究与贡献

| 作者及来源 | 用途 |
| --- | --- |
| Johannes Hanika、Marc Droske、Luca Fascione，2015，[Manifold Next Event Estimation](https://onlinelibrary.wiley.com/doi/10.1111/cgf.12681)（[作者 PDF](https://jo.dreggn.org/home/2015_mnee.pdf)） | 研究如何将漫反射接收点与穿过折射表面的灯点相连。未采用迭代链求解器。 |
| Tizian Zeltner、Iliyan Georgiev、Wenzel Jakob，2020，[Specular Manifold Sampling for Rendering High-Frequency Caustics and Glints](https://rgl.epfl.ch/publications/Zeltner2020Specular) | 用于理解多事件镜面路径采到小发光体的难点。试验只用了独立实现的近似方向提议。 |
| Charles de Rousiers、Adrien Bousseau、Kartic Subr、Nicolas Holzschuch、Ravi Ramamoorthi，2012，[Real-Time Rendering of Rough Refraction](https://www-sop.inria.fr/reves/Basilic/2012/DBSHR12/) | 对照粗糙折射的真实角扩散与远场近似的适用范围。展柜内有限灯与接收物距离近，未使用该远环境近似。 |
| Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)。Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，PBRT 第四版 [A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)、[Sampling Multidimensional Functions](https://pbr-book.org/4ed/Sampling_Algorithms/Sampling_Multidimensional_Functions)及[Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler) | 核对混合 PDF、MIS、解析方向锥与独立维度分层。 |
| Wojciech Jarosz、Afnan Enayet、Andrew Kensler、Charlie Kilpatrick、Per Christensen，2019，[Orthogonal Array Sampling for Monte Carlo Rendering](https://research.pixar.com/docs/2019.Others.JEKKC.pdf)。Per Christensen、Andrew Kensler、Charlie Kilpatrick，2018，[Progressive Multi-Jittered Sample Sequences](https://research.pixar.com/docs/2018.Others.CKK.pdf) | 核对联合维度的分层覆盖及相关性。仅独立实现给已有采样配对子格的试验，未移植随机序列。 |
| Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) | 复查反射、折射和微表面角分布，试验保持真实 BSDF 与界面求交。 |
| Thomas Müller、Markus Gross、Jan Novák，2017，[Practical Path Guiding for Efficient Light-Transport Simulation](https://cgl.ethz.ch/publications/papers/paperMue17a.php)。Jiří Vorba 等，2019，[Path Guiding in Production](https://cgg.mff.cuni.cz/~jaroslav/papers/2019-path-guiding-course/2019-vorba-path-guiding-course-notes.pdf) | 比较方向引导覆盖、混合 BSDF 的支撑和复杂焦散。未采用跨帧训练或分布结构。 |
| Alexey Panteleev，NVIDIA，2020，[Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)。NVIDIA RTX 团队，NRD v4.18.0，[README](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) | 对照 PSR 虚拟接收面引导、REBLUR 的归一化距离和材质解调。粗糙透射的实际接收面导引是本轮独立试验，未复制代码。 |
