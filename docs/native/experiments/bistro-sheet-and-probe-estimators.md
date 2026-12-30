# H67–H68 · 全路径薄片直连与 Bistro 天空高光

基线为 `8e8597365` 加 H65 薄片级联计能修复。复用 [H66 的两个最小复现、Bistro 机位和固定参考图](bistro-floor-residual-paths.md)。所有画质快照为原生 1920 × 1080，保持曝光与重建配置。

## H67 · 薄片直连

按传播路径是否穿过薄片的介电闭包分配能量。阴影查询同时积累全透过率和未覆盖比例。未覆盖部分继续使用原有的 BSDF 与显式连灯 MIS，穿过介电闭包的部分完全由显式连灯积分。路径续射把这类直通事件的归属保留到下一个命中，登记灯光与天空命中时应用该归属，防止双计。镜面反射、闭合体折射、无登记发光各保留各自的路径。孔洞与彩色薄片可共用一张裁切纹理。

Vulkan 和 DX12 的 `thin_sheet_mesh_light` 均使用 RR F、6 次反弹和固定 8192 SPP OIDN 参考。地面 `x=370..1549, y=350..799` 的平均绝对 RGB 误差以 8 位色阶计。

| 后端 | 1 SPP | 4 SPP |
| --- | ---: | ---: |
| DX12 | 18.962 → 0.160 | 8.905 → 0.141 |
| Vulkan | 18.990 → 0.161 | 8.886 → 0.141 |

## H68 · 首交天空高光与方向覆盖率

粗糙不透射表面的首个探针命中，在非均匀天空下为无遮挡天空高光使用单样本 MIS。以相等概率从 HDR 天空或实际材质的可见 GGX 法线抽一个方向，用两者混合的立体角密度归一化并检查一次可见性。该边包含没有后续材质事件的天空返回。局部灯、经过薄片的续射与天空漫反射继续使用各自的现有路径。有限光返回和更长的探针续射保留角域正则化。直接到天空的高光从全局光源抽样和探针续射中去除，避免重复计能。

第一版在进入首交天空分层时也移除了有限光的角域正则化。它让 Vulkan Bistro 的暖色峰值样本数从 12,269 降到 4,372，但新增可见的中性白斑，地面单帧 RGB MAE 从 12.926 升到 13.957。该版仅留作诊断对照。

第二版保持有限光的角域正则化，直接天空续射按原始与正则化响应的比例重加权。球面高光的分布窄于正则化提议，稀少的有效续射仍可能被放大。`hdr_spot` 的地面出现白斑，DX12/Vulkan 的整图 MAE 从 1.712/1.704 升到 1.881/1.793。第三版对天空高光直接采用实际材质的方向提议，消除这个响应比值。

级联合并同时传递辐射积分和已覆盖方向的比例。子角区按照相等立体角权重归并。粗细级之间先归一化可用父探针的空间插值，再按实际的角域覆盖率合成远场。末端仍按可用积分权重归一化。有效遮挡所对应的黑样本提供覆盖证据。只有部分子角区有观测时，单个角区的结果不会代表整组方向。

同一角区中，覆盖率为 `(近段命中数 + 穿出数 × 远段覆盖率) / 总射线数`，加权辐射为 `(近段辐射和 + 穿出数 × 远段加权辐射) / 总射线数`。四个等立体角子区只有一个完全可用时，归并后的覆盖率是 1/4。一条实测被遮挡的射线提供零辐射和完整的遮挡证据。

### 第一版的最小场景

`sky_bounce_behind_screen` 的固定第 30 帧。R−B 是选区的平均显示红减蓝，单位为 8 位色阶。左侧 `x=300..699, y=420..469` 没有真实暖色反光，右侧 `x=1250..1349, y=420..469` 包含真实反光。暖光溢出明显收窄，右侧峰值仍偏亮。

| 后端 | 整图 RGB MAE | 左侧 R−B | 右侧 R−B |
| --- | ---: | ---: | ---: |
| DX12 | 3.441 → 2.824 | 16.79 → −12.20 | 39.67 → 81.90 |
| Vulkan | 3.470 → 2.937 | 17.12 → −12.19 | 36.58 → 96.52 |
| Cycles | 参考 | −13.38 | 69.09 |

### 单样本混合提议的最小场景

| 后端 | 整图 RGB MAE | 左侧 R−B | 右侧 R−B |
| --- | ---: | ---: | ---: |
| DX12 | 3.441 → 2.798 | 16.79 → −12.25 | 39.67 → 75.27 |
| Vulkan | 3.470 → 2.902 | 17.12 → −11.90 | 36.58 → 91.33 |
| Cycles | 参考 | −13.38 | 69.09 |

