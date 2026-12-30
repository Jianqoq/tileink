# 展柜边缘颗粒与磨砂透射

## 复现与拆分

对照 `03371f2e`，RTX 4090，DX12 Agility 620 与 Vulkan，原生 1920×1080，硬件求交，原有 DLAA 和 NRD，六次光学事件。同一曝光与显示变换。沿用套件已有的 Cycles 8192 SPP 降噪参考。

对移动展柜单独读回正面反射、原始透射余项、REBLUR 输出，并分别从合成中去掉原始透射余项和正面反射。Vulkan 球后窄条 (135,767)–(178,805) 的横向相邻 RGB 绝对差为 2.598 个显示码值。去掉原始透射余项后为 0.329，去掉正面反射仍为 2.832。只剩原始透射余项时为 4.516。颗粒来自次级内部反射分支命中漫反射面后的随机照明。H36 根据是否拥有主路径引导决定重建归属，次级返回因此和确定性发光一起直接合成。

磨砂展柜用 H35 存下的同机位 64 帧线性平均核对。未经过屏幕滤波的灯和球的轮廓更窄，输入仍有颗粒和能量差。白球内部 (837,530)–(1080,730) 的显示值平均偏差约为 −8.98。实时合成约为 −7.91，并附加了边缘模糊。两种现象分别需要采样与滤波处理。

## 实现

- 平面清玻璃按光路贡献是否经过随机采样分流。理想界面后的直接可见发光和天空留在合成层。随机照明、微表面、漫反射或体散射之后的贡献进入同一次 REBLUR。单一接收面引导由主要透射路径提供。次级随机返回与主信号共享这套引导，因而仍是单层近似。无法建立有效引导时把两个信号重新合并，沿用原处理。
- 磨砂介质在相机侧的折射方向足迹足够大时，对可见微法线参数的两维做 2×2 等面积分层。每个子区内独立移位采样，各占四分之一权重。原有光学事件上限与出入介质判定保持一致。有几何命中距离的样本按最短非零距离供给已有的 REBLUR。若干样本到达漫反射接收点时，根据所占比例在两个角宽之间插值。四条样本的中间两个正距离若有较大间隔，按折射足迹与距离间隔之比限制宽滤波的参与程度，防止轮廓两边混合。单个距离离群时仍可保留平滑区域的支持。玻璃正面反射仍走原来的采样预算。
- 第一版对全部粗糙闭合介质做分层，并统一使用较窄角宽。DX12 磨砂展柜整图误差 5.022 → 4.237，但白球内部相邻差 0.150 → 0.186，`vitrine_water` 整图误差 2.220 → 2.719。这版只作为对照。只按漫反射命中比例调整时，白球内部相邻差降到 0.095，但红球的左侧过渡还接近 37 像素。用最远和最近距离控制范围把过渡收窄到 27.5 像素，却把白球内部相邻差推到 0.180。最后根据两个中间命中判断两个深度簇。无新历史、重建调用或材质专用常数。

## 双后端验证

六个受影响的 1080p 场景与各自 Cycles 图比较。整图误差是统一显示变换后的平均 RGB 绝对差。两组窄条及球面数据来自固定图像区域。

| 画面或局部指标 | DX12 | Vulkan |
| --- | ---: | ---: |
| 清玻璃移动整图误差 | 3.503 → 3.412 | 3.499 → 3.402 |
| 清玻璃后墙窄条横向相邻差 | 2.603 → 0.250 | 2.598 → 0.253 |
| 清玻璃球边与球底误差 | 8.050 → 7.381 | 8.048 → 7.380 |
| 清玻璃顶部灯影误差 | 2.743 → 2.742 | 2.744 → 2.743 |
| 磨砂展柜整图误差 | 5.022 → 4.070 | 5.021 → 4.074 |
| 磨砂展柜白球内部横向相邻差 | 0.150 → 0.103 | 0.150 → 0.103 |
| 磨砂展柜红球左侧 10%–90% 过渡宽度，像素 | 37.233 → 25.498 | 37.227 → 25.502 |
| `frost` 整图误差 | 2.463 → 0.697 | 2.463 → 0.697 |
| `vitrine_clear` 整图误差 | 2.758 → 2.690 | 2.752 → 2.690 |
| `vitrine_water` 整图误差 | 2.220 → 1.973 | 2.183 → 1.984 |
| `vitrine_liquid_glass` 整图误差 | 3.470 → 2.737 | 3.463 → 2.736 |

