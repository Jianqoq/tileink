# H58 · 毛玻璃的光学足迹与 REBLUR

基线为 `8923f5ef`。RTX 4090，1920 × 1080，硬件求交，六次光学事件，沿用光学 REBLUR 和原生 DLAA。对照取静态第 31 帧。`vitrine_frosted` 沿用原有 Cycles 8192 SPP 降噪图，`frosted_receiver_edges` 新烘一次同规格参考。最小场景只放一盏面灯、白球、背板和闭合毛玻璃。

## 分层读回

在同一个 Vulkan 帧读回相机原始反射与透射、乘回材质响应的 REBLUR 中心值、正常光学合成和 DLAA 输出。中心值保留相同的材质响应与确定性分量，只跳过合成时对邻近像素的取样。灯和白球的宽度用 `[938,985)` 像素带内的平均亮度测量，取边缘平台间的 10%–90% 区段。原始光路的剖面用五像素一维均值压住单帧波动。

| `vitrine_frosted` | 面灯上沿 | 白球上缘 |
| --- | ---: | ---: |
| 原始反射与透射 | 9.065 px | 14.042 px |
| REBLUR 中心值乘回材质响应 | 15.501 px | 21.883 px |
| 光学合成 | 15.567 px | 21.891 px |
| DLAA 后 | 16.134 px | 22.263 px |
| Cycles 8192 SPP | 10.932 px | 14.719 px |

REBLUR 贡献了主要的额外宽度。光学合成在这两条边上分别只增加 0.066 和 0.008 px。白球附近的四个折射样本大部分带漫反射接收点标记。旧引导随这个标记把折射角宽逐步放回反射角宽。背后球面的漫反射改变接收点的照明，镜头看到它的方向仍由前侧玻璃界面决定。光学合成只用该标记做小范围的深度相关加权。

最小场景的灯和球在原始光学、REBLUR 中心、光学合成、DLAA 后的宽度分别为 9.01/10.56、16.02/19.71、16.07/19.73 和 16.61/20.14 px。Cycles 为 11.02/13.02 px，同样能复现宽度主要在 REBLUR 增加。

## 试验

1. 对所有粗糙闭合玻璃的公共 REBLUR 信号使用既有折射立体角映射，删除漫反射接收点对表观粗糙度的放大。保留不受这次改动影响的虚拟引导分支。DX12 原展柜灯边从 16.13 降到 15.35 px，白球从 22.22 降到 20.77 px。不过灯及周围的平均误差从 5.67 升至 7.85 个显示码值，灯晕更重。液态玻璃左下和右下残差从 0.1224、0.1262 升至 0.3407、0.2579。拒绝全局改动。
2. 仅在前侧折射足迹宽于一个像素时修正角宽。将未经过内部反射或漫反射、相机直接透射命中的有限发光面分到独立分量。散射照明和内部反射仍用原 REBLUR。对拆出的灯面分量在同一前侧玻璃上做 3 × 3 合成。Vulkan 灯边达到 11.07 px，平均亮度接近参考，灯周围出现单帧亮点。面积小的亮点对应采样中只偶然命中的灯面，直接合成无法积累这些样本。拒绝该候选。
3. 保留上述拆分，把邻域扩大到折射足迹覆盖范围，最多 9 × 9。Vulkan 灯边为 12.21 px，灯的固定局部区域 `[808,1112) × [176,275)` MAE 从 5.62 降到 4.22，但四邻域残差由 0.337 升到 0.572。单点被摊成小块，拒绝单独扩大支撑域。
4. 至少两个分层光线样本命中灯面后，按命中比例分离相机可见的灯面贡献。保留孤立命中和其余比例在 REBLUR 内，合成时用随足迹缩放的三角权重。Vulkan 灯周 MAE 降到 4.01，四邻域残差降到 0.237。灯沿仍为 16.35 px。分离比例太低，未保留。
5. 至少两个分层样本命中有限灯面时，把这组相机侧透射发光交给局部合成。单样本仍由 REBLUR 重建。灯边为 13.14 px，灯周 MAE 降到 3.15，残差为 0.259。保留该方案。已有亚像素虚拟接收面时，发光仍留在原来的引导信号里。整个估计仍来自原先的光线，分出的直接发光与随机余项在滤波前相加恰为原信号。没有重用 Cycles 数据做着色或引导。

该实现根据采样支撑做信号拆分，用同一玻璃面的局部图像重建有足够样本支持的发光。它沿用已有 REBLUR 和 DLAA。没有增加光线，保留 BTDF、Fresnel、折射路径和材质中的物理粗糙度。按视深映射为像素足迹后才纠正过宽的引导，以免放大窄折射路径的残差。

## 最终双端验证

宽度以像素计，整图误差为 8 位显示码值的 RGB MAE，均比较同一固定 Cycles 图。

| 场景与后端 | 灯上沿，原版 → 修复 | 白球上缘，原版 → 修复 | Cycles 灯 / 球 | 整图 MAE，原版 → 修复 |
| --- | ---: | ---: | ---: | ---: |
| vitrine_frosted / DX12 | 16.13 → 13.13 | 22.22 → 20.74 | 10.93 / 14.72 | 2.3831 → 2.2568 |
| vitrine_frosted / VULKAN | 16.15 → 13.13 | 22.18 → 20.73 | 10.93 / 14.72 | 2.3849 → 2.2664 |
| frosted_receiver_edges / DX12 | 16.62 → 13.95 | 20.14 → 18.90 | 11.02 / 13.02 | 2.1550 → 2.1101 |
| frosted_receiver_edges / VULKAN | 16.62 → 13.95 | 20.13 → 18.92 | 11.02 / 13.02 | 2.1549 → 2.1097 |

