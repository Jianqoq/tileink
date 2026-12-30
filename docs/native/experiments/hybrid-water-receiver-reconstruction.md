# H53 · 水柜透射轮廓和球底缺光

基线为 `c43cb4ad`。同机位使用 RTX 4090、原生 1920 × 1080、REBLUR 和 DLAA。混合光追读第 31 帧，光学事件上限为 6。已有 Cycles 图沿用原文件。`water_receiver_edge` 将场景缩成一个水盒、球、底板、背景和一个面灯，使用 Blender 5.3.1、OptiX、8192 SPP 和 OIDN 高质量配置生成一次参考。

## 拆开 REBLUR 输入

对比三次完整帧序列。常规输入包含反射和透射，两个对照分别屏蔽送给 REBLUR 的反射或透射 RGB。场景求交、随机数、归一化引导、着色器配置和合成位置保持一致。单独取出两条信号再加回，用来检验混合本身是否造成颜色串扰。

- 反射层在测量行上没有红球轮廓。球底附近的原始反射线性 Y 约 0.00109。
- 按 H52 的长距离红绿边缘指标，原始透射约 4 像素，混合结果约 38，单独过滤的透射也是 38，两路分别过滤再相加仍是 38。DLAA 后约 39。
- 长距离指标的远端取色区域接近轮廓内侧 60 像素，其中包括球面照明渐变以及较低对比的过渡。在轮廓两侧各 8–14 像素测定局部的两侧亮度，水柜原始透射宽 1 像素，基线输出宽 6 像素。单球测试的原始透射为 3 像素，基线输出为 8 像素，Cycles 为 2 像素。

旧光学重建给折射信号提供水面前表面的深度、法线、运动和混合命中距离。两个相邻像素的水面引导一致时，它们通过水看到的球和背景仍可能完全不同。分流 RGB 无法修正引导与信号的几何归属。

## 轮廓重建

沿用已有 PSR 平面和运动重投影，记录低粗糙度闭合介质到第一个漫反射接收点的平面链。利用 Snell 角微分和实际光线段长度估算接收面上的侧向散布，落在一个像素足迹内时，使用接收面的虚拟视深、法线和运动。多条现有样本的能量仍全部相加，选择最靠近几何折射方向的有效样本作为引导。散布无法用单一接收面表示时走原光学重建。薄片、色散、弯曲界面、嵌套介质与历史失配沿用已有约束。

第一版选取最近的视深，使单球底部的重建出现分块。第二版以几何折射方向选择代表样本，禁止用第二个漫反射接收点替代第一个，并保留现有 NRD 材质隔离开关语义。这个分支从现有物理样本提取几何。它没有添加光照样本或改变菲涅尔权重。

## 球底暗斑

在原水柜 `x=900..1026, y=794..836` 测量线性 Y。混合光追原始反射加透射为 0.03121，REBLUR 和 DLAA 后为 0.03248，Cycles 为 0.04060。独立 Tileink Reference 区域 1024 SPP 为 0.04068。单球测试 `y=808..834` 的原始和最终输出分别为 0.01623 和 0.01742，Cycles 为 0.02188，Tileink Reference 为 0.02202。可见差距产生在混合光学估计阶段。诊断临时把光学事件调到 10，原水柜透射从 0.03013 变成 0.03067。

原水柜的区域分解中，第一漫反射后经至少一次水界面反射而最终命中面灯为 0.01872，未反射而经一次界面透射到灯为 0.00204，天空汇总为 0.00510，第二漫反射相关回程为 0.00426。第一漫反射着色点的直接连灯为零。封闭水箱的折射改变连接方向，直线可见性不能替代正确光路。

独立路径参考按命中发光面、显式连灯和其它贡献分别累计。球底区域中，命中发光面的 Y 为 0.03269，显式连灯为 0.00039，剩余主要是天空的 0.00768。混合光追光路中，面灯命中和其近似二次回程贡献合计约 0.0250，天空约 0.00510。参考中透射界面的显式连灯只有 0.000036，远小于缺失的约 0.0094。因此单独补写粗糙 BTDF 的直接灯采样不足以解释这次缺光，也不能从这种对照推导出某个特定挡片应忽略。

混合光追另有两次漫反射的硬截断，比光学事件总预算先触发。保持总预算为 6 和首个漫反射处原来的分层，只去掉额外截断，原水柜的原始 Y 从 0.03121 升到 0.03871，追回相对 Cycles 缺口约 80%。单球从 0.01623 到 0.02049，追回约 76%。这确认了被截断的多次漫反射回程是球底缺光的主因。只禁用连续光源的 NEE 和对应 MIS 权重时为 0.03107。只在更多介质边界用有补偿的菲涅耳分支选择时为 0.03121。两项对照均不采用。

## 研究与贡献

