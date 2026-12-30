# 镜中面光软阴影与粗糙玻璃的滤波输入

基线 2c3d2726。RTX 4090，原生 1920 × 1080，硬件求交，原有 Cycles 8192 SPP 降噪参考。同一场景、机位、采样序列与曝光。第 31 帧，光学深度 6，使用已有的 NRD 4.18 和 DLAA。此处记录画质，未测帧率。测试中间层只读回。

## 镜中窄阴影

textured_mesh_light 的镜中地面存在真实的横向软阴影。对镜中地面作逐行横向中位数，行范围 807 至 897，横向范围 520 至 856。用阴影两侧的均值减去最低处。原始镜面层的阴影中心在 y = 853，和 Cycles 一致。相同 DX12 帧的线性对比在 REBLUR 前为 0.01400，REBLUR 后为 0.00649，DLAA 后为 0.00643。显示空间的当前结果为 4.62 个 8 位码值，Cycles 为 25.82。

该接收面在相机光路末端直接连灯，后续 BSDF 射线不会填充用于滤波的 guide_distance。阴影统计区中这个距离全部为 65504，而镜中接收面的虚拟视深中位数为 6.92。保留镜中接收面的实际量。遮挡样本用最近遮挡距离，无遮挡用光源距离。只在两种能见度查询共享不透明域时启用。已知样本被遮挡时，增加一次最近命中查询来取引导距离。

场景含有贴图发光网格，且光路终止于镜中漫反射面时，按发光贴图、近场几何和接收面响应合成未遮挡目标值，重采样已有直接光配置给出的候选。默认 4 个候选。一个候选仍按原分布处理。每个候选带自己的光源和立体角概率，将候选目标权重的均值除以最终目标值。只给选出的候选做直接光可见性。保留已有的确定性点光分量、镜面运动和历史测试。未使用跨帧蓄水池。

重采样和距离引导的同帧读回中，最近命中距离中位数为 2.36，阴影中心仍在 y = 853。线性对比为 0.03336 → 0.01724 → 0.01694（镜面输入、REBLUR、DLAA）。滤波仍抬高阴影中心并压低两侧亮部。两侧在原始镜面层的平均亮度已低于 Cycles，当前结果只有参考显示对比度的一半。过宽的候选范围曾让无贴图发光源的移动镜面在 Vulkan 上从 1.648 回退到 1.773 RGB MAE。限定到实际纹理化发光网格后，不含贴图发光网格的场景保留原选灯方式。
## 液态玻璃的细颗粒

H50 已消除主背景统计区的孤立强亮点。DX12 同帧线性读回，背景的四邻域高通均值在透射滤波前为 0.06541，之后为 0.00124。反射输入为 0.00034。白球对应的透射值为 0.18510 和 0.01270。细颗粒来自透射光照采样。

第一候选把均匀天空反射单独合成，并把匹配的漫反射透射直接按宽漫射瓣送进 REBLUR。白球高通残差达到 0.253，球边和墙纹被滤糊。整图 RGB MAE 从 1.733 上升至 3.536。撤除。第二候选限制到 3×3，并把分层数据从首段改为实际漫反射命中距离。它让毛玻璃的整图误差从 2.549 上升至 2.863。保留原来的分层距离。

最终用已有分层距离与漫反射支持筛选 3×3 邻域，用透射重建信号的辐射比降低未解析边界处的交叉影响。条件包括有分层透射和仅有均匀天空反射。局部后处理在原来的合成阶段执行，保留原 REBLUR 命中距离、粗糙度、追踪样本数和历史长度。

## 参考资料

- NVIDIA RTX 团队，NRD v4.18.0，[输入距离与 PSR 约定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#input-signal)。镜中接收点后的直接光应使用遮挡或光源距离。沿用现有 NRD SDK。
- Alexey Panteleev，NVIDIA，2020，[Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)。复查镜后第一个有效接收点的虚拟 G-Buffer。复用现有 PSR。
- Michael Mara、Morgan McGuire、Benedikt Bitterli、Wojciech Jarosz，2017，[An Efficient Denoising Algorithm for Global Illumination](https://research.nvidia.com/publication/2017-07_An-Efficient-Denoising)。参考按传输分量分配重建。候选的信号分类独立实现。
- Christoph Schied 等，2017，[Spatiotemporal Variance-Guided Filtering](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/)。背景资料。检查残余光照的空间结构，沿用现有时空重建。
- Nikolai Hofmann、Jon Hasselgren、Petrik Clarberg、Jacob Munkberg，2021，[Interactive Path Tracing and Reconstruction of Sparse Volumes](https://research.nvidia.com/labs/rtr/publication/hofmann2021volumerecon/)。用于对照信号和引导量如何对应。没有引入体积重建。
- NVIDIA Applied Deep Learning Research，[DLSS 4](https://research.nvidia.com/labs/adlr/projects/dlss4/)。核对降噪后的超分和抗锯齿位置，实际判定来自同帧读回。
- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz，2020，[Spatiotemporal Reservoir Resampling for Real-Time Ray Tracing with Dynamic Direct Lighting](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)。只使用初始 RIS 的候选权重和可见性顺序，独立实现于已有镜面接收面着色函数。

## 双后端验证

| 场景与指标 | DX12 | Vulkan |
| --- | ---: | ---: |
| textured_mesh_light，暗线显示对比度 | 4.622 → 12.987 | 4.614 → 12.987 |
| textured_mesh_light，暗线邻域 RGB MAE | 12.665 → 12.381 | 12.660 → 12.383 |
| textured_mesh_light，整图 RGB MAE | 1.391 → 1.379 | 1.401 → 1.349 |
| vitrine_liquid_glass，白球相邻残差 | 1.291 → 0.459 | 1.288 → 0.458 |
| vitrine_liquid_glass，墙面相邻残差 | 0.345 → 0.296 | 0.345 → 0.296 |
| vitrine_liquid_glass，墙面独立亮点 | 0 → 0 | 0 → 0 |
| vitrine_liquid_glass，高对比轮廓 RGB MAE | 11.041 → 11.036 | 11.087 → 11.078 |
| vitrine_liquid_glass，整图 RGB MAE | 1.733 → 1.650 | 1.727 → 1.655 |
| mirror_object_end，整图 RGB MAE | 1.648 → 1.587 | 1.648 → 1.587 |

对比度、绝对误差和相邻残差都用显示图的 8 位码值。墙面点计数沿用 H50 的区域和阈值。Cycles 的暗线对比度为 25.822，白球残差为 0.253。硬件路径的目标场景有改善，实际软阴影和细颗粒仍与参考有差距。毛玻璃、水柜和双层介质在候选采集中作为对照。两端的最终采集重新检查了静态暗线、液态玻璃和移动镜面，更新了这三例快照。

额外运行现有 `hybrid_mirror_lights_a_diffuse_receiver_from_a_small_mesh`。DX12 系统运行时 616 的 Software 分支在基线 2c3d2726 与候选中均为 `0 vs 0.1733544`，是已有的间接镜面照明检查失败。原有判分保持。