| 回归项目 | DX12 原版 → 修复 | Vulkan 原版 → 修复 |
| --- | ---: | ---: |
| 液态玻璃左上四邻域残差 | 0.161821 → 0.161571 | 0.160967 → 0.161394 |
| 液态玻璃右上四邻域残差 | 0.221374 → 0.220972 | 0.220795 → 0.220648 |
| 液态玻璃左下四邻域残差 | 0.122400 → 0.122993 | 0.122843 → 0.122687 |
| 液态玻璃右下四邻域残差 | 0.126188 → 0.125605 | 0.125848 → 0.125883 |
| vitrine_liquid_glass 整图 MAE | 1.238054 → 1.237189 | 1.237956 → 1.241494 |
| vitrine_water 整图 MAE | 1.598132 → 1.600141 | 1.603050 → 1.603814 |
| water_receiver_edge 整图 MAE | 0.999898 → 0.982795 | 0.999142 → 0.983416 |
| liquid_glass_emitter 整图 MAE | 0.219453 → 0.219452 | 0.219441 → 0.219445 |

通过两端单线程 release 快照测试和光学着色器两种求交布局编译检查。DX12 确认加载 Agility SDK 620。运行 Rust 格式与 Clippy 检查。记录覆盖静态第 31 帧。
原展柜和最小场景的白球仍比 Cycles 软。本次没有测性能或连续镜头运动。

## 补查最小场景的玻璃周边

用户提供的全图与 `frosted_receiver_edges/vulkan.hybrid.png` 逐像素一致。之前的毛玻璃裁切只量了中间的灯和白球，表里的四角来自液态玻璃场景。对毛玻璃周边，在原生 1080p 图上计算亮度与 19 × 19 局部均值之差的标准差，单位为 8 位显示码值。该量也包含真实的局部亮度变化，使用同机位、相同选区的 Cycles 图作对照。

| 选区，右端不含 | DX12 原版 → H58 | Vulkan 原版 → H58 | Cycles |
| --- | ---: | ---: | ---: |
| 左边 `[425,503) × [252,877)` | 0.367 → 0.463 | 0.366 → 0.463 | 0.208 |
| 右边 `[1417,1495) × [252,877)` | 0.385 → 0.490 | 0.384 → 0.491 | 0.209 |
| 下边 `[520,1400) × [928,1005)` | 1.499 → 1.558 | 1.501 → 1.558 | 0.924 |
| 上边左侧 `[438,806) × [79,155)` | 0.440 → 0.470 | 0.440 → 0.471 | 0.356 |
| 上边右侧 `[1115,1484) × [79,155)` | 0.442 → 0.479 | 0.444 → 0.478 | 0.358 |

原版的线性读回已经存在周边波动。用各原始光学分量与总量的局部亮度残差作协方差，透射解释了五个选区几乎全部的高频方差。旧试验中只改变 REBLUR 引导角宽时，Vulkan 左、右残差就升至 0.484、0.520。后续修改灯面分离和合成，周边指标变化很小。H58 减少了灯和球边缘的重建模糊，同时留下更多周边透射噪声。原版左侧分层样本最近命中距离的第 10 和 90 百分位为 0.195 和 1.008 个世界单位，背板中间的对照选区为 1.484 和 1.500。这个记录显示周边的光路命中更不一致，尚未分离侧面出射、内部反射和背景命中的各自贡献。此次补查沿用上文的 NVIDIA NRD 输入说明与 Walter 等的粗糙透射模型。

## 研究与署名

| 作者及来源 | 用途 |
| --- | --- |
| Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) | 核对透射方向的微表面角扩张和 Snell 映射。保留原来的实际 BSDF，根据路径的前侧界面决定滤波的表观角宽。 |
| NVIDIA RTX 团队，2026，[NRD v4.18.0，输入约定及 PSR](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#noisy-inputs) | 核对每个输入的表面深度、法线、角宽和 lobe 内命中距离对应的光路。复用已集成的 REBLUR。宽角粗糙透射继续用前侧界面。 |
| Henning Zimmer、Fabrice Rousselle、Wenzel Jakob、Oliver Wang、David Adler、Wojciech Jarosz、Olga Sorkine-Hornung、Alexander Sorkine-Hornung，2015，[Path-space Motion Estimation and Decomposition for Robust Animation Filtering](https://studios.disneyresearch.com/2015/07/24/path-space-motion-estimation-and-decomposition-for-robust-animation-filtering/) | 以光路分量追踪滤波前后变化。未采用论文的路径空间运动估计。 |
| Charles de Rousiers、Adrien Bousseau、Kartic Subr、Nicolas Holzschuch、Ravi Ramamoorthi，2012，[Real-Time Rendering of Rough Refraction](https://www-sop.inria.fr/reves/Basilic/2012/DBSHR12/) | 比较实际两界面折射和远场预滤角锥。未将远场近似用于有限尺寸的面灯与球体。 |
| Christoph Schied、Anton Kaplanyan、Chris Wyman、Anjul Patney、Chakravarty R. Alla Chaitanya、John Burgess、Shiqiu Liu、Carsten Dachsbacher、Aaron Lefohn、Marco Salvi，2017，[Spatiotemporal Variance-Guided Filtering](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) | 核对光照与结构分量的区别，复查 H52 材质解调试验放大平坦区域噪声的风险。未引入 SVGF。 |
| Blender 基金会及 Cycles 团队，5.3，[Cycles 采样与降噪](https://docs.blender.org/manual/en/5.3/render/cycles/render_settings/sampling.html) | 用 OptiX 渲染新场景 8192 SPP，再用 OIDN 降噪，生成一次固定参考。 |
