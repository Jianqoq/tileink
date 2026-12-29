# 混合光追日光阴影

## 根因

基线为 `597fbafd`。在 `atmosphere_day` 中，内置日光把高亮太阳盘与天光烘焙进同一张环境图。首交 ReSTIR DI 用未遮挡贡献重采样，再对选中的方向做可见性查询。固定机位 32 帧的阴影内部，约 72% 的选中方向来自太阳盘，全部被挡住。约 75% 的样本因此没有直接光，其余样本贡献天光。探针间接光约占该区域最终亮度的 0.7%。诊断中关闭间接光，原来的块状亮度分布几乎完全保留。

RELAX 将高频变化降下来，但混合信号没有提供独立的太阳半影。DX12 诊断中原始阴影边缘为 1.92 像素宽，经过 RELAX 达到 21.74 像素。仅关闭时间复用能降低阴影内的块状起伏，宽度仍为 19.71 像素。这里使用 192 帧均值，期间保持场景、采样预算和其他设置一致。

## 方案

- [日光烘焙](../../../src/native/scene3d/sampling/scene/environment/daylight.rs)保留原始完整环境。额外记录太阳盘朝向、角半径、积分后的 RGB 法向辐照度，以及加太阳之前受影响的几行天光。
- 使用默认主灯选择且无解析方向光时，若内置太阳盘完整位于大气地平线上方，首交可将其作为单灯评估半影。沿用内置日光的临边亮度分布，按法向辐照度归一。可用的 SIGMA 接收该灯的可见性，启用的接触阴影只补充同一盏灯。RELAX 处理其余随机的直接漫反射。
- 首交环境采样从缓存的天光分布取方向。保留其他灯的相对权重，按剩余天光能量与灯光权重重新归一 ReSTIR 初始选灯概率。背景、探针和光学续段继续使用完整环境。首交由光学路径估计的高光只从完整环境取得日光，防止重复加太阳盘。
- 手动方向光保持优先级。关闭主灯、带自定义天空材质、太阳盘部分被地平线截断，以及不含日光元数据的 HDRI 沿用环境采样。独立太阳盘使用整盘积分后的 RGB 色度。盘内随高度的微小色度变化继续由原环境表示。

启用时为可受光的首交增加一次单灯可见性查询，遮挡时可查询遮挡距离。滤波配置决定是否运行 SIGMA。2048 × 1024 日光环境的额外常驻采样表为约 34 MiB，按需建表并复用。成本以实际新增阶段和资源为依据，本轮没有测帧时。

## 同机位画质验证

RTX 4090，原生 1920 × 1080，硬件求交，六次光学反弹上限，默认四个首交候选，SIGMA、RELAX、REBLUR 和不超分的 DLAA。基线没有可供 SIGMA 处理的方向光。PNG 比较使用相同的显示转换及原 Cycles 8192 SPP 降噪参考。各数值为 8 位 RGB 逐通道绝对误差平均值。DX12 快照加载 Agility SDK 620。

| 场景 | DX12 全图 | Vulkan 全图 |
| --- | ---: | ---: |
| `atmosphere_day` | 1.7692 → 1.5338 | 1.7678 → 1.5374 |
| `atmosphere_haze` | 1.2032 → 1.0652 | 1.2028 → 1.0620 |
| `atmosphere_horizon` | 1.0041 → 0.9295 | 1.0037 → 0.9325 |

`atmosphere_day` 中球左侧的阴影内部（x 100–459，y 802–841）与 Cycles 的误差从 5.8555 降至 1.6212（DX12），从 6.0216 降至 1.6499（Vulkan）。将日光对照页的较大裁区（x 24–1053，y 738–891）套到 `atmosphere_horizon`，该区域误差略增（DX12 1.9913 → 2.0506，Vulkan 1.9782 → 2.0413）。这组坐标在地平线场景中并不覆盖同一种阴影。

关闭最终 AA 的定机位诊断使用 192 帧。DX12 基线和候选都加载系统 SDK 616。阴影内的亮度先分成 8 × 8 像素块，再减去同一行临近七块的均值，以得到空间起伏 RMS。将 x 100–459 分成 18 段，使用平均亮度的 90% 到 10% 过渡区测量边缘宽度。

