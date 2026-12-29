# 用已有阴影查询引导 NEE-AT

基线 `cbb19a05`。上一轮[全路径投影排查](bistro-path-reference.md)中，稳定颜色让同一套 RR F 引导恢复了柱脚和菜单脚的投影。给符合条件的首交点统一多发一条阴影光线耗时增加约 1.64 ms，柱脚对比度仍不足。本轮改用固定候选与可见性预算，只测试能否把现有的一次查询用好。

## 原型

普通 1 SPP 路径的首交每实际查询一次阴影光线，记录选中的光源编号和真实可见性的平方。完全遮挡计为一次测试及零可见性。逐像素观察打包成一个 32 位字。使用现有 NEE-AT 两个反馈缓冲，在合并 8×8 选灯邻域时，给最多 8 个哈希槽保存光源三角形组及其可见性权重。每组权重取可见性平方的均值再开方，并加入一次完全可见的先验观测。槽冲突时保留可核对的组。目的是给有遮挡的候选降权，同时保住偶尔可见的强光的采样机会。

下一帧按现有接收面重投影规则查前一帧的灯表。匹配时用统计值乘当前候选的无遮挡分数。冷启动、换灯编号、出屏和组不匹配时使用当前几何分数。每个 NEE 事件仍在 5 个候选中选 1 个，用真实性测试的结果计算直接光。RIS 的分数总和与胜者分数保留概率补偿。全局、局部和灯组内的原始提议概率及 BSDF 的 MIS 保持一致。额外完整路径、可见性探针和阴影查询均为零。候选的新增 GPU 工作是写观察、在原归约派发内汇总、读前一帧的分数。双缓冲的理论增量在 1080p 约为 17.8 MiB。

原型独立实现。选灯概率与材质估计查阅 PBRT 和 NEE-AT 的全局、局部提议。可见性引导和全局探索参照 Epic MegaLights，重建对时域采样的要求参照 NVIDIA 路径追踪白皮书。具体参考与适用范围见[研究致谢 D14、D31、D46、A12、L1](../research-credits.md)。此前 Bistro NEE-AT 日志中已有按正贡献反馈及空间提议。本轮用实际被挡的查询补全观测，便于区分独立收益。[前期 NEE-AT 实验](bistro-nee-at.md)

## Bistro 静态短测

RTX 4090，621.47 驱动。Outside 固定机位，原生 1920×1080，100% 光照像素，1 SPP，Local 全路径，6 次反弹，RR F，轮盘阈值 0.25，辐射缓存关闭，7,386,522 个三角形。两端各做基线、原型、原型、基线四段，每段预热 30 帧、取 30 帧 GPU 时间。只读回第 59 索引帧。GPU 时间涵盖路径、RR 及其余渲染阶段，屏幕呈现不在计时范围内。DX12 加载 Agility 620，解包两种运行时的续段 DXIL 均确认 Shader Model 6.9 及 SER 指令。构建最初遇到沙箱重定向的工具链路径，按项目发现规则把两版 DXC 放入隔离工程的默认缓存后重建。

| 后端 | GPU 平均 ms | GPU P95 ms | 峰值显存 MiB | 柱脚对比度 | 菜单脚对比度 |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 9.63 → 9.99 | 10.22 → 10.93 | 5145.5 → 5167.5 | 15.00% → 14.97% | 4.10% → 3.31% |
| Vulkan | 9.70 → 9.79 | 10.28 → 10.30 | 5303.4 → 5331.7 | 15.26% → 15.60% | 3.20% → 0.61% |

投影强度为 `1 - 暗区平均亮度 / 邻近亮区平均亮度`，参照既有柱脚、菜单脚、细线范围。修正后的 Cycles 4096 SPP OIDN 对照的三个对比度分别为 37.8%、44.6% 与 56.6%。RGB 误差使用相同固定曝光与显示变换。

