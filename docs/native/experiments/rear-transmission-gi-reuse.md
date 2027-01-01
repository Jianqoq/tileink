# 灯桥镇窗后漫射光路复用

本轮基线为 Tileink `fb332c28c` 和 Lumenfold `49c6dc0`，另带两仓库当时本地已有的 SDK 加载改动。使用同一隔离存档、RTX 4090、驱动 621.47、Vulkan、原生 1920 × 1080 DLAA、ReSTIR DI + ReSTIR GI、SIGMA、漫射及镜面 REBLUR。反射粗糙度上限为 0.85，关闭自适应画质。相机由 `x=8.45349` 到 `11.30349` 再原路退远。贴窗样本为 174 帧，排除截图帧及之后五帧。表中为客户端帧间隔。这一轮没有重新拆分 GPU 阶段耗时。

以前同机位关闭窗后漫射续追可减少约 6.28 ms GPU 时间，搁板侧面的间接光也随之减弱。本轮保留首个后接收面的选灯、可见性、反射、折射和 REBLUR 引导，只试用相容的漫射续追替代独立长路径。闭合介质内的传播、全内反射路径和镜面续追沿用原估计。 [原阶段消融](lumenfold-hybrid-noise.md#近窗接收面照明的成本拆分)

## 候选与测量

- **跨帧屏幕储样**将实际接收面位置及材质签名写入普通 ReSTIR GI 为玻璃留下的空槽，复用一条已有间接路径前验证表面匹配、重新测试到终点的可见性，并变换第一段的立体角。新样本和失效的候选走原续追。3 帧寿命上限用于控制历史滞后。按连续队列块安排刷新，以减少同一 wave 内混跑。另试重投影位置的四个邻格，在相同物体、材质和朝向下选世界位置最接近的一份，再测试遮挡。
- **当帧种子和收集**每个 2×2 格子轮换一个种子像素。第一遍为种子发完整续追，第二遍中其他像素重新计算自己的接收面，在几何相容时重新验证光路连接。失配者发自己的续追。两个派发之间复用同一批的储样，不使用前帧值。
- **世界接收面哈希**用实际接收面所在的世界单元、法线和材质定位候选。单元宽度由接收面的像素足迹和现有 GI 采样半径决定。双缓冲表的每个有效单元每帧由抢占成功的一个线程生成新样本。查询上一帧后仍要重连实际第一段。此变体使用 16 MiB 独立暂存表。
- **世界接收面辐照度均值**沿用哈希单元，将记录改为多个有效帧的漫射照明均值。命中缓存后按实际接收面的漫反射权重回乘，并保留逐像素直接光和遮挡，省去缓存路径的逐像素重连。每单元每帧最多更新一份样本，未积累足够历史的接收面走完整路径。

| 方案 | 贴窗 FPS | 贴窗均值 ms | 贴窗 P95 ms |
| --- | ---: | ---: | ---: |
| 原版第一轮 | 47.994 | 20.836 | 21.809 |
| 跨帧单点 | 48.036 | 20.818 | 21.854 |
| 跨帧四点 | 48.032 | 20.819 | 21.999 |
| 原版复跑 | 47.736 | 20.948 | 22.174 |
| 当帧种子和收集 | 38.678 | 25.855 | 27.534 |
| 世界接收面哈希重连 | 48.137 | 20.774 | 21.916 |
| 世界接收面辐照度均值 | 48.155 | 20.766 | 21.996 |

跨帧单点另用读回构建检查窗后工作队列及储样。在帧索引 540 和 600，窗后队列分别有 1,311,681 和 1,311,620 项。接受复用的是 47,339 和 47,148 项，约占队列 3.6%。这不是所有阴影查询或完整路径的计数。该读回影响帧时，剔除出性能表。首个读回版本误把已消费的票据继续交给帧统计，触发 `UnknownTicket`。修复诊断脚本后重新取得近窗数据。

三种屏幕储样候选的相同贴窗截图中，木顶、书架和玻璃前倒影仍可见，未见明显的轮廓退化。单帧对照不用于证明运动稳定性。基线的 Vulkan 快照 `glass_receiver_roughness_budget`、`glass_refracted_receiver_motion` 和 `large_triangle_gi_reuse` 已在 Release 单线程重新生成。原有 Cycles 图没有重烘焙。本机脚本、隔离源码、日志及截图位于 `artifact/rear-gi/`。

当帧方案增加一次派发并重复玻璃求交，实测慢 5.02 ms。两种世界空间方案分别只省 0.062 ms 和 0.070 ms，幅度小于两次基线之间的 0.112 ms，P95 也未改善。辐照度均值的静止截图保留了玻璃前反射和窗后轮廓。所有候选都从生产渲染代码移除，保留实验数据。窗后独立照明的开销仍在。这些方案没有独立测得阴影查询总数，不能从整帧时间反推每帧节省的射线数。

## Falcor 同配置对照

RTX 4090 与 DX12。用同一生成器导出小房间给两边，保持相机、视场、几何、材质参数和灯面位置一致。空窗是 120 个三角形，第二版加一块 3 cm 厚、IOR 1.5 的封闭透明玻璃，共 132 个三角形。玻璃覆盖约四分之三画面。照明来自一个网格面灯。两套全路径都设为原生 1920 × 1080、1 SPP、表面反弹上限 6、开启 NEE 与 MIS、关闭路径轮盘、降噪、累积和升采样。使用两套程序各自的显示变换。此处的 FPS 由 GPU 平均毫秒换算，测量不含窗口呈现。

Falcor 9.0 使用其 Release 构建、随附 Agility 717 和 Slang。Tileink 日志确认实际加载 Agility 620，普通 DXC 为 1.8.2502.8。分别预热 60 帧，统计 120 帧。Falcor 记录整个 `onFrameRender` GPU 区间，Tileink 汇总该帧的 GPU 提交时间。第二轮反转两套程序及两种场景的运行次序。操作系统 SDK 616 的预跑保存在 `.sdk616` 文件里，排除在表外。

| 模式 | 轮次 | 空窗 FPS | 空窗均值 / P95 ms | 加玻璃 FPS | 加玻璃均值 / P95 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Falcor 全路径 | 1 | 462.22 | 2.163 / 2.503 | 462.75 | 2.161 / 2.451 |
| Tileink 全路径 | 1 | 200.90 | 4.978 / 5.240 | 151.28 | 6.610 / 6.853 |
| Falcor 全路径 | 2 | 449.13 | 2.227 / 2.682 | 446.43 | 2.240 / 2.662 |
| Tileink 全路径 | 2 | 186.40 | 5.365 / 6.000 | 141.86 | 7.049 / 7.437 |
| Tileink ReSTIR DI + GI，关闭降噪和 AA | 1 | 192.96 | 5.182 / 5.489 | 76.13 | 13.135 / 14.050 |
| Tileink ReSTIR DI + GI，关闭降噪和 AA | 2 | 194.41 | 5.144 / 5.508 | 71.80 | 13.927 / 14.617 |

Falcor 两轮的玻璃耗时变化分别为 −0.002 和 +0.013 ms，Tileink 全路径为 +1.632 和 +1.684 ms。Falcor 的 PathTracer 通过当前路径追踪反射与折射，场景里能看到玻璃后面的遮挡和照明。Falcor 官方 RTXDI 示例只着色首个可见面，没有合成透过玻璃看到的房间，排除在等任务对照之外。表中的 Tileink 混合行用于展示此小场景的自身玻璃代价。关闭 NRD 后，该行未启用灯桥镇基线使用的窗后透射重建，不能用它估计正式设置下省掉续追的收益。

两套全路径的四张输出见 `artifact/rear-gi/falcor/paths.png`。逐帧记录、脚本和完整截图在同一目录，复跑在其 `repeat/` 子目录。小房间只验证了加减玻璃的代价，场景复杂度与灯桥镇或 Bistro 相差很大。

## Falcor 全路径耗时差距的拆分

沿用同一小房间、RTX 4090 / 621.47、原生 1080p、DX12、1 SPP、无重建，诊断版 Tileink 仍从 `fb332c28c` 的隔离源码构建并确认实际加载 Agility 620。Falcor 使用同一 9.0 构建。预热 60 帧，表为之后 120 帧的整帧 GPU 均值。Falcor 的 `PixelStats` 在计完时后另采三帧，射线表为三帧每像素均值，排除独立首交 V-buffer 的查询。Tileink 的逐命令标记也放在独立的八帧采样中。这里未测 Tileink 的逐光路射线数、寄存器占用或显存带宽。P95、原始计时、每个变体的启动日志和隔离脚本在 `artifact/rear-gi/falcor/diagnosis/`。

| 6 反弹诊断 | 空窗 ms | 玻璃粗糙度 0.001 ms |
| --- | ---: | ---: |
| Falcor，MinimalPayload，SER 开 | 2.113 | 2.250 |
| Falcor，MinimalPayload，SER 关 | 2.022 | 1.994 |
| Falcor，Default payload，SER 关 | 2.114 | 1.981 |
| Tileink，5 个 NEE-AT 候选 | 5.145 | 6.819 |
| Tileink，2 个 NEE-AT 候选 | 4.269 | 5.720 |
| Tileink，基础选灯，关 NEE-AT 反馈和重采样，保留 MIS | 3.673 | 5.333 |
| Tileink，5 个 NEE-AT 候选，单次 Compute 派发 | 5.533 | 6.412 |

**选灯是已单独验证的最大差异。** 同一个网格灯导入 Tileink 后有 12 个发光三角形，实际启用了 NEE-AT。默认在有资格的路径顶点构造并评分 5 个候选，通常只对最后胜出的一个做可见性。Falcor 此配置使用轻量 V-buffer 加 PathTracer，RTXDI 和 Light Tile RIS 关闭，每个有资格的顶点最多取一个显式灯样本。Tileink 将候选数降到 2，空窗和有玻璃分别省 0.876 和 1.099 ms。关掉反馈与多候选后分别省 1.472 和 1.486 ms。原版逐命令测量的 NEE-AT 统计和归并本身约 0.19 ms，主要差值来自路径着色器中的候选构造、评分和配套逻辑。切换基础选灯会改变估计方差。以上只是性能消融，未作时序画质验收。

**调度差异存在，解释不了三倍。** Falcor 给 MinimalPayload 预留 20 字节，光路状态留在 RayGen 循环，阴影用单独的 inline query。默认着色器给完整 payload 预留 160 字节。关 SER 后，换成完整 payload 的玻璃结果是 1.981 ms，和 MinimalPayload 的 1.994 ms 基本一致。这个案例 SER 没测到收益。Tileink 原版把画面分三条带，每条带一个前段 Compute 和一个续追 Compute。跨派发保存命中、吞吐量、辐射和介质状态。开窗和玻璃的六次 `sampling_step` 分别约 5.21 和 6.62 ms，额外转换约 0.05 ms。取掉队列的隔离版本开窗慢约 0.39 ms，有玻璃快约 0.41 ms。切换接入的着色器变体后，主循环依然耗时，不能把全部差距归给队列或调用数量。

**玻璃使求交与阴影工作的构成改变。** Falcor 的全路径将漫射、高光和透射纳入同一反弹上限。粗糙度 0.001 在它的 `StandardBSDF` 里属于理想 delta 界面。该界面跳过 NEE，默认也不在介质内部直接连灯。Tileink 的 `ti_alpha` 只有在粗糙度为 0 时才产生 alpha 0。正数有 0.001 的 alpha 下限。用同一输入数值会进入不同 BSDF。

| Falcor，SER 开 | 续追求交 / 像素 | 阴影查询 / 像素 | 查询合计 / 像素 | `tracePass` ms |
| --- | ---: | ---: | ---: | ---: |
| 空窗，6 反弹 | 4.742 | 1.990 | 6.731 | 1.826 |
| 0.001 玻璃，6 反弹 | 5.362 | 1.570 | 6.932 | 1.926 |
| 0.12 玻璃，6 反弹 | 5.363 | 2.115 | 7.478 | 2.207 |
| 0.001 玻璃，8 反弹 | 6.257 | 1.941 | 8.198 | 2.225 |

两次界面透射占用共有的反弹预算，阴影查询每像素少约 0.42 条，抵消了新增的部分续追。给玻璃多两跳以后，阴影次数接近空窗，续追明显增多。把玻璃粗糙度提高到 0.12，让 Falcor 真正执行粗糙透射，续追条数基本一样，阴影查询随之增加约 0.55 条。Tileink 的 0.001 与 0.12 测得都约 6.9 ms。Tileink 单独把粗糙度设为 0 降到 6.225 ms。把原玻璃平移到远处使其离开视野，仍实测 5.553 ms，而无玻璃为 5.145 ms。日志确认远处玻璃仍触发全场景支持封闭介质的 shader 变体。这部分慢于空窗的成本与实际透过玻璃的查询分开。

按相同设置复测粗糙度 0.12 和 0.20，继续使用 Falcor MinimalPayload + SER 和 Tileink 默认五候选，两者均为 6 次反弹。Falcor GPU 均值 / P95 从 **2.420 / 2.728 ms** 到 **2.447 / 2.759 ms**，每像素阴影查询从 2.115 到 2.107。Tileink 从 **6.605 / 6.917 ms** 到 **6.616 / 6.838 ms**。两档都走粗糙透射，均值变化小于 0.03 ms，0.20 下两套程序仍相差约 2.7 倍。逐帧数据见 `artifact/rear-gi/falcor/diagnosis/rough-012-control/` 与 `rough-020/`。

把玻璃设为理想界面并采用基础选灯的组合对照，Tileink 为 **4.400 ms**、P95 **4.679 ms**。同输入的 Falcor 原生单灯候选、关闭 SER 为 **2.165 ms**、P95 **2.372 ms**。两边仍使用各自的 MIS、BSDF 和采样序列。这次约 2.24 ms 的剩余差距集中在路径着色区间，具体由材质求值、遍历还是编译出的硬件执行效率贡献多少，当前数据未能分辨。

这些消融之间会有交互，不能把各项收益直接相加。续追队列、payload、SER 和 NEE 配置都仅在隔离实验中调整。Falcor 首轮在同一进程连续切换着色设置时遇到 Slang 的 `reference to deleted symbol`，失败的 8 跳样本未计入统计，改用每组独立进程后成功。Tileink 初次在复制渲染器以后开启逐命令标记，记录为空。新建带标记的上下文后复核成功。隔离改动记录位于 `artifact/rear-gi/falcor/tileink-diagnosis.patch`。产品代码未修改。

## 资料与实现边界

- Alexey Panteleev（NVIDIA，2020）《Rendering Perfect Reflections and Refractions in Path-Traced Games》说明主表面替换为何要保留真实接收面以及分别处理透射和反射。试验保留 Tileink 已有的透射引导。 [NVIDIA](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)
- Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni（2021）《ReSTIR GI: Path Resampling for Real-Time Path Tracing》及 NVIDIA RTXDI 团队的 GI 集成指南用于核对重连的立体角变换和终点可见性。屏幕候选直接使用项目已有的 RTXDI 3.2 储样格式。Tileink 独立实现候选选取和接收面光路记录。这些候选没有使用完整的 ReSTIR GI 多候选权重校正，近邻相容性只是局部重连的近似。 [论文](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)
- NVIDIA RTX 团队的《SHaRC Integration Guide》用于核对稀疏更新、独立查询和缓存终止的职责。世界接收面重连与辐照度均值均由 Tileink 独立实现。重连试验存储局部光路，均值试验存储接收面间接光。 [SHaRC 指南](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)
- NVIDIA GameWorks 的 Falcor 9.0（`759aad033ff610fb0d82c74f7e0a508d0096d5f2`）用于独立执行官方 PathTracer 和 RTXDI 渲染阶段，并核对透射与 RTXDI 首交着色的边界。共用场景生成器与两套测量脚本由 Tileink 单独编写。 [全路径着色器](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang) · [RTXDI 示例](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/scripts/RTXDI.py)
- NVIDIA GameWorks 的 Falcor 9.0 全路径文档、发布说明、`PathTracer` 与 `StandardBSDF` 核对 V-buffer 输入、默认光源采样、payload 上限、delta 粗糙度阈值和反弹计数。Louis Bavoil（NVIDIA，2025）的 SER 与活跃状态分析，以及 NVIDIA 的 SER 技术说明（2022）用于区分工作重排、线程一致性和实际节省的 GPU 时间。Tileink 未引用这些着色器代码，计时和开关消融独立实施。 [Falcor 全路径文档](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/docs/usage/path-tracer.md) · [Falcor 9.0 发布说明](https://github.com/NVIDIAGameWorks/Falcor/releases/tag/9.0) · [Falcor PathTracer](https://github.com/NVIDIAGameWorks/Falcor/tree/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer) · [Falcor StandardBSDF](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [NVIDIA SER](https://developer.nvidia.com/blog/?p=56044)