| DX12 `atmosphere_day` 直接光 | 块状亮度起伏 RMS | 边缘宽度中位数 |
| --- | ---: | ---: |
| 关闭降噪 | 0.060254 → 0.011993 | 1.919 → 1.738 px |
| 可用的单灯及漫反射降噪 | 0.002988 → 0.000474 | 21.744 → 2.340 px |

两端相同长度的 16 帧带 DLAA 对比，边缘宽度为 DX12 24.05 → 2.53 px，Vulkan 24.00 → 2.53 px。固定机位的比较不覆盖运动稳定性。

[小场景回归](../../../tests/sampling_query/hybrid.rs)验证太阳被完全挡住时仍能直接采到天光，无遮挡时与原完整环境的平均能量一致，有其他发光体时仍保持采样概率校正，并检查手动主灯优先级、镜面和背景保留太阳。DX12 和 Vulkan 各通过三项相关 GPU 检查。CPU 日盘测试覆盖积分、经线接缝、天顶与日盘跨大气地平线。DX12 的日光全路径 1 SPP 和 4 SPP 快照与基线 PNG 逐字节一致。

## 研究与致谢

- Lukáš Hošek、Alexander Wilkie，2012，*An Analytic Model for Full Spectral Sky-Dome Radiance*，以及 2013 年的 *Adding a Solar-Radiance Function to the Hošek-Wilkie Skylight Model*。核对太阳盘、天空和临边分布是不同组成。Tileink 沿用 D96 的现有辐射数据，没有替换大气模型。 [作者项目](https://cgg.mff.cuni.cz/projects/SkylightModelling/) · [太阳辐射论文](https://ieeexplore.ieee.org/abstract/document/6459496)
- Blender 基金会的 Cycles，2026 年 12 月查阅。有限太阳角域与背景采样的混合给出参考。未移植 Cycles 的选向混合，首交采用各自评估太阳与天光的方式。 [Light Manager](https://github.com/blender/blender/blob/main/intern/cycles/scene/light.cpp) · [Background sampler](https://github.com/blender/blender/blob/main/intern/cycles/kernel/light/background.h)
- Mitsuba 3 团队，2026 年 12 月查阅。核对显式分出的太阳盘和穹顶，以及方向概率与光源贡献一致的要求。 [Sun and sky emitter](https://mitsuba.readthedocs.io/en/stable/src/generated/plugins_emitters.html#sun-and-sky-emitter-sunsky)
- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，*Physically Based Rendering, 4th ed.*。复查环境图采样的立体角密度和独立成分的概率归一。 [Infinite Area Lights](https://pbr-book.org/4ed/Light_Sources/Infinite_Area_Lights)
- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz，2020，*Spatiotemporal Reservoir Resampling for Real-Time Ray Tracing with Dynamic Direct Lighting*。论文和 NVIDIA RTXDI 供核对储备池初始概率和最终可见性。保留现有重采样。 [ReSTIR DI 论文](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [NVIDIA RTXDI](https://github.com/NVIDIA-RTX/RTXDI)
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026，*Split Radiance Cascades*，以及 Jack Tollenaar 的实现讲解。诊断时参考级联合并与下采样的限制，并在同一机位隔离间接光验证其影响。保留现有级联。 [论文](https://arxiv.org/abs/2607.20384) · [Split RC 讲解](https://www.jacktollenaar.top/articles/split-rc.html)
- NVIDIA RTX 团队，NRD 4.18.0。依据独立单灯半影与辐射信号的输入契约，复用本地可选的 SDK 接口。 [集成说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [信号描述](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDDescs.h) · [前端打包](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/Include/NRD.hlsli)

本次分解与采样权重独立实现，复用了 Tileink 的单灯光路与既有日光烘焙。套件中原始 Cycles 图继续作为固定参考。研究索引见 [H1、H6、H7、H13、H18、H30 与 D96](../research-credits.md)。