`hdr_spot` 的整图 MAE 为 DX12 1.712 → 1.695，Vulkan 1.704 → 1.627。球面真实高光和地面阴影均保留。球底的局部反光仍比 Cycles 更明显。与第二版相比撤掉了窄峰响应的高倍率重加权。已复核 `vitrine_clear`、`layers`、`coated` 和 `indirect_wall_leak` 的相关模式。两端的 `layers`、`coated` 路径快照与原版一致。

### 球底回归的拆分复测

旧版 [H27 的探针角域过滤](hybrid-probe-lighting.md#residual-after-allocation) 同时考虑角区宽度和投影后的法线变化。它曾将 `hdr_spot` 球底地面的 Vulkan 线性亮度时域标准差从 0.01469 压到 0.00054。这次单样本天空分支单独使用原始窄 GGX，绕开了此前的过滤。

同一 Vulkan 固定机位，比较第 15 至 30 帧的 `hdr_spot` 球底 `x=[580,1000), y=[850,1015)`。仅采用新级联合并时亮度波动 P99.9 为 1.00 个显示级别，仅采用新天空采样为 11.42，两项同时为 18.74。新天空采样是回归的主要触发因素，级联合并改变了偏差传播的幅度。平面遮挡板小场景中，仅改合并仍有左侧暖光，R−B 为 16.58。仅改采样变为 −12.03，Cycles 为 −13.38。这解释了两种几何需要不同的有效足迹。

第四版分开处理 H27 中的两项方差。天空高光用单样本 MIS 显式覆盖角域，仍计入探针覆盖范围内的投影法线方差。有限光和更长的光路保留两项。法线不变时几何项自然为零。重复上述 16 帧，球底亮度波动 P99.9 为 1.00。平面复现的左侧 R−B 为 −12.17，阴影中多余暖光仍然收窄。第 26 帧的两项对照呈现相同机位与曝光，回归版球底有一条亮斑，第四版接近旧过滤与 Cycles。

| 第四版 1080p 快照 | DX12 整图 RGB MAE | Vulkan 整图 RGB MAE |
| --- | ---: | ---: |
| `hdr_spot` | 1.712 → 1.694 | 1.704 → 1.692 |
| `sky_bounce_behind_screen` | 3.441 → 2.734 | 3.470 → 2.980 |

平面复现左侧 R−B 为 DX12 −12.10、Vulkan −12.17，Cycles 为 −13.38。右侧真实反光保留，R−B 为 83.13、90.92，对 Cycles 的 69.09 仍然偏强。

### Bistro 双后端的第三版记录

在 RTX 4090 上对同一请求预热 60 帧，计时 120 帧，再保存 16 帧。DX12 实际加载 Agility 620。测试保持原生 1080p、六次光学事件、四层透射、硬件求交、REBLUR 与 DLAA，沿用已有 Cycles 8192 SPP OIDN 参考。

暖色峰值 P99.9 用每像素显示红减蓝相对时间中位数的正向偏差统计。在左侧 `x=[95,515), y=[929,1065)` 与右侧 `x=[1110,1900), y=[918,1075)` 两块区域合并统计。地面 RGB MAE 使用 `y=[915,1080)` 的固定帧。

| 后端 | 暖色峰值 P99.9 | 地面 RGB MAE | 整图 RGB MAE | GPU FPS | GPU P95 | 观测显存峰值 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 48.5 → 53.5 | 12.737 → 12.581 | 22.114 → 22.170 | 11.18 → 11.29 | 98.13 → 97.89 ms | 5855.1 → 5853.0 MiB |
| Vulkan | 135.5 → 42.5 | 12.926 → 12.708 | 22.295 → 22.138 | 12.10 → 12.39 | 90.53 → 89.52 ms | 6790.0 → 6794.4 MiB |

DX12 的左地面和 H66 路缘选区的亮度波动 P99.9 分别为 56.1 → 23.2 与 59.1 → 35.9。更右侧的波动为 20.2 → 104.1，推高合并区的峰值。Vulkan 的原右侧高峰从 127.7 降至 38.6。右侧剩余反光仍可见。

对 DX12 用同机位独立复跑 48 帧。左侧暖色 P99.9 为 39 → 28，右侧为 37 → 45，H66 路缘选区为 26 → 42。合并区暖色 P99.9 为 38 → 40，整体亮度波动 P99.9 为 35.32 → 33.76。合并区偏暖超过 24 个显示级别的像素从每帧 447.5 增至 614.9。序列时间中位图的地面 MAE 为 12.660 → 12.570。DX12 的右侧暖斑回退在长一点的序列中仍存在。

只读缓冲诊断中，右侧第 9 帧 `(1251,950)` 的亮斑为显示 RGB 150/131/88，时间中位数约 46/40/46。直接光和直接高光都为零，级联线性 RGB 约为 0.314/0.230/0.085。反射和透射的变化极小，合成前已出现暖斑。第 2 帧 `(1681,989)` 的近白峰值则主要来自直接高光，线性直接高光的相对亮度增量约 0.080，级联增量约 −0.0005。这两类峰值出现在不同通道。该读回把剩余暖斑追到级联，具体的次级光源仍需进一步标记。

### 恢复曲面足迹后的双后端结果

比较请求文件逐字节相同。两端在相同帧编号取前 16 张读回图，沿用上述区域与统计量。表中的 FPS 按 120 帧平均 GPU 时间换算，显存为该次跑测的峰值读数。

| 后端 | 暖色峰值 P99.9 | 地面 RGB MAE | 整图 RGB MAE | GPU FPS | GPU P95 | 显存峰值 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 48.5 → 23.0 | 12.737 → 12.512 | 22.114 → 22.082 | 11.18 → 11.10 | 98.13 → 100.44 ms | 5855.1 → 5845.4 MiB |
| Vulkan | 135.5 → 39.5 | 12.926 → 13.143 | 22.295 → 22.473 | 12.10 → 12.32 | 90.53 → 88.45 ms | 6790.0 → 6790.5 MiB |

DX12 的独立 48 帧对照减弱了合并区域的收益。暖色 P99.9 合计为 38.0 → 37.5，左侧为 39.0 → 29.5，右侧为 37.0 → 39.0。H66 路缘选区为 26.0 → 55.0。暖色偏差超过 24 的像素数从每帧 447.5 增至 584.3，时间中位图对 Cycles 的地面误差从 12.660 降至 12.591。短序列有明显改善，较长的 DX12 序列仍有局部不稳定。保留对 `hdr_spot` 回归和薄片暗框的独立复现，也保留 Bistro 的未达标区。

## 资料与署名

- Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation，第 9 章](https://graphics.stanford.edu/courses/cs348b-03/papers/veach-chapter9.pdf) 与 [第 10 章](https://graphics.stanford.edu/courses/cs348b-03/papers/veach-chapter10.pdf)。参考估计器重叠范围及固定数量的提议。Matt Pharr、Wenzel Jakob 和 Greg Humphreys，2023，PBRT 第四版 [Thin Dielectric BSDF](https://www.pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF#ThinDielectricBSDF)、[Light Interface](https://pbr-book.org/4ed/Light_Sources/Light_Interface) 和 [A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)。核对直通透射和按立体角计算的 MIS。Blender Foundation，Cycles [透明阴影求积](https://github.com/blender/blender/blob/main/intern/cycles/kernel/integrator/shade_shadow.h) 用作逐交点透过率的实现参考。Tileink 对旧路径独立加上归属。
- David Burke、Abhijeet Ghosh、Wolfgang Heidrich，2005，[Bidirectional Importance Sampling for Direct Illumination](https://diglib.eg.org/items/2caf9e32-fd74-4eda-9ebc-845b5378d913)。参考天空与 BRDF 同时高频时的方差来源。Petrik Clarberg、Wojciech Jarosz、Tomas Akenine-Möller、Henrik Wann Jensen，2005，[Wavelet Importance Sampling](https://doi.org/10.1145/1186822.1073328)。比较联合分布预处理开销。H. Lu、Romain Pacanowski、Xavier Granier，2013，[Second-Order Approximation for Variance Reduction in MIS](https://people.bordeaux.inria.fr/romain.pacanowski/publis/mis_pacific_2013.pdf)，作为 MIS 权重近似的备选。当前独立实现固定天空分层，复用原有概率与遮挡，未移植上述采样器。
- Freeman、Sannikov、Pitt-Francis，2026，[Split Radiance Cascades](https://arxiv.org/abs/2607.20384) 和 Jack Tollenaar，[Split Radiance Cascades 实现说明](https://www.jacktollenaar.top/articles/split-rc.html)。沿用已有射线区间和相等立体角子区。观测角域占比的传递是 Tileink 的实现改动。
- Yusuke Tokuyoshi、Anton S. Kaplanyan，2021，[Stable Geometric Specular Antialiasing with Projected-Space NDF Filtering](https://jcgt.org/published/0010/02/02/)。Tomas Akenine-Möller、Cyril Crassin、Jakub Boksansky、Laurent Belcour、Alexey Panteleev、Oli Wright，2021，[Improved Shader and Texture Level of Detail Using Ray Cones](https://research.nvidia.com/publication/2021-04_improved-shader-and-texture-level-detail-using-ray-cones)。用于复查 H27 中投影法线方差和探针足迹的几何依据。
