# Bistro 混合光追的 120 FPS 帧预算

2026-12-30。基线为重建分支 `b77429a3d`。沿用 [路缘修复](bistro-curb-probe-support.md) 的 Bistro Outside 固定机位、原生 1920 × 1080、DLAA、两路 REBLUR、硬件求交、四级 32 方向、四透射层和六个光学事件。RTX 4090、Windows、NVIDIA 621.47，7,386,522 个三角形，其中 191,446 个带透明度微图。DX12 实际加载 Agility 620。普通混合 RayGen 使用 DXC 1.8.2502。

## 由整帧到阶段

路缘修复的 60 帧预热和 120 帧无标记计时是正式基线。这里另外以 24 帧预热、12 帧读数和逐派发时间戳拆解同一工作量。GPU FPS 以平均 GPU 时间求倒数。

| 项目 | DX12 | Vulkan |
| --- | ---: | ---: |
| 基线 GPU FPS | 10.894 | 11.964 |
| 基线 P95 | 101.325 ms | 91.459 ms |
| 基线设备本地显存峰值 | 5885 MiB | 6732 MiB |
| 分段计时 GPU 帧时 | 93.291 ms | 83.938 ms |
| 探针射线与次级着色 | 36.178 ms | 31.860 ms |
| 反射 | 36.496 ms | 32.576 ms |
| 透射续追 | 8.794 ms | 7.877 ms |
| G-buffer 与初始/时域 ReSTIR | 2.426 ms | 2.413 ms |
| 空域 ReSTIR、直接光与遮挡 | 4.247 ms | 4.013 ms |
| NRD 与 DLAA | 1.498 ms | 1.493 ms |

前三段约占带标记 GPU 帧时的 87.3% 和 86.2%。级联合并四次派发合计约 0.23 ms。120 FPS 的平均帧时预算为 8.333 ms。当前完整采样的逐像素光学续追和探针光路是首先需要缩减的工作量。较早的 [120 FPS 以上实验](bistro-hybrid-transport.md) 使用更稀疏的探针、较短的部分续追和不同的照明重建。其帧率用于说明旧预算的量级。