| 来源 | 本轮用途 |
| --- | --- |
| NVIDIA RTX 团队，[NRD v4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) 与 NVIDIA nvpro-samples 团队，[vk_denoise_nrd](https://github.com/nvpro-samples/vk_denoise_nrd/blob/main/README.md) | 核对引导量、PSR 后第一段命中距离、材质解调以及稳定信号在降噪后的合成。使用现有 NRD 库。 |
| Alexey Panteleev，NVIDIA，2020，[Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) | 参考虚拟接收面和分开的反射、折射。文章讨论粗糙界面缺少稳定引导，Tileink 的足迹判定独立实现。 |
| Henning Zimmer、Fabrice Rousselle、Wenzel Jakob、Oliver Wang、David Adler、Wojciech Jarosz、Olga Sorkine-Hornung、Alexander Sorkine-Hornung，2015，[Path-space Motion Estimation and Decomposition for Robust Animation Filtering](https://studios.disneyresearch.com/2015/07/24/path-space-motion-estimation-and-decomposition-for-robust-animation-filtering/) | 使用互斥光路的思路设计反射和透射对照。未移植论文的分解树或时域滤波。 |
| Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) | 复查粗糙透射的半向量和从法线域到立体角的 Jacobian。 |
| Johannes Hanika、Marc Droske、Luca Fascione，2015，[Manifold Next Event Estimation](https://onlinelibrary.wiley.com/doi/10.1111/cgf.12681)。Tizian Zeltner、Iliyan Georgiev、Wenzel Jakob，2020，[Specular Manifold Sampling](https://rgl.epfl.ch/publications/Zeltner2020Specular) | 界定真实折射连灯和镜面链的难点。没有加入跨多界面的流形求解器。 |
| Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[A Better Path Tracer](https://www.pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) | 核对 BSDF 采样和直接连灯需使用一致的光路支持与 PDF。 |
| Blender 和 Cycles 团队，[Cycles 表面着色](https://github.com/blender/blender/blob/v5.0.1/intern/cycles/kernel/integrator/shade_surface.h) 与 [Shadow Caustics 文档](https://docs.blender.org/manual/en/4.4/render/cycles/object_settings/object_data.html) | 参考折射焦散的支持范围。回归 PNG 仍用现有 Blender 5.3.1 烘焙脚本，未开启额外的 MNEE 标记。 |
| Holger Dammertz、Daniel Sewtz、Johannes Hanika、Hendrik P. A. Lensch，2010，[Edge-Avoiding À-Trous Wavelet Transform for fast Global Illumination Filtering](https://diglib.cgv.tugraz.at/items/89ef8071-636b-407c-b56c-2e2ab391bf0a)。Christoph Schied 等，2017，[Spatiotemporal Variance-Guided Filtering](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) | 参考几何和亮度引导的边缘停止条件。接收面的一次 3 × 3 重建为独立实现，无小波迭代、额外历史或新增 REBLUR 调用。 |

## 球底的细颗粒

接收面引导在恢复轮廓的同时保留了旧引导被抹平的透射采样波动。只换引导，Vulkan 球底附近的亮度四邻域平均绝对残差从 0.310 升至 1.022 个 8 位显示码值。恢复被截断的回程后为 1.417。一次试验让重投影跟随几何足迹中心而非匹配的传输样本，原水柜和单球的残差均上升，未采用。

对虚拟接收面做单次局部重建。只纳入投影到同一接收平面且法线方向相近的有效粗糙折射样本，对几何距离和光强落差衰减权重。邻域仅覆盖 3 × 3，仍使用同一份 REBLUR 输出。明确分开球与背景以保留几何轮廓。无法用接收面足迹表示的广角透射仍沿用原引导。

Vulkan 上，加入这一步后，水柜球底残差 1.417 → 0.642，单球 0.595 → 0.285，Cycles 分别是 0.448 和 0.260。局部轮廓宽仍分别为 1 和 2 像素。最新水柜比旧版的球底噪声更清楚，因为旧版把一部分轮廓和亮度变化一起滤掉。偏暗和颗粒度分别评估。

## 双后端回归

局部轮廓在 DX12 和 Vulkan 均从 6 → 1 像素（水柜）和 8 → 2 像素（单球），与两个 Cycles 参考对齐。按 H52 长距离口径，水柜依然约 37 像素，毛玻璃的低对比过渡约 28 像素（参考 16），液态玻璃约 3 像素（参考 1）。这轮收回了能用单一接收面表示的轮廓。最终水柜球底约 0.03806，两端相对 Cycles 仍低约 6%，单球为 0.02046–0.02049，参考为 0.02188。

| 场景 | DX12 整图 RGB MAE | Vulkan 整图 RGB MAE |
| --- | ---: | ---: |
| 水柜 | 1.864 → 1.664 | 1.856 → 1.688 |
| 单球透射接收面 | 1.086 → 1.042 | 1.109 → 1.031 |
| 毛玻璃 | 2.551 → 2.403 | 2.549 → 2.396 |
| 液态玻璃 | 1.648 → 1.485 | 1.648 → 1.490 |
| 移动清玻璃 | 2.917 → 2.764 | 2.914 → 2.767 |
| 水槽竖条 | 1.841 → 1.841 | 1.841 → 1.841 |

MAE 为与固定参考图的 RGB 显示码值平均绝对误差。水槽竖条与基线逐像素相同。DX12 球底的亮度残差为 0.635，单球为 0.280。液态玻璃白球和背墙仍有细颗粒，见 H52 光路分解。毛玻璃测试选区的墙面颗粒已接近参考，边缘仍偏软。放大对照与反射、透射阶段读回位于本地 artifact/h53。没有测帧率或显存。

## 水面上方的青色亮块

在同一帧、同一批输入下读回玻璃处理前的直射和级联间接光。原水柜中间灯下方的亮块，中心 (1006, 389) 周围 11 × 11 像素内，间接光线性 Y 为 0.03623，整片上方背板选区的间接光均值为 0.00240。该点直射为 0.04197，邻近有平滑的空间渐变，直接高光和自发光均为零。合成结果为 0.07802，Cycles 为 0.05555。间接光读回中可见亮块的形状，眼侧反射与透射在这里均为零。这将青色亮块定位到辐射级联的间接信号。有关探针路径和重建的诊断还有待进一步细分，本次代码仅更改光学路径与折射重建。
