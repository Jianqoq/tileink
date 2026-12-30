# H56 · 液态玻璃暗墙的第二次漫反射

基线是重建分支 `fb0da354`。RTX 4090，驱动 621.47，原生 1920 × 1080，固定机位，硬件求交，REBLUR 和 DLAA，六个光学事件，第 31 帧。沿用四个场景的 Cycles 8192 SPP 降噪参考。原始分量用线性读回统计，最终画面用相同 8 位显示变换比较。

## 分解光路

在 `liquid_glass_emitter` 的同一帧用相同方向和预算渲染。给累积项加临时标记，分别读回相机透射信号。标记区分直接看见灯、接收面和玻璃界面的显式连灯、深度上限处的反射提议、已有灯端通量，以及经过一次或多次漫反射后命中灯面。标记只在诊断构建存在。

暗墙选区为 `x=[820,1035), y=[280,465)`。以 Cycles 参考的四邻域差值排除高对比边缘，计算每项与总信号的四邻域残差协方差。两次或更多次漫反射后命中网格灯的分量，解释了该区 99.97% 的高频残差，平均线性亮度约 0.0008754，原始 RGB 峰值约 0.18977。直接连灯、已有灯端通量、一次漫反射后的灯面命中、以及玻璃深度上限的显式反射合计解释约 0.03%。独立分量加和重建原信号的最大通道偏差小于 `4e-7`。白球残余的原始高频噪声也主要在多次漫反射后的灯面命中分量。

第二轮把两个漫反射实例和玻璃进出事件分开打标。在同一区域，该分量的平均线性亮度 0.000875397 全部落在背板 → 白球这对实例上。两次漫反射之间恰有一次进柜透射，白球与灯之间恰有一次出柜透射。这两段均无界面反射。另一个更宽的区域 `x=[540,1250), y=[300,430)` 得出同样的路径归属。完整相机侧事件顺序为穿过玻璃看到背板、背板漫反射、透射进柜、白球漫反射、透射出柜、命中面灯。最初的纯分量着色使 Vulkan 优化器移除了必需输出，之后以运行时开关保留完整着色接口，诊断构建成功。

## 修复与反例

H55 的网格灯通量覆盖粗糙闭合玻璃串到漫反射面，但相机只在首次漫反射时查表。在后续漫反射处重新建立剩余路径的归属，用相同的帧内灯端通量估计已覆盖的网格灯贡献。相机实际求交、可见性、前段吞吐和其余尾段仍走原路径。每次漫反射重置从该顶点开始的步数，后续玻璃链的深度和介质次数仍遵守相机的剩余预算。复用上一版已经生成的落点，发射数、相机采样和降噪设置沿用基线。

不限制首次透射的投影宽度时，Vulkan 单灯暗墙的四邻域残差从 0.20665 降到 0.05274，整图 MAE 从 0.29447 降到 0.21944。水柜整图 MAE 从 1.62018 降到 1.59724。毛玻璃整图 MAE 约 2.387，但其白球局部 MAE 从 0.95454 升至 1.08276。宽透射瓣本身已经覆盖较大的空间范围，继续引入有限半径的灯端查询会改变局部明暗分布。采用同一 GGX/斯涅尔投影宽度判据与像素足迹比较，只让亚像素的入射透射分支在后续接收面复用。用水柜和毛玻璃验证这项范围限制。

用相机到玻璃的距离投影时过于保守，两端单灯暗墙残差约 0.207，效果回到基线。投影从玻璃入口开始，随后采用光线到首次漫反射接收面的实际累计长度，与该接收面的一个像素世界宽度比较。这样排除了折射发生前的距离，保持现有微表面角宽约定，也不需要按场景或材质名称选路。

## 双后端复测

| 场景与指标 | DX12 基线 → 候选 | Vulkan 基线 → 候选 | Cycles 8192 SPP |
| --- | ---: | ---: | ---: |
| 单灯暗墙四邻域残差 | 0.20672 → 0.05253 | 0.20665 → 0.05271 | 0.02345 |
| 单灯暗墙平均亮度 | 1.9079 → 2.7621 | 1.9081 → 2.7624 | 3.7941 |
| 单灯暗墙 MAE | 1.87372 → 0.95468 | 1.87281 → 0.95449 | 0 |
| 单灯整图 MAE | 0.29452 → 0.21945 | 0.29447 → 0.21944 | 0 |
| 原展柜整图 MAE | 1.34458 → 1.32051 | 1.34405 → 1.32958 | 0 |
| 水柜整图 MAE | 1.61681 → 1.60335 | 1.62018 → 1.59715 | 0 |
| 水柜球底阴影 MAE | 2.69858 → 2.41295 | 2.71284 → 2.41492 | 0 |
| 毛玻璃整图 MAE | 2.38609 → 2.38685 | 2.38702 → 2.38869 | 0 |
| 毛玻璃白球局部 MAE | 0.95769 → 0.95511 | 0.95454 → 0.95376 | 0 |

水柜水线上方 MAE 在 DX12 增加 0.00452，Vulkan 下降 0.02582。毛玻璃整图 MAE 分别增加 0.00076 和 0.00167，候选与基线的平均像素差分别为 0.028 和 0.033 个 8 位码值。毛玻璃白球与背板选区均与基线接近，未复现不限制首透射时的白球退步。原展柜灯面倒影的高亮区域与基线重合超过 99.95%。最小场景暗墙颗粒仍高于参考，平均亮度仍略低。

DX12 加载 Agility SDK 620。用 `TILEINK_QUALITY_CASES=liquid_glass_emitter,vitrine_liquid_glass,vitrine_water,vitrine_frosted` 复测。保留 Cycles 图，更新原展柜、单灯和水柜快照。壁面局部对照将三组 8 位显示值等比例放大六倍，原图和统计不应用这个倍率。没有采集帧时间。

## 研究与贡献

- Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)。Henrik Wann Jensen，1996，[Global Illumination using Photon Maps](https://graphics.ucsd.edu/~henrik/papers/photon_map/)。核对从灯端与相机端估计的路径范围、漫反射接收面上的光子通量和避免重复计能的条件。
- Per H. Christensen，1999，[Faster Photon Map Global Illumination](https://www.seanet.com/~myandper/jgt99.pdf)。参考在漫反射续踪的命中位置用已有灯端数据估计辐照度。Tileink 独立扩展 H55 的接收面查找及路径归属，保留真实遮挡和剩余深度限制，未复刻该论文的最近光子预计算。
- Iliyan Georgiev、Jaroslav Křivánek、Tomáš Davidovič、Philipp Slusallek，2012，[Light Transport Simulation with Vertex Connection and Merging](https://cgg.mff.cuni.cz/~jaroslav/papers/2012-vcm/)。Trevor Hedstrom、Markus Kettunen、Daqi Lin、Chris Wyman、Tzu-Mao Li，2025，[ReSTIR BDPT](https://research.nvidia.com/labs/rtr/publication/hedstrom2025restir/)。用于对照完整双向连接、合并及跨帧重采样的适用范围。本轮沿用已有的同帧单路径后缀划分。
- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)、[Light Interface](https://pbr-book.org/4ed/Light_Sources/Light_Interface)。Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html)。核对直接灯光连接、窄瓣和可见路径的区别，复用 Tileink 已有的微表面折射和投影足迹。
