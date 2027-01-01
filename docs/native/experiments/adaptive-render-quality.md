# 混合光追自适应画质

基线为 `d35b6d085` 的 Tileink 和 `e0f7113` 的 Lumenfold。旧控制器只有窗后漫射预算。上一轮灯桥镇测得关闭时贴窗约 48 FPS，缩短窗后续追可提升平均帧率，显著超预算的帧仍存在。此次仅接入三个光路的预算变化。 [上一轮玻璃对照](lumenfold-hybrid-noise.md#灯桥镇玻璃自适应画质)

## 控制与光路

`scene3d::adaptive_quality::Controller` 只接收质量范围、初始边际成本估计和已完成帧的时间。选择一次单项调整后，等待对应质量版本的时间样本，更新对边际成本的估计。降档按预计节省时间与画质代价的比例选择。恢复要求连续有余量，跨帧 GPU 反馈携带设置版本。低收益的降档或超预算的恢复可回退，进入短期冷却。等值区间锁定该项。阈值和优先级属于实现策略，起始排序对不同场景没有普适的画质损失保证。

现有透射接收面引导、玻璃覆盖率和漫射截断均保留。粗糙反射覆盖率接在逐像素 GI 的不透明反射储样入口，只在镜面 REBLUR 能填补缺失命中时允许缩减，至少保留 2×2 支持锚点。路径穿过玻璃的光学规则、镜面以及直接阴影不进入控制器。ReSTIR GI 用现有轮盘的随机维度对第一段之后的续追抽样。多个轮盘条件合并成一个生存率，保留样本用其倒数补偿。储样的几何域和格式保持，候选的方差会变化。Lumenfold 的 F7 首页显示模式、目标帧数和高级入口，每个世界的 Rust 会话持有控制器。

Epic Games《Dynamic Resolution in Unreal Engine》（5.9）的 GPU 帧时历史和快速降档用于控制反馈。Unity Technologies《Modifying asset quality with scalers》（6000.5）用于核对可调范围与当前瓶颈、画质代价的优先级。Thomas A. Funkhouser 和 Carlo H. Séquin（SIGGRAPH 1993）的约束画质优化用于区分逐项性价比和固定档位。Matt Pharr、Wenzel Jakob 和 Greg Humphreys《Physically Based Rendering》第四版（2023）的轮盘说明用于核对概率补偿的均值及方差。参考 Ouyang 等（2021）及 NVIDIA RTXDI 团队的 GI 指南核对候选和储样复用的边界。控制器、概率上限和 F7 接入均为 Tileink 独立实现。 [Epic](https://dev.epicgames.com/documentation/en-us/unreal-engine/dynamic-resolution-in-unreal-engine) · [Unity](https://docs.unity.com/en-us/engine/6000.5/manual/analysis/runtime-performance-scaling/adaptive-performance/performance-metrics/scalers/introduction) · [Funkhouser 与 Séquin](https://www.cs.princeton.edu/~funk/sig93.pdf) · [PBRT 4e](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency#RussianRoulette) · [Ouyang 等](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI GI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)

## 固定路线复测

灯桥镇沿用冻结存档中 `x=8.45349` 到 `11.30349` 的玻璃往返路线。Bistro Outside 重播原实验的 120 帧周期、轨迹原点 179，横向位移 0.4、纵向 0.25，最大偏航变化 0.035 rad。两场景均保留原生 1920 × 1080 DLAA、ReSTIR DI + ReSTIR GI 和原来的 NRD 通道。固定档的粗糙不透明反射以 50% 为起点。自适应目标 60 FPS，窗后漫射、粗糙反射和 GI 续追范围分别为 0%–100%、25%–50% 和 50%–100%。 [Bistro 原轨迹](bistro-render-graph-timing.md#bistro-固定移动轨迹)

第一次隔离编译遗漏了上一版玻璃着色器，宿主日志显示玻璃预算达到最低，但贴窗截图与旧图几乎一致。这批数字只能验证 F7 和宿主接线，作为无效性能对比保留。Bistro 首次启动按名称选设备失败，使用本机默认 Vulkan 设备成功。后续构建同步完整 `src/native`、`src/shaders` 与 `build`，避免从缓存源码继承旧阶段。

完整构建使用 RTX 4090 和 Vulkan。灯桥镇的 FPS 与 P95 来自 Minecraft 客户端。Bistro 由共享的 `reference_trace` 测试宿主离屏重放，表中使用 CPU 录制加等待 GPU 完成的时间，并单列纯 GPU 时间。Bistro 在该机位没有独立 SIGMA 主灯阴影阶段，直接光的可见性和阴影查询仍启用。性能采样与逐帧画质读回分开。每个 Bistro 档位预热 60 帧并测 240 帧。灯桥镇性能统计忽略四个截图帧及各自之后五帧。

| 路段与计时口径 | 固定 FPS / P95 ms | 自动 FPS / P95 ms |
| --- | ---: | ---: |
| 灯桥镇 靠近 | 52.72 / 22.68 | 58.19 / 21.02 |
| 灯桥镇 贴窗 | 47.97 / 21.92 | 59.61 / 20.86 |
| 灯桥镇 退远 | 55.80 / 21.53 | 61.53 / 21.12 |
| 灯桥镇 恢复 | 69.22 / 15.82 | 64.30 / 17.90 |
| Bistro 录制加等待 | 60.09 / 17.70 | 60.49 / 17.69 |
| Bistro GPU | 62.84 / 17.02 | 62.63 / 17.04 |

贴窗时自动提高了平均帧率，P95 仍高于 60 FPS 对应的 16.67 ms。本轮退远后自动档的帧率低于固定档，单轮的波动和当时的质量设置不能分开归因。退远截图与固定档的全帧逐通道 RGB8 平均绝对差为 0.104，P99 为 1。贴窗帧这一差异为 2.64，P99 为 20，主要变化是玻璃内道具及书架下方的间接填光下降。窗格实际折射、反射轮廓与直接阴影仍按原管线计算。Bistro 基线的 GPU 平均已达到 60 FPS，自动档 240 帧中 209 帧保持三个上限，剩下的帧尝试减少窗后漫射。未见整帧 GPU 提升。两组 Bistro 整段未报告历史重置，驱动显存末帧为固定 6200 MiB、自动 6209 MiB。此轮未统计各光路的阴影光线数量或启动逐派发计时。

画质和性能产物位于 `artifact/lumenfold-settings-ui/adaptive-quality/`。使用实际加载的 `GI=ReSTIR GI`、原生 DLAA 和 NRD 通道作为回放检查条件。隔离实例核对了首页只显示模式、帧率字段和高级入口，实测输入 170 留在首页，169 可以进入高级页，并确认模式专属范围可访问。

另录灯桥镇三个短窗口合计 32 张对位图，以及 Bistro 每三帧采样的 41 张对位图。把固定与自动图同帧相减，再对相邻采样的残差求变化幅度，以区分时域变化和固定曝光差。先缩至 512 × 288 并用 1 像素高斯滤波。全帧平均残差变化的样本最大值为灯桥镇 0.47、Bistro 0.36 个 RGB8 码值。Bistro 的采样间隔可能漏掉单帧变化；这些指标也会受到移动物体轮廓和独立采样噪声影响。观察了灯边、窗格、书架和 Bistro 路缘，在这些样帧中未见新增的明显闪斑。窗后逐步变暗和退远后恢复，是续追长度调节带来的可见差别。逐帧读回会影响运行状态，因此移动采样轮次的帧时单独保留，不计入上表。成片对照为 `town-motion.webp`、`bistro-motion.webp` 和 `town-motion-transition.png`。

通过了 Tileink 的三项 release 单线程自适应测试、Lumenfold 的范围和 ABI 配置测试、release Clippy 与 Java 编译。在 Vulkan 单线程以固定预算和三项下限分别复测 `glass_refracted_receiver_motion`、`large_triangle_gi_reuse`，并和已有 Cycles 8192 SPP 参考并排查看。第一个场景固定与最低档的平均 RGB8 差为 0.189，P99 为 1，第二个场景输出像素一致。对照图为 `focused-snapshot-check.png`。未更新原有参考图。

后续将目标帧数改为滑块。在灯桥镇的实际客户端核对了 30 FPS 和 169 FPS 两端及 F7 首页显示，验证后恢复 60 FPS。
