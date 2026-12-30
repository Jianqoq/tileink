# H55 · 粗糙玻璃后的有限面灯采样

基线为重建分支 `222320d7`。RTX 4090，驱动 621.47，原生 1920 × 1080，固定机位，硬件求交，现有 REBLUR、DLAA 和六个光学事件的预算。比较第 31 帧。使用 `vitrine_liquid_glass` 与 `liquid_glass_emitter` 已烘焙的 Cycles 8192 SPP 降噪参考。白球、背板和红球边缘选区沿用 H54，统计 8 位显示空间的 RGB 四邻域绝对残差、平均亮度和与参考的 MAE。

## 方向引导试验

H52 与 H54 的诊断分别定位到白球的相机侧波纹面内反射和背板的粗糙折射。旧方案以接收面附近的方向构造提议，完整展柜里的实际灯面与玻璃曲率使高能路径难以覆盖。本轮在实际网格灯三角形上按面积均匀采点，按光源 CDF 选三角形，再用原有几何求交、可见 GGX 法线和介质栈追踪光路。光源可位于玻璃内，沿用已有背面入射侧 IOR 推断。每条前缀至多四个玻璃事件，在第一个合适的漫反射面记录真实位置、前一光学表面位置、接收实例与通量权重。

记录按实例和三维位置进入有界的世界空间格子。同一像素的相机光路，从近邻光路的真实上一个顶点重建方向。空间格子只训练方向提议，分配给方向的立体角和 PDF 一起计算，方向仍以真实几何路径求交、遮挡和材料权重计算辐射。漫反射余弦方向保留共同支持；实际采用的混合 PDF 同时用于续踪和连灯的 MIS。先导路径的通量不直接入图。格子每帧重建，采样器没有自己的跨帧历史。

## 受控对照

首轮 Vulkan 的单灯白球高通残差 4.0438 → 1.7287，但完整展柜 0.4606 → 0.6029，墙面 0.2616 → 0.2724。查到全灯光 CDF 的累计总量为整个末页，不能用网格灯数量直接截取其中的票数。会把网格灯范围后面、同页的天空票数回落到最后一个三角形。单灯场景没有天空，不触发这个失配。改为与既有焦散发射共用精确的首尾累计票数，重新验证。

- 用首交到灯的光学总路程近似虚拟发光点，以通量作为方向权重。Vulkan 原展柜白球残差 0.6968，背板 0.2790，最小场景白球 3.5173。这种位置变换未能贴合波纹面的光路分布。
- 在原来的四个漫反射方向分层内分别混合灯端提议。对每层保持原积分域和采样预算，只有中心落在同一层的光向提议参与按权重选择。超出该层的光向样本对该层积分为零，完全按实际混合密度校正。原展柜白球残差 0.5736，背板 0.2551，最小场景白球 2.3188。真实灯面的采样在少灯用例有效，当前近邻方向分布仍无充足的条件来压低完整展柜白球的方差。
- 仅修精确灯表范围的版本，原展柜白球残差为 0.5675，背板 0.2553，最小场景白球 1.7287。以上各次均用相同的相机光路预算和降噪器。

## 接收面通量密度试验

把从实际灯面经过玻璃后到达漫反射面的通量单独累计。发射方向混合余弦半球与玻璃包围球的圆锥，按联合发射概率重加权。世界空间哈希按接收物体和三维格子分组。相机仍通过原始波纹几何找到接收点。通量经归一化紧支撑面积核换算为接收面的漫反射辐射度，灯端与相机端按同一段网格灯索引、玻璃链和剩余反弹预算划分贡献。

每槽只保留一个代表通量时，Vulkan 原展柜白球残差降至 0.2833，局部 MAE 升至 3.8323，出现了更大的亮暗团块。完整保留槽内落点后，白球残差 0.2983，局部 MAE 1.8819，背板残差 0.1321，全图 MAE 1.4645。将世界空间核半径减半以减小曲面光场外推范围后，白球残差 0.3040、局部 MAE 1.2417，背板残差 0.1374，原展柜全图 MAE 1.3417，单灯白球残差 0.3306。较窄的核保住白球的低频明暗结构。此版将平面的玻璃也纳入密度估计，水柜全图 MAE 1.5928 → 1.6248。

仅接管曲面事件的变体使用了依赖光线足迹的法线变化标记。相机路径有像素足迹，灯端点光线在材料解码时的足迹为零，导致相机扣除了灯光而灯端没有写回。原展柜白球平均亮度 129.917 → 77.864。撤回该判据，使用两端一致的粗糙闭合介质路径条件。复用材质衰减，灯端记录反向层数并在相机侧应用剩余预算。

## 双后端复测

使用更窄的半径和完整落点列表。每帧最多发射 262,144 条灯端前缀，每条最多四次闭合介质交互，之后可记录一个漫反射落点。世界核半径为粗糙闭合介质包围球半径的 1/32。网格为 32,768 个桶，每桶八个链头，与最多 262,144 条落点记录共用 13 MiB 临时存储。相机样本预算、阴影和去噪配置沿用基线，光通量没有自己的跨帧历史。这里测的是图像，未采集 GPU 阶段时间和整帧性能。