[H64 的 30 FPS 实验](bistro-hybrid-secondary-shadows.md#压紧派发与画质验证)中，33.76 和 33.05 是 P95 毫秒数。该组合为 DX12 30.30 FPS、Vulkan 30.84 FPS。它同时使用探针与光学减量、轮盘和按空气或闭合介质分组的查询。全图 MAE 和帧间亮度变化增加，组合未进入当前已验收的分支。

## 关闭整组工作的成本下限

同样使用 24+12 帧 GPU 时间戳。反射配置和级联开关同时决定部分次级估计器、光学事件范围、着色特化和重建缓冲，单项消融之间有交互。以下帧时适合估算工作量级。开启对应功能时的真实独立阶段成本来自上表。

| 消融 | DX12 | Vulkan |
| --- | ---: | ---: |
| 去掉间接探针和光学追踪 | 8.675 ms | 8.870 ms |
| 去掉间接探针 | 50.300 ms | 44.760 ms |
| 去掉光学相机分支与其关联的配置 | 16.546 ms | 17.260 ms |
| 透射层上限改为零 | 67.715 ms | 58.707 ms |
| 首交和直接光的诊断中将新候选和邻居各由四个减到两个 | 7.722 ms | 7.497 ms |

保留首交、直接照明、漫射降噪及 DLAA 的空余帧预算已经小于零。因此，恢复到 120 FPS 同时依赖更便宜的二次照明复用和更低的可见表面着色成本。关闭法线、投影、颜色引导或透射光路会使诊断画面发生变化。消融图仅用于辨别相关阶段。

另一项诊断保留四层透射和六个光学事件，用已有 Spatial 路径替换镜面的 REBLUR。反射派发由 DX12 36.496 降至 24.574 ms、Vulkan 由 32.576 降至 22.744 ms。整帧分别为 75.576 和 71.704 ms。此配置也改变 PSR 和后处理，时间差包括这些变化。保留 REBLUR 的优化候选需要独立验证可见性、镜面引导和光学轮廓。

## 保持默认画质配置的候选

复用固定参考图，另进行 60 帧预热、120 帧 GPU 计时以及 16 帧画质读回。计时期间关闭逐派发标记并停止读回。误差为序列中位图与 Cycles 的 RGB MAE，单位为 0–255 色阶。路缘区间和亮度偏差定义沿用 H69。16 帧结果只与本节的同样本量控制比较。

| 候选 | 后端 | GPU FPS | P95 ms | 峰值 MiB | 全图 / 路缘 MAE | 路缘亮度偏差 P99.9 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 同批基线 | DX12 | 10.839 | 101.885 | 5890 | 21.438 / 13.370 | 1.647 |
| 同批基线 | Vulkan | 12.290 | 89.375 | 6730 | 21.533 / 13.675 | 2.282 |
| 跳过无可写入探针的射线 | DX12 | 10.793 | 102.695 | 5893 | 21.493 / 13.945 | 1.856 |
| 跳过无可写入探针的射线 | Vulkan | 12.236 | 91.857 | 6738 | 21.523 / 13.485 | 11.142 |
| 密集探针格轮换追踪四分之一的发射点 | DX12 | 12.534 | 88.755 | 5881 | 21.506 / 13.703 | 1.902 |
| 密集探针格轮换追踪四分之一的发射点 | Vulkan | 13.491 | 83.951 | 6733 | 21.502 / 14.355 | 1.964 |

跳过条件是分配完成后，本像素的基本世界格和实际重叠层都无有效目标。保留任一可消费光线的分支。增加分配检查和查询，两端都未获加速。Vulkan 的短序列还出现了更高的路缘偏差尾部。候选仅在临时回放构建使用，随后还原源文件。

密集探针格的轮换以已有 R2 分配票号为单位。筛选条件要求减量后每个基准角格平均至少还有两个潜在发射点。先分配完整方向序列，再轮换保留票号的一组。保留光线的辐射、总观测数和通透观测数都乘四。格内估计仍使用原有的角域策略及世界空间历史，实际各角格仍有不同的支持率。透明及有背面透光的首表面、低发射点数量的格子，以及独立诊断视图保留原密度。反射与透射通道保留原始设置。跳过的每个发射点省掉其整个探针路径及各段选灯、可见性。独立查询次数未采集。

[H63](bistro-hybrid-30fps.md) 曾和后缀轮盘、另一套反射密度一并测试按票号减量。本轮单独测试该步骤，因为 H69 已加入世界探针历史，路缘处可用的时域支持与旧组合有差别。每个被选中的方向仍走现有完整光路，不因材质是否出现在 Bistro 而改变贡献。

短序列两端路缘均没有向上偏差超过 24 色阶的样本。DX12 路缘相对参考 MAE 增加 0.332，Vulkan 增加 0.680。镜区的 16 帧均值相对参考 MAE 为 DX12 41.563 → 42.113，Vulkan 41.796 → 41.950。这些数据适用于同一固定机位。运动条件另外用相机平移及玻璃展柜快照检查。

### 受影响的 3D 快照

两个后端分别以 release 模式、单测试线程运行 `render_snapshots`。每端检查 `hdr_spot`、两个路缘小场景、`indirect_far_field`、`indirect_wall_leak`、`sky_bounce_behind_screen`、`pan` 和 `vitrine_clear_motion`。参考 PNG 均使用原有的原生 1080p、Cycles 8192 SPP 降噪图。两个后端的测试执行均通过。

| Cycles RGB MAE | DX12 前 → 后 | Vulkan 前 → 后 |
| --- | ---: | ---: |
| `hdr_spot` 全图 | 1.688 → 1.672 | 1.680 → 1.677 |
| `hdr_spot` 球底选区 | 1.318 → 1.279 | 1.275 → 1.356 |
| `indirect_curb_mesh_reflection` | 1.329 → 1.329 | 1.333 → 1.333 |
| `indirect_curb_mirror_reflection` | 1.106 → 1.093 | 1.090 → 1.144 |
| `sky_bounce_behind_screen` | 2.887 → 2.948 | 2.839 → 2.984 |
| `vitrine_clear_motion` | 2.760 → 2.772 | 2.763 → 2.778 |

`pan` 的两个后端逐像素相同。远场 MAE 两端约降 0.003，遮挡墙分别降 0.019 和升 0.014。Vulkan 球底和天空遮挡仍有局部误差增加。这组快照各是单次读回，不能代表完整场景的运动稳定性。快照差值和 Cycles 对比已做视觉检查。

## 粗糙反射分档与调度

在密集探针格减量的基础上，单独测试反射派发内的粗糙度采样预算。使用 Tileink 已有的粗糙度密度曲线和每个 2×2 的轮换顺序，并把相同轮换序号的像素排在相邻的派发索引。对确实跳过的像素，构造 REBLUR 输入时才用同一实例上且法线、深度、粗糙度和金属度相容的邻点填补辐射和命中距离。先去除邻点的材质权重，再乘回中心权重。全密度理想镜面、前表面玻璃和透射分支沿用原路径。保留一次镜面 REBLUR 和一次 DLAA。使用现有缓冲，没有新增 GPU 派发。邻点重建是近似，会影响反射边缘的采样方差和细节，需与保真图和时域短序列一起检查。

早期原型使用零命中距离找缺失样本。此时某些已经追踪但没有有效反射的像素也可被当成缺失样本。在实用版本中由追踪阶段明确标记未发射的记录，只对这种记录做填补。使用色散光学入口时保留全密度。源文件中保留统一的缺样标记，实际照明合成仍使用滤波的镜面信号。

| 早期原型叠加探针减量 | GPU FPS | P95 ms | 峰值 MiB | 全图 / 路缘 MAE | 路缘亮度偏差 P99.9 |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 14.141 | 79.207 | 5885 | 20.566 / 12.894 | 1.820 |
| Vulkan | 15.075 | 72.794 | 6728 | 20.413 / 12.106 | 3.927 |

以原型输出比较，平均画面时间约减少到 70.72 ms 和 66.33 ms。去掉重建、图像或玻璃分支的消融仍用于成本归因。表中正式候选需要按新缺样标记再次回放并复查光学小场景。

### 明确缺样标记后的正式对照

| 后端 | GPU FPS 前 → 后 | P95 前 → 后 ms | 峰值前 → 后 MiB | Cycles 全图 MAE | Cycles 路缘 MAE | 路缘亮度偏差 P99.9 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 10.839 → 14.242 | 101.885 → 77.564 | 5890 → 5885 | 21.438 → 20.686 | 13.370 → 12.275 | 1.647 → 2.002 |
| Vulkan | 12.290 → 14.925 | 89.375 → 73.593 | 6730 → 6742 | 21.533 → 20.700 | 13.675 → 12.812 | 2.282 → 2.063 |

两端 16 帧内路缘对其像素时间中位数的向上偏差均没有超过 24 色阶。平均图的整图误差下降，Vulkan 路面相邻帧 RGB 差从 0.225 升至 0.327。

| GPU 派发时间 | DX12 前 → 后 ms | Vulkan 前 → 后 ms |
| --- | ---: | ---: |
| 探针发射与次级着色 | 36.178 → 25.029 | 31.860 → 22.026 |
| 反射 | 36.496 → 25.083 | 32.576 → 23.170 |
| 透射续追 | 8.794 → 7.464 | 7.877 → 6.971 |
| 光学准备 | 0.265 → 0.388 | 0.240 → 0.388 |
| 分段计时的整帧 | 93.291 → 69.408 | 83.938 → 64.463 |

主要收益来自减少真正在 GPU 上执行的探针和反射光路。两段仍合计约 50.1/45.2 ms，是继续缩减整帧成本的最大项。120 FPS 的 8.333 ms 预算还需要共享次级着色工作，并压低首交及直接光的成本。

DX12 与 Vulkan 各完成 13 个 release 快照，单测试线程。除前述 8 项外，另外用毛玻璃、水柜、液态玻璃以及 `mirror_object_mid` 和 `mirror_rail_disocclusion` 验证分档有无破坏光学轮廓。Cycles 参考 PNG 保持原样。以下是最终候选相对分支基线的量化结果。

| Cycles RGB MAE | DX12 前 → 后 | Vulkan 前 → 后 |
| --- | ---: | ---: |
| `hdr_spot` 全图 | 1.688 → 1.684 | 1.680 → 1.673 |
| `hdr_spot` 球底 | 1.318 → 1.387 | 1.275 → 1.324 |
| `indirect_curb_mirror_reflection` | 1.106 → 1.178 | 1.090 → 1.168 |
| `sky_bounce_behind_screen` | 2.887 → 2.911 | 2.839 → 2.922 |
| `vitrine_frosted` | 1.320 → 1.306 | 1.322 → 1.311 |
| `vitrine_water` | 1.606 → 1.603 | 1.596 → 1.593 |
| `vitrine_liquid_glass` | 1.237 → 1.244 | 1.234 → 1.239 |
| `mirror_object_mid` | 1.541 → 1.479 | 1.541 → 1.479 |
| `mirror_rail_disocclusion` | 1.397 → 1.402 | 1.400 → 1.404 |

相机平移 `pan` 仍逐像素相同。全尺寸和裁区可见的镜像方向与玻璃轮廓保持一致。球底、理想镜面路缘场景与天空遮挡仍有小幅局部误差增加。Bistro 质量对照量的是固定镜头的 16 帧，未进行完整的 Bistro 运动序列验证。快照更新留在工作树，重建分支远端保持用户已验收的路缘修复。

## 研究与署名

- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026 v2，[Split Radiance Cascades](https://arxiv.org/abs/2607.20384)。Jack Tollenaar，[Split Radiance Cascades 实现说明](https://www.jacktollenaar.top/articles/split-rc.html)。用于核对观察采集、级联合并及有效方向覆盖率的区别。
- Daniel Wright、Krzysztof Narkowicz、Patrick Kelly，SIGGRAPH 2022，[Lumen: Real-time Global Illumination in Unreal Engine 5](https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf)。Epic Games，[Lumen Performance Guide，UE 5.9](https://dev.epicgames.com/documentation/unreal-engine/lumen-performance-guide-for-unreal-engine)。用于对照按平面采样探针、分帧更新和用多级缓存替代部分二次着色。缓存结构和运行时代码不同。
- Tomasz Stachowiak、Yasin Uludag，Frostbite，2015，[Stochastic Screen-Space Reflections](https://h3.gd/stochastic-ssr/)。AMD GPUOpen，[FidelityFX SSSR 1.5](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/)。用于对照按材质和接收面分配粗糙反射工作、复用有效命中与保留向屏幕外求交的回退。
- Alexey Panteleev，NVIDIA，2020，[Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/?p=19536)。NVIDIA NRD 团队，[Tracing and denoising resolutions](https://github.com/NVIDIA-RTX/NRD#tracing-and-denoising-resolutions)。用于审查稀疏镜面输入时的运动矢量、命中距离和棋盘模式。减少实际追踪前需保证重建输入定义一致。
- NVIDIA RTXGI 团队，[SHaRC Programming Guide](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/SharcGuide.md)。用于对照缓存更新与读取可以采用不同频率。现有级联保留自身的空间和角度层级。未引入 SHaRC 代码。
- Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni，2021，[ReSTIR GI](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing)。Daqi Lin、Markus Kettunen、Benedikt Bitterli、Jacopo Pantaleoni、Cem Yuksel、Chris Wyman，2022，[Generalized Resampled Importance Sampling](https://research.nvidia.com/labs/rtr/publication/lin2022generalized/index.html)。用于比较跨像素复用多跳路径的分布和代价。当前级联合并独立测量。
- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz，2020，[Spatiotemporal Reservoir Resampling for Real-time Ray Tracing with Dynamic Direct Lighting](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)。NVIDIA RTXDI 团队，[Integration](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md#5-pre-sample-local-lights-and-environment-map-optional)。用于核对候选生成、时空重用和最终可见性各自的成本。减少候选属于预算对照。
- Juha Sjoholm，NVIDIA，2022，[Best Practices for Using NVIDIA RTX Ray Tracing](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)。Louis Bavoil，NVIDIA，2025，[Path Tracing Optimization in Indiana Jones](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)。用于审查光学路径的活跃状态、材质特化和遍历分流。现有分段时间戳不提供这些硬件计数。
- Daniel G. Horvitz、Donovan J. Thompson，1952，[A Generalization of Sampling Without Replacement from a Finite Universe](https://doi.org/10.1080/01621459.1952.10483446)。沿用 H63 的按入选概率加权，作用于未归一化辐射及计数和。实际光照还包含观测数归一化、角域合并和时域累积，局部偏差用独立快照复查。着色器在 Tileink 现有序列和稀疏表上独立实现。
