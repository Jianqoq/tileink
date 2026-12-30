# 清玻璃移动接缝与阴影

## 场景

基线 `0054d628`，RTX 4090，DX12 Agility 620 与 Vulkan。使用 `vitrine_clear_motion` 原生 1920 × 1080 快照，硬件求交、六次光学事件、NRD REBLUR 与 DLAA，保留相同的曝光和显示变换。预热 30 帧后，相机横移并前移，红球同时移动，白球和蓝球静止。参考使用已有同一到达姿态的 Cycles 8192 SPP 降噪 PNG。

## 拆分观察

- 保留原有 jitter、REBLUR 与时序，在 DLAA 前读回合成。接缝在五条横向裁区的最大亮度梯度行分别是 814、811、811、810、811，与 Cycles 一致。DLAA 后是 808、806、806、810、806。计算取每条裁区内各列最强正梯度的中位行。裁区为 x=120–179、520–604、610–656、940–998、1335–1429，搜索 y=793–829。Cycles 中接缝本身在画面上有数像素的起伏。
- 分别读回玻璃正面反射与确定性透射、未滤波的随机透射、REBLUR 后的合成。白球旁 x=932–964、y=810–822 的确定性光学层接近均匀的 7.67 显示码值。宽的亮边出现在含随机照明的合成和最终重建中。个别细线也存在于合成输入，因此最大梯度只描述占主导的接缝。
- 红球下 x=261–364、y=840–858 的平均 RGB 码值为 Cycles 111.52、DX12 77.42、Vulkan 77.36。DX12 在 DLAA 前已经是 79.36。用相同到达相机和球位置预热完整历史后平均为 110.35。只移动相机、红球固定在到达姿态时为 110.54。运动球的地面阴影有照明历史滞后。接收面的几何运动无法直接描述遮挡物移动造成的照明变化。

## 候选结果

- 把主要透射贡献的虚像深度与运动同时交给外部重建。在原有光学和降噪预算下，DX12 移动整图显示 RGB MAE 从 3.412 变为 3.435，五个接缝行误差没有改善。作为对照保留。
- 试图令 PSR 重放仅改变投影深度的齐次增量，误把已有带远平面编码的 `ray_basis` 当成普通逆矩阵。GPU 读回显示静态样本中 99.86% 的虚像引导被判为无效运动。实际收敛初值在横向聚集于画面中心，随后旧帧平面求解将位置推到边界外。该试验的 DX12 移动 RGB MAE 从 3.412 变为 4.491，地面与球面的颗粒增加。保留原始的齐次远点投影。
- 在上一个试验引导上补 NRD 2.5D 深度差。DX12 RGB MAE 为 4.173，接缝仍错位。使用临时本机桥接库，仅为验证 SDK 输入约定。此结果受上一个试验的重放错误影响，不能用来评价有效接收面运动时的 2.5D 效果。

- 对所有有效 PSR 像素无条件送虚像引导，整图 RGB MAE 为 3.441，接缝没有对齐。在原始 PSR 实现中，有深度的像素在静态展柜均有有效运动，采样中的运动幅度接近零。移动展柜有效率约 99.61%。先前的无效运动结果只属于被撤回的投影试验。
- 在原生分辨率限制 DLAA 输出颜色到当前合成的 3×3 邻域。全邻域与虚像深度／法线一致邻域的整图 MAE 分别为 3.393、3.417，仍未纠正主接缝。两种方案均只使用当前帧。后者把四个接缝裁区向参考的反方向推了 1 至 6 像素。
- 使用现成 TSR 做对照时，DX12 和 Vulkan 的五个接缝行位置均为 808、811、811、810、811。红球阴影的同一裁区仍分别是 79.37、79.36。该对照表明接缝在最终抗锯齿阶段对历史处理敏感，运动阴影则在更早的光学滤波内已经发生。恢复默认渲染器和已有快照。对照图保存于本地 `artifact/vitrine-line/evidence.png`。未测性能。
- DLSS 官方允许通过 BiasCurrentColor 在确有问题的像素减少历史颜色影响。当前测量没有给出可通用生成该标记的判据，本轮只核对了接口，没有使用。动态阴影需要能跟踪遮挡或辨认照明变化的信号，仅交换接收面运动或终端抗锯齿无法补齐。

## 来源与署名

- Matt Pharr、Wenzel Jakob、Greg Humphreys，PBRT 第四版，2023。复核固定屏幕坐标投影的齐次计算。Tileink 的光线矩阵额外编码远平面齐次项。 [Projective Camera Models](https://pbr-book.org/4ed/Cameras_and_Film/Projective_Camera_Models)
- Alexey Panteleev，NVIDIA，2020。核对 PSR 接收面及单一重建引导的限制。沿用已有折射路径的独立实现。 [Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)
- NVIDIA DLSS 与 Streamline 团队，2025，DLSS 编程指南第 3.6、3.7 节与 BiasCurrentColor 部分及 Streamline 2.4 检查表。核对归一化运动的方向、jitter 参数和按可见信号提供运动的约定。RR 独立镜面运动仅作为背景。 [DLSS 编程指南](https://raw.githubusercontent.com/NVIDIA/DLSS/d489595a8c5cb19c7a8d770b0cb5bc198cc99018/doc/DLSS_Programming_Guide_Release.pdf) · [Streamline 接入检查表](https://developer.nvidia.com/rtx/streamline/get-started) · [DLSS 4 接入说明](https://developer.nvidia.com/blog/how-to-integrate-nvidia-dlss-4-into-your-game-with-nvidia-streamline/) · [DLSS Ray Reconstruction 指南](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS_RR.md)
- AMD，FidelityFX SDK FSR 3.1.4。对照加权当前颜色及半透明信号的引导。 [Super Resolution Upscaler](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/super-resolution-upscaler/)
- NVIDIA RTX 团队，NRD 4.18.0 与 RTXDI。核对二维运动、2.5D 深度差、历史可信度和阴影随遮挡物移动时的滞后。读回与临时桥接是本地实现。 [NRD 接入手册](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [NRDSettings.h](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h) · [Computing Denoiser Confidence Inputs using RTXDI](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Confidence.md)
- Zheng Zeng、Shiqiu Liu、Jinglei Yang、Lu Wang、Ling-Qi Yan，2021。参考跟踪实际阴影遮挡物与跟踪静态接收面的区别。 [Temporally Reliable Motion Vectors for Real-time Ray Tracing](https://doi.org/10.1111/cgf.142616)
- Brian Karis，Epic Games，2014。查阅以当前邻域限制历史颜色的做法。Lei Yang、Shiqiu Liu、Marco Salvi，2020。核对重投影后的邻域验证及其对亮度、边缘偏差的取舍。两种筛选范围均独立实现并仅用于对照。 [High-Quality Temporal Supersampling](https://www.advances.realtimerendering.com/s2014/index.html) · [A Survey of Temporal Antialiasing Techniques](https://research.nvidia.com/labs/rtr/publication/yang2020survey/)
