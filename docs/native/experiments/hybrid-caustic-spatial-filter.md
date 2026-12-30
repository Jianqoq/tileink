# 焦散空间滤波与色散折射引导

基线为 `c6e1f288` 上的本地 [H46](hybrid-caustic-footprint.md)。焦散铺点的径向重建已经抑制了拉纹，主色带还留有成片的颜色起伏。棱镜本体的灰带是另一项问题。相同样本的读回显示，玻璃内的几何边界在原始透射里可辨，经过前表面引导的 REBLUR 才变宽。

## 保留的折射修复

闭合光滑色散介质的三个相机波段分别记录虚拟接收点。区分接收实例、介质侧和接收平面，并检查各波段运动向量相差不超过一像素。相容时以绿色波段提供虚拟深度、法线和运动向量，重建各波段的随机光照。端点不同的像素保留当前帧的折射值，以免把不同几何合进同一个 REBLUR 信号。复用原有的一次镜面 REBLUR 与末端 DLAA。

## 焦散滤波试验

用户决定保留原焦散合成。试验中的空间滤波着色器、调度和两张工作纹理已撤除，下面记录候选做法及结果。

GPU 试验用 RTX 4090、驱动 621.47、原生 1920×1080、硬件求交、REBLUR 和 DLAA。原棱镜与最小全内反射场景沿用已有的 Cycles 8192 SPP 降噪参考。DX12 实际加载 Agility 620，常规着色器使用 DXC 1.8.2502.8。

- 候选在合成入间接光之前单独滤波，初始方差由有效接收区域的同帧 RGB 局部矩估计。每级用当前色差、方差、实例、法线与接收平面控制权重，向下一级传递按平方权重估计的方差。重叠的光子足迹使方差只能作为引导。
- 滤波受原光子铺点的像素支持范围限制，带符号的 RGB 一起参与估计，乘接收表面的漫反射响应后才与其它间接光合成。两张全精度工作纹理按帧复用。

## 同批光子复核

先用 3×3 局部方差与两级三点核处理，再试追加步幅 4 的第三级。追加一级没有明显改善，已有局部方差经过两次归一化后难以描述更大尺度的波动。于是复用 H46 固定的光子落点和通量，检查论文的 7×7 空间方差初始化和两级五点核。复算仅限地面裁区，固定同一接收面和曝光，以增减光子通量近似最终图的变化，不替代完整 GPU 渲染。

原棱镜色带相对 15×15 局部均值的 RGB 残差为 2.735 码值。两级三点核为 2.632，追加一级为 2.631，7×7 方差初始化和两级五点核为 2.528。最小全内反射场景的对应数值是 1.665、1.611、1.611 和 1.554。本次复算的 RGB 裁区总通量变化均小于 0.06%。

在 DX12 和 Vulkan 的实际快照中，最后一个候选将原棱镜的残差从 2.737／2.735 降到 2.526／2.526，最小全内反射场景从 1.667／1.665 降到 1.548／1.549。波动下降，但大尺度彩斑仍可见。这一指标也包含真正的图像变化。用户选择撤除滤波，计时未进行。

## 复跑保留版

焦散直接合成后重新渲染两项色散场景。与同一张 Cycles 参考相比，原棱镜裁区的 8 位 RGB MAE 在 DX12 从 5.121 降到 4.337，在 Vulkan 从 5.156 降到 4.353。玻璃里原先被展宽的两道几何边界恢复。截面仍有少量噪声和细色边。原棱镜的地面色带残差回到约 2.737，接近原来的铺点输出。

无色散棱镜和现有的 `glass_dispersion` 对照在两个后端均逐像素一致。`vitrine_clear` 与 `vitrine_clear_motion` 的新旧整图平均差在 0.018–0.035 码值内，接缝、球体轮廓及阴影没有可见回归。色散场景的最终对照是静态快照。更新两项色散场景的双后端渲染 PNG，复用已有的 Cycles 图。

## 研究与署名

Christoph Schied、Anton Kaplanyan、Chris Wyman、Anjul Patney、Chakravarty R. Alla Chaitanya、John Burgess、Shiqiu Liu、Carsten Dachsbacher、Aaron Lefohn、Marco Salvi，[Spatiotemporal Variance-Guided Filtering](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/)（HPG 2017），用于局部方差初始化、分尺度滤波和方差传播。Holger Dammertz、Daniel Sewtz、Johannes Hanika、Hendrik P. A. Lensch，[Edge-Avoiding À-Trous Wavelet Transform for fast Global Illumination Filtering](https://doi.org/10.2312/EGGH/HPG10/067-075)（HPG 2010），用于增大滤波步幅和限制几何边缘跨越。独立实现面向光子通量的空间部分，未引入论文的历史矩累积。

Alexey Panteleev，[Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/?p=19536)（NVIDIA 2020）和 NVIDIA RTX 团队，[NRD v4.18.0 的 PSR 说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements)，用于核对镜面事件之后的虚拟几何与信号的对应关系。本项目复用已有 PSR 平面回放，为共享一条 REBLUR 信号独立实现波段匹配规则。