| 与修正 Cycles 的 RGB MAE | DX12 基线 → 原型 | Vulkan 基线 → 原型 |
| --- | ---: | ---: |
| 石板路 | 13.75 → 13.72 | 13.72 → 13.62 |
| 北侧菜单 | 8.06 → 7.89 | 8.11 → 8.15 |
| 南侧菜单 | 10.78 → 10.68 | 10.63 → 10.58 |
| 餐厅入口 | 12.51 → 12.45 | 12.41 → 12.53 |
| 后门 | 10.82 → 10.83 | 10.86 → 10.84 |

Vulkan 另开两个会话，连续读回索引 48–59。RR F 的均值图柱脚 14.93% → 15.31%，菜单脚 2.39% → −0.03%，细线 48.41% → 44.16%。ROI 的平均逐像素相邻帧绝对线性亮度差，重建前 0.06530 → 0.06568，重建后 0.002135 → 0.002238。两个短窗的 RAW 菜单脚对比度均为负，反映高方差，物理方向仍由[高采样对照](bistro-path-reference.md#柱脚和菜单脚的投影)确定。移动前后保留不同会话和对应帧。

## 运动和独立场景

- Bistro Vulkan 以 16 mm/帧横移 16 步，最后一张移动帧和后续停驻帧均在原 Outside 姿态。索引 45 柱脚 16.40% → 17.26%，菜单脚 5.95% → 3.79%。停驻后索引 59 柱脚 16.36% → 17.62%，菜单脚 9.24% → 6.02%。保留 45、46、51、59 的线性图和 RR 历史索引。移动正好进入参考姿态时，石板路显示 RGB MAE 为 12.78 → 12.86。两次轨迹验证复用条件和画质，独立于固定机位计时。
- Jade Studio 绿环近景作为独立场景，29,328 个三角形、两盏解析光源、原生 1440×900。全路径其余采样配置相同。每个后端单轮基线和原型，每段 30 帧预热、30 帧统计。区域参考为同一相机的本地 32×64 SPP RAW 均值，沿用[近景反射对照](jade-reflection.md)的线性计算。

| Jade Studio | GPU 平均 ms | P95 ms | 峰值显存 MiB | 反光区线性 RGB MAE |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 5.88 → 5.95 | 6.20 → 6.28 | 678.7 → 690.7 | 0.009280 → 0.009194 |
| Vulkan | 5.16 → 5.64 | 5.48 → 5.89 | 784.5 → 795.6 | 0.009226 → 0.009177 |

## 决定与研究边界

否决这版引导。Bistro 柱脚变化有限，菜单脚在两个后端及 Vulkan 运动对照中进一步变弱。一般区域误差变化小，Vulkan 连续帧的前后噪声指标也未改善。Jade Studio 的个别指标有小幅改善，同时有 GPU 帧时和显存代价。短测的范围为上述两个场景和一条横移轨迹。

独立的 Vulkan 帧 59 诊断读取两个反馈区域。全屏记录 1,948,739 次首交可见性查询，其中 1,320,974 次为全挡。已填入的 253,712 个统计槽里有 148,314 个给出小于 1 的权重，确认原型实际生成了遮挡统计。此回读不参与计时。权重只改变候选的抽样概率，仍只对一条灯连接执行真实遮挡检查。

Epic MegaLights 文档讨论的是把固定预算给可能影响接收点的灯，仍通过单独降噪重建蒙特卡洛直接光。当前试验的权重优化对象也是采样效率，收敛目标是整个直接光值。一个 8×8 范围的光源统计只提供选择概率，无法直接观测几像素内从受光到遮挡的变化。Heitz、Hill 与 McGuire 的照明加权可见性为阴影滤波提供独立信号，前提是能稳定估计同一组灯的无遮挡项。Wang 等人在 2026 年的梯度域 ReSTIR PT 直接估计像素差分以帮助恢复高频细节。它的光路重用与梯度重建成本应单独量化。已有[混合光追的比值与配对遮挡试验](bistro-hybrid-shadows.md#被否决的原型与测量对照)曾遇到斑块，值得复测的条件是获得更稳定的无遮挡项或更可靠的同灯面配对。所用资料见[研究致谢 D23、D24、D31](../research-credits.md)。

本地原型、运行脚本、各段计时、原始读回和测量保留在 `target/mc-dev/lf-p0/cold/compare-filter/pt132-visibility-host`。统计与时序分析未进入产品着色器。

## NVIDIA RTXPT 背靠背对照

使用本地 RTXPT 1.9 官方积分器及选灯着色器的采集构建。记录官方编号 70–99 的 RR 前后 FP16 线性图，与 Tileink 原版 DX12 同一预热长度后的 30 张线性图对照。原生 1920×1080、DLAA、RR F、轮盘开启、1 SPP、总反弹上限 6、漫反射上限 6、全像素、5 候选、1 次可见性、无辐射度缓存和 RTXDI 复用。相机都位于 Outside，官方坐标 (-20, 1.8, 12)，面向 +X，相同动画起始时刻。保留各自材质导入、灯光估计、高亮抑制、采样序列和 RR 引导。官方最初把整数 ReSTIR 开关作为布尔值传入，退出后改用整数 0，完成全部 30 帧。设置日志随原始图保存在本地。

| 线性投影对比度 | Cycles 4096 SPP OIDN | Tileink DX12 原版 RR F | RTXPT 1.9 DX12 RR F |
| --- | ---: | ---: | ---: |
| 柱脚 | 37.8% | 15.84% | 27.90% |
| 菜单脚 | 44.6% | 6.54% | 1.25% |
| 牌下细线 | 56.6% | 50.97% | 51.31% |

官方菜单脚 RAW 平均值为 30.19%，重建后 1.25%，此处同样掉投影。柱脚 RAW 官方为 43.49%，重建后 27.90%。Tileink 这段 RAW 平均的柱脚为 2.26%，早一段 30 帧 Vulkan 读回为 44.5%。少量高亮连接能够主导这类短窗的均值，判断真实阴影应使用独立高样本 RAW 和 Cycles。石板路按同一 Hable 和 sRGB 映射比较，原版和官方的显示 RGB MAE 为 13.18 和 20.94。官方的这片石板在线性输出较暗，平均 Y 为 0.0401，Tileink 为 0.1236。石板区域的平均相邻帧亮度差除以均值，官方重建后约为 0.44%，Tileink 为 2.26%。这些是固定机位测量。

RTXPT 的编号 40–69 应用平均帧间隔为 9.42 ms，P95 为 9.95 ms。Build 与 Fill GPU 中位数为 0.76 和 4.78 ms。Tileink 上面的 9.63 ms 为离屏 GPU 整帧时间，两套采集的计时范围各自记录。官方 [NEE 候选着色](https://github.com/NVIDIA-RTX/RTXPT/blob/v.1.9.0/Rtxpt/Shaders/PathTracer/PathTracerNEE.hlsli)也用发光强度和 BSDF PDF 的便宜近似给候选打分，在胜出样本可见后提交能量反馈。[局部灯表](https://github.com/NVIDIA-RTX/RTXPT/blob/v.1.9.0/Rtxpt/Shaders/Libraries/LightsBaker/LightsBaker.hlsl)的重投影与合并有区别。官方保留更多柱脚暗部，同时仍重现菜单脚衰减。该对照还包含照明与重建输入的差异，暂无法把柱脚差距归到单个实现环节。

## 细软阴影研究

[稳定输入诊断](bistro-path-reference.md#柱脚和菜单脚的投影)用固定机位的 512 SPP RAW 颜色替换 RR F 的输入颜色，仍用原来的 1 SPP 引导。柱脚对比度从 15.3% 到 33.0%，菜单脚从 3.2% 到 45.1%。这支持把重点放在送入重建的直接光信号。这次固定预算原型的 8×8 灯组统计未能恢复几像素宽的投影。

### 优先考虑的四条路线

| 路线 | 论文证据 | Tileink 的适用条件 |
| --- | --- | --- |
| 同一灯面点的配对可见性，分离直接光重建 | Wang 等的 Eurographics 2026《Gradient-Domain ReSTIR Path Tracing》复用配对路径的像素差分以保留高频。1080p、RTX 5090 的 L2 泊松重建单独约 11 ms。Heitz、Hill 和 McGuire 的 I3D 2018 方法分解无遮挡直接光与照明加权的可见性，作者也指出可见性滤波仍可能模糊软阴影。[G-PT 论文](https://projects.shuangz.com/ReSTIR-GDPT-eg26/ReSTIR-GDPT-eg26.pdf#page=8) · [照明与阴影分解](https://research.nvidia.com/publication/2018-05_combining-analytic-direct-illumination-and-stochastic-shadows) | 最有可能沿用当前预算。对相容首交接收点关联灯面提议，各自执行原有的可见性查询，保持边际提议概率和 MIS。只有稳定的无遮挡照明可用时，独立重建其照明加权的遮挡量。之前混合管线的比值和配对滤波试验仍有斑块。局部适配需要验证同灯样本的覆盖、能量、滤波开销，以及从 RR 输入移出并在输出合成的直接光是否一致。 |
| 复用遮挡表面的首个命中点 | Jin 等的 2026 预印本将面光源的可见性积分转换到遮挡点上。Falcor、Vulkan、RTX 3080、1080p 下，阴影阶段同为 5 ms 时，BistroInterior 的四像素复用 RelMSE 为基线的 0.71 倍，八像素为 1.10 倍。2 ms 阴影预算下四像素为 0.73 倍。表 4 中四像素有偏方案的平均阴影耗时为基线的 1.226 倍。[论文第 4–7 节及附录 K](https://arxiv.org/html/2607.23122v1#S6.SS2) | 最值得研究的几何类方案。建模对象是几何遮挡点。实用版在 wave 内共享点，并近似多个接收点的第一命中相容性。遮挡足迹复杂时可能有块状或亮点。论文评估了归一化的面积光源阴影，含两盏面积灯的示例。任意纹理发光网格与完整直接光的扩展缺少相应验证。上述预算属于独立阴影阶段，不能外推为 Tileink 的帧时。 |
| 为复杂发光体预积分无遮挡照明 | Coomans 等 2026 预印本《Real-time Rendering of Pre-integrated Neural Emitters》按灯具训练可复用的照明场，把灯具内的遮挡与纹理发光包含在预测里，并以现有可见性查询和比值估计处理外部投影。作者展示每像素一条阴影射线的例子。其对照中 1080p 单项网络推理约 2.5 ms，离线时长随灯具从分钟到小时。[论文第 5–6 节及附录 B](https://arxiv.org/html/2610.06762v1) | 为第一条路线提供更稳定的无遮挡项。适合重复使用的复杂灯具资产。对临时编辑或由游戏动态生成的任意发光网格，要求逐资产训练的完整方案难以用于当前默认路径。 |
| 重分配全图路径预算并联合降噪 | Bálint 等的 SIGGRAPH 2026《Forget Superresolution, Sample Adaptively (when Path Tracing)》联合训练像素采样器和降噪器。在 0.25 SPP 全图平均预算下，作者展示了更清楚的阴影边缘和微细节。采样器与降噪器共享循环特征，使用上帧结果。[作者项目及对照](https://balint.io/fssa/) | 可为未来新的重建架构提供参考。其收益依赖有些像素花更多样本、另一些花更少样本，以及匹配的降噪训练。固定逐像素 1 SPP、只用现有一次 RR 的效果没有验证。 |

### 其他近年方案

- Junkins 等的 HPG 2026《Compatibility-Guided Neighbor Selection for ReSTIR》提出按路径兼容性选择邻居。作者在自己的 ReSTIR 配置报告 SMAPE 下降 6%–29%、时序协方差下降 22%–49%、增量耗时 2%–5%。这个思路可用于审查第一、第二条路线的邻域。当前 NEE-AT 的胜出样本与概率结构并未采用该论文的储层，不能把收益直接转移过来。[论文与作者](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/)
- Hedstrom 等的 Eurographics 2026《Stochastic Pairwise MIS for Unbiased Large-Kernel Reuse in Real Time》在 ReSTIR 中从更多邻居挑出有效样本，并控制 MIS 代价，主要帮助有效样本稀少的区域。Tokuyoshi 的 SIGGRAPH 2024《Efficient Visibility Reuse for Real-time ReSTIR》降低有偏可见性复用在阴影边缘的方差，作者指出彩色多灯边缘仍可能串色，并继承了动态灯光的阴影延迟。两者用于理解复用权衡。[随机配对 MIS](https://research.nvidia.com/labs/rtr/publication/hedstrom2026stochastic/) · [可见性复用及补充材料](https://yusuketokuyoshi.com/papers/2024/Efficient_Visibility_Reuse_for_Real-time_ReSTIR.pdf)
- Zhang 等的 Eurographics 2025《Many-Light Rendering Using ReSTIR-Sampled Shadow Maps》把高精度阴影图优先分给贡献高的灯。Chen 等 2025 年《Real-time neural soft shadow synthesis from hard shadows》从灯面多个取样点的硬阴影训练轻量网络合成软边。Jarkko Lempiäinen 的 SIGGRAPH 2025《Stochastic Tile-Based Lighting in HypeHype》将阴影从照明分离，用更稀疏的阴影图采样。它们提供了预算与滤波设计的比较，当前路径用已有光线查询，使用这些贴图方案要增加不同的生成及储存链路。[多灯阴影图](https://research.nvidia.com/labs/rtr/publication/zhang2025many-light/) · [神经软阴影](https://www.sciencedirect.com/science/article/pii/S1524070325000414) · [HypeHype 讲义](https://www.advances.realtimerendering.com/s2025/content/s2025_stb_lighting_v1.1_notes.pdf#page=33)
- NVIDIA NRD v4.18.0 的 SIGMA 提供独立阴影重建，合并多灯属近似，尤其要核对不同色光和半影的权重。Epic MegaLights 以有限射线将预算花在可能贡献的光源上，另有专门的重建。Area ReSTIR 的四维像素和镜头采样适合几何边缘、景深混叠。时空蓝噪声改善误差的时空分布。ReSTIR PT Enhanced 修改整条光路的复用。这些方法各解决不同环节，可以作为对照。[NRD](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [MegaLights](https://dev.epicgames.com/documentation/en-us/unreal-engine/megalights-in-unreal-engine) · [Area ReSTIR](https://research.nvidia.com/labs/rtr/publication/zhang2024area/) · [时空蓝噪声](https://research.nvidia.com/publication/2022-07_spatiotemporal-blue-noise-masks) · [ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/)

### 下一次实验的验收条件

先验证第一条路线的可观测性。在同一像素预算内比较独立与配对提议，记录 RAW 的直接光差分、每组灯的可见性、各接收点的概率补偿和阴影查询数。保留一次 RR F 及其自带历史。如果同灯提议稀疏、无遮挡项噪声仍主导，或局部重建改变了总光能，则按第二条路线评估显式遮挡点。任何现成着色器的复用要先查许可。

在 Bistro 外景原生 1080p、全路径、RR F、1 SPP、6 次反弹上，使用原 DX12 和 Vulkan 配置与同机位 Cycles 4096 SPP 比较。测半影宽度、横断亮度曲线、阴影暗部色偏和运动稳定性，同时分别记录 GPU 整帧、P95、显存、每像素完整路径和影线数。覆盖解析灯、纹理面灯、移动遮挡物与相机运动。测试区域仅供评分，接入条件由场景信号计算。[后续顺序试验](shadow-reconstruction-trials.md)记录了完整路径测量以及范围较小的独立验证。完整作者见[文献与署名](../research-credits.md)。
