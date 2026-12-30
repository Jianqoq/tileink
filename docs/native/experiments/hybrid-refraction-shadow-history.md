# 清玻璃光路边界与移动遮挡

继续 [H38 的清玻璃诊断](hybrid-vitrine-display-guides.md)。对照 `0054d628`，RTX 4090，原生 1920 × 1080，硬件求交，六次光学事件，一次光学 REBLUR 与 DLAA。DX12 使用 Agility 620。沿用相机、运动、曝光和已有的 Cycles 8192 SPP 降噪参考。指标采用统一显示变换后的 8 位 RGB 值。未测性能。

## 归因

逐行读回显示先前的最大亮度梯度漏掉了第二条边。以 x=520–604 为例，背景约为 33，Cycles 的窄条约为 47–52，前侧底板约为 113。原版 REBLUR 后的窄条达 89–91，介质交界有一行随后跌至 38。DLAA 把这一行与一路偏亮的窄边一起重建，视觉上更像接缝移到了窄条的外缘。分离的确定性光学层保持低亮度。窄条紧邻的两个漫反射接收处的虚像法线和深度连续，但光路进入接收面前跨越的介质有变化。切换后的滤波需保留这一边界。

另行检查运动遮挡影响。红球变换后，同一接收点几何运动不足以说明到所采光源的可见性仍然相同。以光学次级着色正在使用的阴影线段检查移动遮挡体的前后包围盒。当所采光路可能受影响时降低光学重建的历史可信度。空间扩展只限相邻且几何、介质一致的折射引导。已编译对应功能的可选 NRD 桥支持 `IN_SPEC_CONFIDENCE`。老桥复用已有的无效运动标记。复用原有的跨帧像素历史和阴影查询，只调用一次光学 REBLUR。包围盒是保守判据，覆盖范围可能大于真实阴影变化。

## 对照与选择

- 将几何判据生成的标记送 DLAA 的 `BiasCurrentColor`，再用整屏标记作对照。整图 MAE 分别为 3.443 与 3.448，五个接缝测点均未对齐。这个 SDK 接入试验未保留。
- 用两层运动差标记局部当帧覆盖。在当帧标记的图里，约 70.4% 的屏幕像素被触及，标记却漏过窄条的介质交界，因为交界那一行没有有效折射引导。用同一连续玻璃两侧的冲突运动补足，再限制到接收面不连续的邻域。
- 在没有介质类别的短测中，使用保守遮挡体包围盒和旧运行库的无效运动，红球下裁区平均值由 77.42 变成 114.29，ROI MAE 由 23.38 变成 10.21。启用 SDK 可信度后，平均值是 109.02，ROI MAE 8.13。参考平均值 111.52。
- 将光学接收点分成进入介质和退出介质两类，供同一次 REBLUR 的材质 ID 边缘停止条件使用。DLAA 保留单次调用。在同一块清玻璃内遇到相邻光路不一致、历史偏移大于亚像素覆盖时，合成使用当前帧的覆盖。折射稳定或普通几何区域保留 DLAA 的重建。


## 双后端验证

| 1080p 对照指标 | DX12 | Vulkan |
| --- | ---: | ---: |
| 移动展柜整图 MAE | 3.412 → 3.042 | 3.402 → 3.041 |
| 红球阴影裁区 MAE，x=230–379，y=835–879 | 23.38 → 6.93 | 23.40 → 6.96 |
| 阴影内显示值，x=261–364，y=840–858 | 77.42 → 109.43 | 77.36 → 109.42 |
| 五处接缝最大偏移 | 6 → 0 像素 | 6 → 0 像素 |
| 静止清玻璃整图 MAE | 2.690 → 2.603 | 2.690 → 2.600 |
| 穿入水体整图 MAE | 1.605 → 1.628 | 1.591 → 1.615 |
| 磨砂展柜整图 MAE | 4.070 → 4.081 | 4.074 → 4.081 |

