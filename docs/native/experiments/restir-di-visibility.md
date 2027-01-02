# ReSTIR DI 初始遮挡和复用校正

在 `78343a40e` 的隔离 Tileink 源码上复用 [`near_mesh_light_occlusion`](lumenfold-hybrid-noise.md#网格灯固定机位离屏复现)。这次用 Vulkan RTX 4090（621.47）在 1920×1080 固定机位离屏运行。常量天空、四个初始候选、以初始候选数八倍为限的历史 `M`、四个空间邻居、12 像素半径、ReSTIR GI、NRD 和 DLAA 一致。沿用该用例的 Cycles 8192 SPP 参考。场景中的所有物体静止，历史接收点从其储样所属帧保存，校正使用同一静态加速结构。

| 版本 | 初始胜出样本查挡 | 时域与空间复用校正 |
| --- | --- | --- |
| 原版 | 无 | 沿用 Tileink 原权重 |
| 初始检查 | 真实查询，挡住时清除样本和权重，保留候选数 | 沿用 Tileink 原权重 |
| Basic | 同上 | 在接收点重新评分，再用参与复用的表面上对同一胜者的目标值进行归一化 |
| 可见性校正 | 同上 | 在 Basic 上加入供样表面的真实可见性。当前像素的真实遮挡仍由最终着色阶段判断 |

归一化使用胜出供样表面的目标值除以每个参与表面的候选数与该表面目标值的乘积之和。RTXPT 的最终遮挡反馈剔除和时域可见性快捷路径不进入这项实验。四个版本共用当前 Tileink 的候选生成、光源表示与最终着色。版本间的差值用于隔离初始检查、重算目标及额外可见性校正的影响。

画质采集在固定预热后读取 48 张 1080p PNG 及直射、间接和漫射 REBLUR 输出。对红墙和木台各取固定裁区，按 8×8 块统计相邻帧亮度差的 P95 和去掉各块时间均值后的 RMS。768 帧的主灯直射均值在同一裁区每隔八像素读取，独立参考对近灯的全部 12 个三角形直接做分层面积积分，每个三角形在 32 帧分别取 8 个样本，沿用真实材质与遮挡。用每 128 帧的块均值估计直射均值的不确定性。

阴影射线计数按全屏分开记录初始、时域、空间和最终着色阶段。GPU 时间另关图像、均值和计数读回，以正序和逆序各取每版本 90 帧，帧时取 GPU 提交区间之和。阶段耗时取几何及初始储样、直接光组的着色器区间。各版本保留额外的实验储样容量，阶段时间只比较同一隔离构建。

## 画质与能量

| 版本 | 成片相邻帧 P95（红墙 / 木台） | 原始直射块 RMS（红墙 / 木台） | 漫射 REBLUR 输出块 RMS（红墙 / 木台） |
| --- | ---: | ---: | ---: |
| 原版 | 0.0957 / 0.2555 | 0.1820 / 0.3589 | 0.00666 / 0.01540 |
| 初始检查 | 0.0824 / 0.2020 | 0.0546 / 0.1071 | 0.00625 / 0.01167 |
| Basic | 0.0825 / 0.2053 | 0.0547 / 0.1087 | 0.00621 / 0.01220 |
| 可见性校正 | 0.0812 / 0.2141 | 0.0549 / 0.1155 | 0.00623 / 0.01299 |

成片 P95 用显示 RGB8 亮度，另外两列用同一线性亮度定义。初始检查将原始直射的块波动降低约 70%，成片的红墙和木台降低约 14% 和 21%。加入真实可见性后，相对 Basic 红墙成片 P95 下降约 2%，木台增加约 4%。主要波动改善来自提前检查。

独立面积参考为红墙 0.371202、木台 0.532459。下表是各版本 768 帧主灯漫射直射相对该参考的差异，括号内为约 95% 区间，包含面积参考的采样误差。

| 版本 | 红墙均值差 | 木台均值差 |
| --- | ---: | ---: |
| 原版 | +0.15%（−3.66% 至 +3.96%） | −0.49%（−7.61% 至 +6.62%） |
| 初始检查 | −0.68%（−1.73% 至 +0.36%） | −4.35%（−6.76% 至 −1.94%） |
| Basic | −0.75%（−1.90% 至 +0.40%） | −3.86%（−6.63% 至 −1.10%） |
| 可见性校正 | −0.56%（−1.75% 至 +0.62%） | −0.89%（−3.80% 至 +2.01%） |

只做初始检查时，木台变暗超过采集不确定性。加入真实可见性校正后，木台回到面积参考附近，这次没有检出均值偏差。这个结果只覆盖固定机位的小场景，尤其不能作为游戏级无偏保证。

## 阴影查询和 GPU 时间

查询数为三个全屏帧的平均，单位为每帧百万条直接光阴影查询。每列统计相应阶段实际执行的连接测试。

| 版本 | 初始 | 时域校正 | 空间校正 | 最终 | 总计 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 原版 | 0 | 0 | 0 | 1.738 | 1.738 |
| 初始检查 | 1.682 | 0 | 0 | 1.734 | 3.416 |
| Basic | 1.682 | 0 | 0 | 1.734 | 3.416 |
| 可见性校正 | 1.682 | 1.708 | 6.782 | 1.733 | 11.905 |

| 版本 | 整帧 GPU 均值 ms | 整帧 P95 ms | 几何及初始储样均值 ms | 直接光均值 ms |
| --- | ---: | ---: | ---: | ---: |
| 原版 | 5.143 | 5.641 | 0.455 | 0.441 |
| 初始检查 | 5.154 | 5.666 | 0.497 | 0.423 |
| Basic | 5.890 | 6.373 | 0.638 | 1.063 |
| 可见性校正 | 6.158 | 6.602 | 0.690 | 1.206 |

初始检查相对原版净增约 168 万条查询，每帧几何及初始储样组增加 0.043 ms，两个相关组净增 0.025 ms。整帧均值只增 0.011 ms，两轮对照中方向不同。真实可见性相对 Basic 净增约 849 万条查询，每帧两组增加 0.196 ms、整帧均值增加 0.268 ms。整套校正相对原版增加 1.015 ms。Basic 的两组增加约 0.781 ms，额外工作为重新求目标值、记录供样面并归一化。这些时间来自简单几何，不能外推到高遮挡复杂场景。

初始检查确实缓解斑块，但木台的能量偏低。真实可见性恢复了这项能量，附加查询多，对成片闪斑的增量收益有限。保留为隔离实验。四组连续帧、射线计数、逐帧时间、逐三角形积分和复现脚本在本机 `artifact/restir-di-visibility`，其中 `review.html` 可同步播放四组画面，`results.json` 包含分项读数。采集均为离屏 Vulkan。

## 网格灯闪斑研究

分通道读回里，常量天空小场景木台的直射块 RMS 为 0.359，间接为 0.018。抽中近灯后，红墙和木台对灯面实际可见的连接约为 34% 和 23%。这两个事实分别指向低可见率下的高方差，以及复用把少数亮样本的误差传播到邻域的风险。改变 RR 的引导或储样顺序能缓解部分波动，目前没有方案在这两个接收面同时消斑并验证直射能量和成本。 [分通道读回](lumenfold-hybrid-noise.md#网格灯固定机位离屏复现) · [RR 两轮试验](hybrid-ray-reconstruction.md#restir-di-时空复用扰动)

| 研究 | 机制与 Tileink 试验状态 |
| --- | --- |
| NVIDIA RTX 团队，2026，[Real-Time Path Tracing in Games §10](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md#10-denoising-and-ray-reconstruction) | RR 前扰动历史与邻居选择，减少结构化误差。已在 RR 原型同场景测试。木台帧间 P95 降约 20%，红墙基本持平。 |
| Orion Junkins、Markus Kettunen、Daqi Lin、Ravi Ramamoorthi、Chris Wyman，HPG 2026，[Compatibility-Guided Neighbor Selection for ReSTIR](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/) | 按光路相容性选择供样邻居，兼顾方差和相关性。论文测试中时序协方差低 22%–49%，增量成本 2%–5%。固定几何阈值方案与后续的 32 选 4 加权试验均有木台回退。 [几何阈值试验](lumenfold-hybrid-noise.md#restir-di-网格灯面几何复用检查) · [RR 小场景试验](hybrid-ray-reconstruction.md#相容邻居和灯面储样变异) |
| Rohan Sawhney、Daqi Lin、Markus Kettunen、Benedikt Bitterli、Ravi Ramamoorthi、Chris Wyman、Matt Pharr，TOG 2024，[Decorrelating ReSTIR Samplers via MCMC Mutations](https://research.nvidia.com/labs/prl/publication/sawhney2024decorrelating/) | 时间重采样后、空间重采样前，按目标分布和 Metropolis–Hastings 接受率扰动实际储样。作者报告单次变异即可降低短程关联。Tileink 后续按实际灯面 UV 做一次变异，RR 的木台波动 P95 降 22%，红墙基本持平。 [同灯小场景试验](hybrid-ray-reconstruction.md#相容邻居和灯面储样变异) |
| Christoph Peters，SIGGRAPH 2021，[BRDF Importance Sampling for Polygonal Lights](https://www.momentsingraphics.de/Siggraph2021.html) | 漫射时直接从灯的投影立体角采样，减少近处灯面不同位置的权重差异。作者仍指出半影中有能见性方差。Tileink 试过用投影固角代理对面积样本重打分、同三角形配对及跨面配对，结果区域间有得有失；其完整灯面采样方案未在本场景测试。 [近场试验](lumenfold-hybrid-noise.md#红墙灯笼的近场选样试验) · [跨面试验](lumenfold-hybrid-noise.md#灯笼的跨灯面分层试验) |
| Jakub Bokšanský、Daniel Meister，JCGT 2025，[Neural Visibility Cache for Real-Time Light Sampling](https://jcgt.org/published/0014/02/01/) | 用历史测得的可见性引导候选，保留概率支持和实际着色的可见性验证。作者的网络按灯或灯簇预测平均可见性。若区分同一网格灯内可见与遮挡的灯面，还需验证更细的提议粒度。Tileink 已测过初始胜者真实查挡和供样点可见性校正，尚未测过这种可见性引导。 |
| Eric Heitz、Stephen Hill、Morgan McGuire，I3D 2018，[Combining Analytic Direct Illumination and Stochastic Shadows](https://research.nvidia.com/publication/2018-05_combining-analytic-direct-illumination-and-stochastic-shadows) | 将稳定的无遮挡照明与照明加权的可见性比值分开。Tileink 在 Bistro 全路径测试过局部配对加独立重建原型，柱脚和帧间波动退步；小面灯的无遮挡积分只在受控夹具验证。当前网格灯小场景尚未做该论文的完整估计。 [旧试验](shadow-reconstruction-trials.md) |

本次也对照了两种需要改变更大范围采样架构的方案。Addis Dittebrandt、Vincent Schüßler、Johannes Hanika、Sebastian Herholz、Carsten Dachsbacher（2023）的随机方向混合模型直接改变候选分布、用随机 MIS 保持估计，未在 Tileink 测试。Markus Kettunen、Daqi Lin、Ravi Ramamoorthi、Chris Wyman（2023）的 Conditional ReSTIR 在完整路径内推迟复用以缓解斑块，主要针对复用后的间接路径，对本例近场直接光的落地成本更高。两项只作背景对照。 [Markov Chain Mixture Models](https://doi.org/10.1111/cgf.14881) · [Conditional ReSTIR](https://research.nvidia.com/labs/rtr/publication/kettunen2023conditional/)

按顺序验证了相容邻居选择和一次实际灯面储样变异，分别记录成片红墙、木台的帧间波动、原始直射块协方差与方差，并以原灯面面积积分核对均值。两项都还有残余斑，需要后续评估能区分灯面块、保留概率支持的可见性提议。论文报告的收益和耗时与上述 Tileink 配对短测分开记录。 [验证结果](hybrid-ray-reconstruction.md#相容邻居和灯面储样变异)

## 研究和署名

- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz（2020）的《Spatiotemporal Reservoir Resampling for Real-time Ray Tracing with Dynamic Direct Lighting》，用于核对无遮挡目标、最终可见性与 Algorithm 6 的 MIS 归一化。 [原论文](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct)
- Chris Wyman、Markus Kettunen、Daqi Lin、Benedikt Bitterli、Cem Yuksel、Wojciech Jarosz、Pawel Kozlowski、Giovanni De Francesco（SIGGRAPH 2023，笔记更新于 2024）的《A Gentle Introduction to ReSTIR》，用于核对供样权重和参与表面的归一化。 [课程和笔记](https://intro-to-restir.cwyman.org/)
- NVIDIA RTX 团队（主线查阅于 2026-12）的《RTXPT Intro Sample, Step 8 — ReSTIR DI》、RTXDI 的置信度说明及时空重采样的接口语义，用于区分初始胜者剔除、Basic 和真实遮挡修正，并判断额外查询的边界。实验按发表的算法与接口描述独立实现，复用 Tileink 的规范灯面样本和求交。 [RTXPT Step 8](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-8.md) · [RTXDI Confidence](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Confidence.md) · [空间校正接口](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/main/Include/Rtxdi/DI/SpatialResampling.hlsli) · [时域校正接口](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/main/Include/Rtxdi/DI/TemporalResampling.hlsli)
