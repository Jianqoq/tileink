# 焦散铺点的投影面积与条纹

基线是 `c6e1f288` 上的本地 [H45](hybrid-caustic-tir.md)。它已经把连续波长的全内反射焦散纳入光源侧通道。测试仍用原棱镜和最小全内反射场景的已有 Cycles 8192 SPP 降噪参考。

## 同一批光子

从 Vulkan 的第 31 帧读回每个光子的落点、两个未限幅的投影微分和按像素面积换算的 RGB 通量。原棱镜记录 102258 条到达路径，最小场景记录 48852 条。用这些记录复算旧椭圆，在两者都有效的像素中，与同帧 GPU 焦散层的平均线性绝对差分别为 `1.52e-8`、`3.03e-9`。

原棱镜主色带区域 `(1205, 611)–(1340, 795)` 中，含像素宽度下限的投影椭圆半轴中位数为 3.29 和 10.99 像素，只有 10.7% 的光子触发原限幅。最小场景的对应区域 `(1175, 633)–(1260, 664)` 中，半轴为 2.47 和 7.63 像素，该区域没有光子触发原限幅。旧核将角度微分给出的长轴直接用作空间重建方向，相邻核之间的横向起伏被拉成长条。

指标是在色带内部对显示亮度取局部纵向差分。中心像素减去上下相隔 2 像素的均值，取结果的 RMS。下面各项使用同一组落点和通量，重建图仅含光子贡献。Cycles 一列使用参考整图裁切，提供细纹幅度的对照。

| 同批光子的重建方式 | 原棱镜 | 最小场景 |
| --- | ---: | ---: |
| H45 椭圆 | 1.866 | 1.308 |
| 椭圆的 2×2 像素内积分 | 1.812 | 1.256 |
| 独立长轴限幅并还原面积 | 1.624 | 1.309 |
| 保持面积且限制轴比为 8 | 1.624 | 1.309 |
| 同面积、二阶紧支撑椭圆核 | 2.202 | 1.699 |
| 等面积圆核 | 0.820 | 0.616 |
| 保持径向二阶矩的圆核 | 0.527 | 0.430 |
| Cycles | 0.873 | 0.666 |

像素积分和单改限幅都不足以消除两个场景的条纹。等面积圆核削弱了条纹，但将半轴平方的算术均值降为几何均值，缩小了径向二阶矩，画面呈现明显的彩色斑。原棱镜主色带内的 6×6 像素块中，光子数中位数是 93，各通道的 `sum(w)² / sum(w²)` 中位数分别为 5.96、32.14、24.58，亮度为 53.45。带符号的 RGB 权重允许抵消，所以该比值衡量的是贡献的二阶矩，光子记录本身仍在。绝对 RGB 权重最高的 10% 样本占比中位数是 17.1%，未观察到少量极高能量样本占据大部分贡献。

保留径向二阶矩后，原棱镜色带内相对 15×15 局部均值的 RGB 残差从等面积核的 6.21／2.94／3.62 降到 4.22／1.98／2.29 码值。该指标仍会收录真实的局部颜色变化。两种圆核与旧椭圆的原棱镜焦散裁区 RGB 总通量相比，各通道变化均小于 0.01%。等面积 GPU 变体也在两个后端验证，原棱镜条纹指标约 1.62 → 0.72，但仍有明显彩斑。其 GPU 中位数 DX12 为 24.96 → 33.44 ms，Vulkan 为 19.48 → 25.61 ms。记录该变体作为消融对照。

## 实现

由光子的投影角度微分矩阵 `J` 得到旧椭圆 `C = I + J Jᵀ`。将两轴方差平均，以 `trace(C) / 2` 作为紧支撑圆核的平方半径。对于保持相同径向权函数的归一化核，这保持了旋转平均后的空间二阶矩。先复用原来的微分长度限幅，再用 16 像素封顶圆核半径，最后按实际半径归一化。用分量的最大值预缩放以避免极长向量平方溢出，二次限幅补齐原先按完整向量长的比例。

几何接收面、实例、法线和局部平面的已有检查继续适用。保留原样本数、波长、发射引导、光路归属和缓冲分配。无色散场景按原条件绕过焦散阶段。

## 双后端快照

原生 1920×1080、NRD、DLAA、硬件求交和六次光学事件，两端复跑原棱镜、最小全内反射场景、`glass_prism` 和 `glass_dispersion`。DX12 实际加载 Agility 620，编译器为 DXC 1.8.2502.8。条纹指标这次基于实际渲染的完整亮度。斑点量采用上面相同的 15×15 局部均值残差，表中列出原棱镜降幅最直观的红通道。MAE 比较同一裁区和参考的 8 位 RGB。

| 原棱镜 | 条纹 RMS，旧椭圆／等面积／定稿 | 红通道局部残差，旧／等面积／定稿 | 焦散裁区 MAE，旧 → 定稿 |
| --- | ---: | ---: | ---: |
| DX12 | 1.618／0.718／0.461 | 6.82／5.69／3.78 | 5.675 → 5.373 |
| Vulkan | 1.620／0.716／0.460 | 6.82／5.69／3.77 | 5.654 → 5.365 |