两端最终的五处主接缝行均为 814、811、811、810、811，与参考一致。红球下的软阴影仍可见，移动前留下的深色斑大幅减弱。窄条本身仍比 Cycles 暗，接缝还有亚像素覆盖差。裁切对照保存于本地 `artifact/vitrine-line/H39/comparison.png`。原有 Cycles PNG 未重做。

用原 ABI 6 桥接库短测移动展柜，DX12 与 Vulkan 仍对齐全部五处接缝。两者红球裁区 MAE 分别为 6.44 和 6.50，整图为 3.054 和 3.057。正式快照使用支持可信度输入的新桥，双端各重跑表中四个场景。Rust 格式和双端 release Clippy 已检查。

## 红球与底板接缝之间的颗粒

固定同一次移动轨迹和截图帧，用 DX12 分别读回当前合成、DLAA 单独输出和光学 REBLUR 后进入 DLAA 前的画面，并对照已有的 Cycles 参考。当前合成与重建前画面的显示值 MAE 在球下 1–3 像素是 1.29，在接缝局部是 0.28。相同区域与 DLAA 单独输出的 MAE 分别是 4.17 和 8.32。球底散粒已出现在 DLAA 输入，底板接缝上的断续暗像素也随当帧覆盖进入最终画面。单独读回合成权重显示，球下 351 个像素中，与 DLAA 单独输出的通道差超过 3 的 131 个像素均落在完全使用当帧的区域，且这些区域的像素值与 DLAA 前逐像素一致。只看 DLAA 时颗粒减弱，几个接缝测点重新下移约一像素。

球轮廓、背板和底板在很窄的范围内切换，亚像素抖动时单帧只观测到其中一个表面。H39 在光路不连续处保留当帧覆盖，因而留下单帧覆盖阶梯和部分重建前的亮度颗粒。单帧对照未量化运动中的逐帧变化，也无法完全分离 REBLUR 后的剩余照明噪声。主参考为 NVIDIA 2025 年的 DLSS 编程指南第 3.7 节，以及 Lei Yang、Shiqiu Liu、Marco Salvi 2020 年的时域抗锯齿综述第 6.2 节，同 [H38 的文献记录](hybrid-vitrine-display-guides.md#来源与署名)。本次只做诊断，输出放在本地，正式快照和渲染逻辑沿用 H39。


## 来源与署名

- NVIDIA RTX 团队，NRD 4.18.0。参考正常的材质类别与 `IN_SPEC_CONFIDENCE` 资源格式、可选编译开关和历史设置，实际滤波由 SDK 执行。 [NRD README](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [NRDSettings.h](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h) · [NRD 资源定义](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDDescs.h)
- NVIDIA RTXDI 团队，Computing Denoiser Confidence Inputs using RTXDI。Christoph Schied、Christoph Peters、Carsten Dachsbacher，2018。参考把照明变动与几何重投影分开，独立实现基于同一帧可见性线段与前后遮挡体包围盒的保守判据。这版没有实现论文的相关重采样，也没有复制 SDK 样例。 [RTXDI Confidence](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Confidence.md) · [Gradient Estimation for Real-Time Adaptive Temporal Filtering](https://momentsingraphics.de/HPG2018.html)
- Zheng Zeng、Shiqiu Liu、Jinglei Yang、Lu Wang、Ling-Qi Yan，2021。参考移动遮挡体需要独立的时空信息。 [Temporally Reliable Motion Vectors for Real-time Ray Tracing](https://doi.org/10.1111/cgf.142616) · [Ray Tracing Gems II 第 25 章](https://sites.cs.ucsb.edu/~lingqi/publications/rtg2_ch25.pdf)
- NVIDIA，2025。检查 DLSS 当前颜色偏置、运动和抖动的输入要求，只在对照编译的桥接库中提交偏置纹理。 [DLSS Programming Guide](https://raw.githubusercontent.com/NVIDIA/DLSS/d489595a8c5cb19c7a8d770b0cb5bc198cc99018/doc/DLSS_Programming_Guide_Release.pdf)