| 场景与指标 | DX12 基线 → 候选 | Vulkan 基线 → 候选 | Cycles 8192 SPP |
| --- | ---: | ---: | ---: |
| 原展柜白球四邻域残差 | 0.4613 → 0.3040 | 0.4606 → 0.3041 | 0.2511 |
| 原展柜背板四邻域残差 | 0.2623 → 0.1378 | 0.2616 → 0.1377 | 0.0990 |
| 原展柜整图 MAE | 1.4723 → 1.3446 | 1.4695 → 1.3441 | 0 |
| 原展柜红球边缘 MAE | 1.1708 → 1.0875 | 1.1695 → 1.0881 | 0 |
| 单灯白球四邻域残差 | 4.0419 → 0.3308 | 4.0438 → 0.3306 | 0.2856 |
| 单灯白球边缘 MAE | 2.6176 → 1.3497 | 2.6154 → 1.3500 | 0 |
| 单灯背板四邻域残差 | 0.2061 → 0.2067 | 0.2058 → 0.2066 | 0.0235 |
| 单灯整图 MAE | 0.3913 → 0.2945 | 0.3912 → 0.2945 | 0 |
| 水柜整图 MAE | 1.5923 → 1.6168 | 1.5928 → 1.6202 | 0 |
| 毛玻璃整图 MAE | 2.4021 → 2.3861 | 2.3964 → 2.3870 | 0 |

原展柜顶部灯面倒影的高亮遮罩与基线重合超过 99.9%。候选保留球轮廓与固定机位的真实反光。单灯暗墙的残余颗粒未改善，水柜整图误差上升约 1.5%–1.7%，毛玻璃白球的局部误差也有上升。有限空间核会改变照明分布，尤其在接收面附近有突变或包围区域很大时。保留这组结果供审阅，沿用原有 Cycles 参考，快照更新原展柜及单灯场景。DX12 加载 Agility SDK 620。复测场景沿用 `TILEINK_QUALITY_CASES=vitrine_liquid_glass,liquid_glass_emitter,vitrine_water,vitrine_frosted`。

## 研究与贡献

- Johannes Hanika、Marc Droske、Luca Fascione，2015，[Manifold Next Event Estimation](https://onlinelibrary.wiley.com/doi/10.1111/cgf.12681)。Tizian Zeltner、Iliyan Georgiev、Wenzel Jakob，2020，[Specular Manifold Sampling for Rendering High-Frequency Caustics and Glints](https://rgl.epfl.ch/publications/Zeltner2020Specular)。核对有限灯端点、真实玻璃交点和窄粗糙瓣的约束。Tileink 使用实际灯面路径，流形求解器仅用于方案比较。
- Zhimin Fan、Pengpei Hong、Jie Guo、Changqing Zou、Yanwen Guo、Ling-Qi Yan，2023，[Manifold Path Guiding for Importance Sampling Specular Chains](https://zhiminfan.work/manifoldPG.html)。Xiaofeng Xu、Lu Wang、Beibei Wang，2023，[Efficient Caustics Rendering via Spatial and Temporal Path Reuse](https://onlinelibrary.wiley.com/doi/10.1111/cgf.14975)。比较同帧方向训练、跨帧路径复用和完整的镜面链重连。
- Jiří Vorba、Ondřej Karlík、Martin Šik、Tobias Ritschel、Jaroslav Křivánek，2014，[On-line Learning of Parametric Mixture Models for Light Transport Simulation](https://cgg.mff.cuni.cz/~jaroslav/papers/2014-onlineis/)。Thomas Müller、Markus Gross、Jan Novák，2017，[Practical Path Guiding for Efficient Light-Transport Simulation](https://cgl.ethz.ch/publications/papers/paperMue17a.php)。参考从实际光路训练方向分布，再用独立光路和真实 PDF 估计。Tileink 独立实现世界空间格子与有限方向混合试验，复用已有材料、灯表和 BVH。

Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)。Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[Physically Based Rendering, 4th ed. §8.5 Stratified Sampler](https://www.pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler)。核对分层内有条件的 PDF、各层的积分权重及共同支持。

Henrik Wann Jensen，1996，[Global Illumination using Photon Maps](https://graphics.ucsd.edu/~henrik/papers/ewr7/)。Toshiya Hachisuka、Shinji Ogaki、Henrik Wann Jensen，2008，[Progressive Photon Mapping](https://graphics.ucsd.edu/~henrik/papers/progressive_photon_mapping/)。Toshiya Hachisuka、Henrik Wann Jensen，2009，[Stochastic Progressive Photon Mapping](https://graphics.ucsd.edu/~henrik/papers/sppm/)。对照实际发射点、经过镜面或折射后的到达通量和接收面面积核。空间通量密度对照独立实现，未采用多帧光子累积。