原棱镜蓝色外瓣仍可辨认。局部蓝区交并比约 87.1% → 84.8%，整体彩色轮廓交并比约 88.1% → 88.5%。与参考相比仍有红通道颗粒。最小全内反射场景的条纹指标约 1.18 → 0.41，裁区 MAE 约 2.53 → 2.49，彩色轮廓交并比约 55.5% → 56.1%。两个控制场景在各自后端均逐像素一致。更新两个焦散场景的双后端 PNG。保留用户已有的 Cycles 参考和测试入口。

## 开销

RTX 4090、驱动 621.47。每个版本在同配置下预热 31 帧后采 64 帧。DX12 先测旧版，Vulkan 先测新版。帧时采用四个 GPU 提交的时间戳区间之和。

| 负载 | 后端 | GPU 中位数（ms） | GPU P95（ms） |
| --- | --- | ---: | ---: |
| 原棱镜 | DX12 | 26.16 → 36.76 | 27.96 → 40.19 |
| 原棱镜 | Vulkan | 19.66 → 25.56 | 21.02 → 28.42 |
| 无色散棱镜 | DX12 | 6.08 → 6.08 | 6.48 → 6.51 |
| 无色散棱镜 | Vulkan | 7.57 → 7.60 | 7.82 → 7.83 |

原棱镜读回的光子按两种核计算，平均几何支持面积约 139 → 252 平方像素，增加约 81%。裁剪、实例和表面检查会进一步约束实际写入。GPU 帧时反映了整个渲染，尚无单独的原子写入计时。两个场景的渲染器缓冲字节统计均一致。双后端 release 快照测试、`cargo fmt --check`、`git diff --check` 通过。验证用分层与计时插桩已恢复。

## 棱镜玻璃本体的灰带

用户截图匹配到原棱镜半开裁区 `(601, 188)–(1035, 721)`。H45 与 H46 的这一区域互差为 0.209 码值，H46 与 Cycles 互差为 5.156。灰带在 H45 已可见。Vulkan 第 31 帧用同一着色、曝光和采样分别读回原始反射、原始折射、滤波后的反射与折射和最终图。运行时实际启用 Specular NRD 和 Diffuse REBLUR，末端为 DLAA。光学桥接的算法是 REBLUR Specular。

裁区内 144772 个玻璃像素的粗糙度中位数为零，其中 124314 个折射信号带有玻璃后漫反射接收面标记。原始折射有高频噪声，玻璃后的几何明暗边仍可见。REBLUR 输出将其展宽为灰带，在最终 DLAA 前就可见。色散调色板关闭折射 PSR，这条降噪路径用玻璃前表面的深度、法线和运动引导。它同时滤除了大部分采样噪声。该诊断的信号解释参考 NVIDIA RTX 团队的 [NRD v4.18.0 输入与 PSR 说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements)和 Pharr、Jakob、Humphreys 的 [Specular Reflection and Transmission](https://pbr-book.org/4ed/Reflection_Models/Specular_Reflection_and_Transmission)（2023）。

地面的灯端光子焦散直接计入基础照明中的间接光，随后参与最终 DLAA。玻璃本体灰带的复查使用现有算法，临时读回插桩已移除。

## 研究与署名

Henrik Wann Jensen，[Global Illumination using Photon Maps](https://graphics.stanford.edu/~henrik/papers/ewr7/egwr96.pdf)（1996），用于确认接收面上按支持面积归一化的径向通量估计。Jeppe Revall Frisvad、Lars Schjøth、Kenny Erleben、Jon Sporring，[Photon Differential Splatting for Rendering Caustics](https://people.compute.dtu.dk/jerf/papers/abstracts/pds.html)（2014），用于核对微分覆盖面积、归一化和边界偏差，论文的二阶紧支撑核作为对照。Matthias Zwicker、Hanspeter Pfister、Jeroen van Baar、Markus Gross，[EWA Splatting](https://cgl.ethz.ch/Downloads/Publications/Papers/2002/p_Zwi02b.pdf)（2002）和 Matt Pharr、Wenzel Jakob、Greg Humphreys，[Image Texture](https://pbr-book.org/4ed/Textures_and_Materials/Image_Texture)（2023），用于分开检验像素积分和轴比限幅。Frank Suykens、Yves D. Willems，[Adaptive Filtering for Progressive Monte Carlo Image Rendering](https://graphics.cs.kuleuven.be/publications/DESCREEN/)（2000）和 Lars Schjøth、Jeppe Revall Frisvad、Kenny Erleben、Jon Sporring，[Photon Differentials](https://erleben.github.io/pubs/2007/schjoeth.ea07/schjoeth.ea07.pdf)（2007），以及 Lars Schjøth、Ole Fogh Olsen、Jon Sporring，[Diffusion Based Photon Mapping](https://www.scitepress.org/PublishedPapers/2006/13581/)（2006），用于对照局部密度和存光子图的空间估计。Xueqing Yang、Yaobin Ouyang，[Real-Time Ray Traced Caustics](https://developer.download.nvidia.com/ray-tracing-gems/rtg2-chapter30-preprint.pdf)（2021），用于核对预测覆盖面积与发射反馈的区别。圆核及二阶矩匹配为独立实现，复用本仓库的光线微分。