Cycles 红球同一过渡的宽度为 14.11 像素。球底还有软化与少量残余斑，清玻璃后墙窄条的平均亮度仍偏低。粗糙透射只在达到角宽条件时从一个方向增至四个方向。原有镜面 REBLUR 的次数及历史数量保持一致。未测帧率。

两端分别运行窄灯影、磨砂发光条和磨砂漫反射接收面检查。磨砂发光条同时检查原有单方向和开启级联后的分层分支。

## 来源与署名

- Alexey Panteleev，NVIDIA，2020。核对单接收面引导、镜面和折射在同像素叠加时的信号归属。沿用 H36 的单接收面实现。 [Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)
- Henning Zimmer、Fabrice Rousselle、Wenzel Jakob、Oliver Wang、David Adler、Wojciech Jarosz、Olga Sorkine-Hornung、Alexander Sorkine-Hornung，2015。参考路径空间分解，区分确定性与随机贡献。 [Path-Space Motion Estimation and Decomposition for Robust Animation Filtering](https://studios.disneyresearch.com/2015/07/24/path-space-motion-estimation-and-decomposition-for-robust-animation-filtering/)
- Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007。沿用项目现有微表面模型和折射立体角换算。Eric Heitz，2018。沿用可见 GGX 法线参数化。两者均用于评估折射角宽与分层采样。 [Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.pdf) · [Sampling the GGX Distribution of Visible Normals](https://jcgt.org/published/0007/04/01/paper.pdf)
- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，PBRT 第四版。参考等面积分层后求均值，结合项目已有 D106 不同位置的分层证据。 [Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler)
- NVIDIA RTX 团队，NRD 4.18.0 与 nvpro-samples 的 NRD 示例。核对多样本的最短正距离、法线粗糙度与输入信号约定。继续使用现有可选桥接。 [NRD README](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [NRD.hlsli](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/NRD.hlsli) · [vk_denoise_nrd](https://github.com/nvpro-samples/vk_denoise_nrd)
- Christoph Schied、Anton Kaplanyan、Chris Wyman、Anjul Patney、Chakravarty R. Alla Chaitanya、John Burgess、Shiqiu Liu、Carsten Dachsbacher、Aaron Lefohn、Marco Salvi，2017。参考直接和间接贡献分离及以采样方差控制滤波。保留现有 REBLUR。 [Spatiotemporal Variance-Guided Filtering](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/)
- Jonathan Dupuy、Anis Benyoub，2023。复核可见法线积分及球冠采样替代方案，保留项目原有采样器。 [Sampling Visible GGX Normals with Spherical Caps](https://cdrdv2-public.intel.com/782052/sampling-visible-ggx-normals.pdf)
- Ubisoft Snowdrop，GDC 2024 与 Ubisoft SIGGRAPH Advances 2025。参考 GPU 实时反射中的材质解调和滤波信号管理，继续使用现有玻璃响应。 [An Optimized Raytracing Pipeline for Consoles](https://media.gdcvault.com/gdc2024/Slides/GDC%2Bslide%2Bpresentations/Kuenlib_Quentin_Raytracing_In_Snowdrop.pdf) · [Raytracing the World of Assassin’s Creed Shadows](https://www.advances.realtimerendering.com/s2025/content/Advances%202025%20-%20Raytracing%20the%20world%20of%20Assassin%27s%20Creed%20Shadows.pdf)
- NIST/SEMATECH，2012 版工程统计手册。参考对距离极端值不敏感的尺度统计。这里只使用四个距离中间两个的间隔，未移植统计软件。 [Measures of Scale](https://www.itl.nist.gov/div898/handbook/eda/section3/eda356.htm)
