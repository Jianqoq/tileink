# 单面灯的 SIGMA 阴影

此页记录已撤回的单面灯 SIGMA 原型。原型设置、GPU 路由和生成图已从活动实现移除。

## 原型的启用范围

默认主灯策略使用方向灯或内置日光太阳盘。SIGMA 滤单灯遮挡值，再与这盏灯的照明相乘。其余灯交给 ReSTIR DI 生成直接光，RELAX 重建漫反射。灯数变化时不会每灯新增一个 SIGMA 会话。参考 [NRD 4.18.0 集成指南](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md)。

`Direct.key = KeyLight::SinglePanel` 选择可选的局部主灯路径。它需要一盏恒定发射的、由两个相邻同向共面三角形表示的网格灯，没有其它有效发光体或环境光，并启用 NRD 阴影。支持法线一致的平面漫反射接收面，整块发光面需要在接收面的上半球。超出条件的像素沿用储备池。测试套件的 room 和 bounce 使用这一模式。该选择不改变 Cycles 参考。

## 估计量与半影输入

沿球面三角形边积分得到未遮挡的 Lambert 漫反射。面上取样密度与投影立体角成正比，故一次可见性采样估计的是按能量加权的遮挡。复用引擎已有的均匀立体角采样，再用接收面的余弦与球面边界上可达的最大余弦进行拒绝采样。未找到合法样本的像素使用原有储备池，并仍只查询一个选中的可见性样本。几何遮挡距离沿同一光段查询。

局部半影使用 SIGMA 的有限距离公式。灯面在光线垂直平面上的投影面积转换为等面积圆的直径。它提供滤波尺度，真实可见性仍用实际三角形和遮挡几何计算。SIGMA 输入为零的样本不声明半影。透明遮挡的衰减颜色走原始可见性。

方向主灯和日光的背光样本按约定写零。修复前读取 `atmosphere_day` 的 SIGMA 输入，取白球上法线与日光方向余弦低于 −0.05 的 45,240 个像素。45,216 个被写成有限的正半影，24 个被写成无遮挡标记。相比之下，正面无遮挡像素的 65504 标记符合约定。测量用 Vulkan 的原生 1080p，取第 30 帧。按背光写零的独立对照用相同掩码检查，45,240 个像素均为零。这项输入约定由 [H33 的主方向光分支](hybrid-direct-filters.md)保留。

## 试验

所有画质对比以 `89976440` 为基线，使用 RTX 4090 原生 1920 × 1080、硬件求交、现有漫反射级联与光学设置。观察区域为 bounce 绿墙的 10%–90% 几何半影。固定机位预热 30 帧，再取 49 帧线性最终图比较。Cycles 参考为原有 8192 SPP 降噪图。没有性能测试。

第一版要求投影立体角至少占真实立体角一半，并使用统一的余弦上界一。Vulkan 上固定斑块带通 RMS 为 0.000853 → 0.000540，捕捉到的半影像素均已启用 SIGMA。相邻帧亮度差为 0.000463 → 0.000553。背墙随入射角跨过条件时出现接缝。该试验的接缝可归因于空间上突变的估计器选择，移除这一触发条件，并以按球面几何计算的上界保证拒绝权重。最终球面上界版消除了背墙接缝。Vulkan 固定斑块 RMS 为 0.000464，较起点降低约 46%，相邻帧亮度差为 0.000535，较起点增加约 16%。与原有 Cycles 参考的同区绝对亮度误差从 0.008389 增到 0.008888。DX12 三项定向正确性检查通过。单面灯走 SIGMA 的实验已撤回，本地归档保留。

## 研究与致谢

- NVIDIA RTX 团队，NRD 4.18.0。区分 RELAX 的 ReSTIR 直接辐亮度与 SIGMA 的逐灯半影。依据着色器输入约定使用本地光源半影、无遮挡标记和背光面的零值，独立接入 Tileink。 [集成指南](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [NRD.hlsli](https://raw.githubusercontent.com/NVIDIA-RTX/NRD/v4.18.0/Shaders/NRD.hlsli) · [设置约定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h) · [SIGMA Blur](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/SIGMA_Blur.cs.hlsl)
- Eric Heitz、Stephen Hill、Morgan McGuire，2018，*Combining Analytic Direct Illumination and Stochastic Shadows*。使用未遮挡照明乘以能量加权遮挡的因子分解。独立实现单灯投影立体角采样与合成。 [论文](https://research.nvidia.com/publication/2018-05_combining-analytic-direct-illumination-and-stochastic-shadows)
- Eric Heitz、Jonathan Dupuy、Stephen Hill、David Neubelt，2016，*Real-Time Polygonal-Light Shading with Linearly Transformed Cosines*。采用基础余弦分布在球面多边形上的解析边积分，未引入拟合的 LTC 材质表。 [作者页面](https://eheitzresearch.wordpress.com/415-2/)
- Christoph Peters，2021，*BRDF Importance Sampling for Polygonal Lights* 及作者示例。核对投影立体角的测度和被选择的灯面分布。逆变换的 GLSL 核心可选 BSD-3-Clause，登记的上游 blob 为 `44290119d82cce171dbdb7acafcf09fcfff64331`。本实现沿用本项目的 H29 均匀立体角代码，采用独立实现的拒绝采样和球面边界上界。 [论文](https://momentsingraphics.de/Siggraph2021.html) · [示例源文件和许可](https://github.com/MomentsInGraphics/vulkan_renderer/blob/main/src/shaders/polygon_sampling.glsl)
- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，*Physically Based Rendering, 4th ed.*。核对方向采样的立体角测度与余弦分布。 [Sampling Multidimensional Functions](https://pbr-book.org/4ed/Sampling_Algorithms/Sampling_Multidimensional_Functions)

见 [H32](../research-credits.md)。
