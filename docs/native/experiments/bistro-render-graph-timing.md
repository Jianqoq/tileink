# Bistro 混合光追 RenderGraph GPU 计时

## 口径

基线为 `codex/hybrid-restart` 的本机混合光追帧图，工作树基于 `5f6dc3767`。RTX 4090、Windows、驱动 621.47。DX12 确认 Agility 620 已载入。固定 DXC 1.8.2502.8 和可选续追 DXC 1.9.2609.5 的本机路径。

Bistro Outside，固定相机、灯光时刻和曝光，Hable 色调映射，分辨率 1920 × 1080，硬件光追，7,386,522 个实例化三角形，191,446 个 OMM 三角形。混合光追使用三层级联、8 个初始方向、16,384 个一级探针槽、四次透射层限制、六次光学事件上限、NRD 双路和 DLAA。路径追踪使用 1 SPP、六次反弹、路径轮盘和 RR F。路径和混合使用各自的重建方式。此处比较两种实际配置的 GPU 成本。

每轮预热 30 帧，测 60 帧。性能表使用仅启用提交总计时的回放。对照按 A/B/B/A 原顺序执行，每侧合计 120 帧。帧率为 1000 除以平均 GPU 帧时间，P95 取样本分位数，显存是设备上报在采集窗口内的峰值。详细阶段用独立的 60 帧，汇总命令区间和显式屏障区间。阶段之和与提交总计时是两个口径。

## 定位与试验

前侧探针在 DX12 为 10.281 ms、Vulkan 为 9.859 ms，约占详细采集的 38%。该阶段包含追踪、次级材质求值与选灯、光线续追，以及向级联区间写入结果。两端的级联合并派发平均只有 0.14 ms。这里的阶段级证据还不能单独量化每项求交和材质计算的成本。

主灯分支特化试验仅在场景没有独立主方向灯时，为探针编译常量零主灯照度。它保留其余灯光、天空与随机序列。前侧探针在 DX12 变为 10.489 ms、Vulkan 变为 9.924 ms。DX12 A/B 的全帧平均分别为 26.588/26.794 ms，P95 为 28.222/28.350 ms，显存峰值为 5508.1/5512.1 MiB。Vulkan 分别为 25.951/25.970 ms、28.010/27.637 ms、6028.0/6230.2 MiB。没有可重复的提速，撤回此特化。Vulkan 的显存数字来自单次设备用量峰值口径，尚未归因到具体资源。

接收面复用试验沿用原有的 G-buffer 法线、世界位置、取整和区间计数。前侧探针用同一个已读取的接收面组成各层的键，按四倍方向数和逐层两倍网格间距递推布局地址。网格容量下限与其他阶段查询保持相同。改动独立于主灯试验，保持原有射线、采样权重、随机数和缓冲布局。

## 全帧结果

| 后端 | 模式 | 平均 GPU 帧时（ms） | GPU FPS | P95（ms） | 峰值显存（MiB） |
| --- | --- | ---: | ---: | ---: | ---: |
| DX12 | 混合基线 | 26.705 | 37.45 | 28.321 | 5515.1 |
| DX12 | 接收面复用 | 26.564 | 37.65 | 27.870 | 5515.1 |
| DX12 | Tileink 路径追踪 / RR F | 11.871 | 84.24 | 12.596 | 5193.7 |
| Vulkan | 混合基线 | 25.792 | 38.77 | 27.346 | 6032.3 |
| Vulkan | 接收面复用 | 25.307 | 39.51 | 26.696 | 6024.2 |
| Vulkan | Tileink 路径追踪 / RR F | 11.392 | 87.78 | 12.137 | 5519.6 |

DX12 的两次基线平均为 26.982 和 26.428 ms，两次候选平均为 26.383 和 26.745 ms。平均变化 −0.141 ms 落在回放波动内。Vulkan 的两次基线平均为 25.615 和 25.969 ms，两次候选平均为 25.442 和 25.173 ms，平均省 0.485 ms。接收面复用保留。单个场景的收益不可外推到其他配置。

路径追踪的追踪提交为 DX12 9.325 ms、Vulkan 8.901 ms，RR F 为 2.524 和 2.469 ms。两端的路径计划均为 `RayGeneration`、单次传输派发，日志包含实际 `RTXPT Ray Reconstruction` 提交。详细计时没有使用 Falcor 的数据。

## 混合光追阶段时间

| 阶段 | DX12 前 → 后（ms） | Vulkan 前 → 后（ms） |
| --- | ---: | ---: |
| 首交相机求交（图外） | 0.430 → 0.438 | 0.411 → 0.411 |
| 光源提议 | 0.051 → 0.050 | 0.047 → 0.048 |
| G-buffer 与蓄水池 | 0.693 → 0.698 | 0.690 → 0.695 |
| 直接光 | 3.971 → 4.244 | 4.010 → 3.996 |
| 环境遮蔽与工作队列 | 0.315 → 0.308 | 0.291 → 0.293 |
| 级联表清零 | 0.009 → 0.009 | 0.008 → 0.008 |
| 前侧探针 | **10.281 → 10.410** | **9.859 → 9.619** |
| 后侧接收面探针 | 0.883 → 0.961 | 0.652 → 0.649 |
| 级联区间合并 | 0.138 → 0.148 | 0.143 → 0.129 |
| 漫射降噪输入打包 | 1.908 → 1.874 | 2.022 → 2.014 |
| 漫射降噪 | 0.723 → 0.737 | 0.757 → 0.758 |
| 基础光照 | 0.611 → 0.621 | 0.659 → 0.655 |
| 光学前段 | 0.493 → 0.468 | 0.441 → 0.440 |
| 光学续追 | 3.976 → 4.051 | 3.866 → 3.622 |
| 光学解析 | 0.244 → 0.255 | 0.242 → 0.242 |
| 镜面降噪 | 0.621 → 0.642 | 0.623 → 0.619 |
| 光照合成 | 0.519 → 0.505 | 0.562 → 0.547 |
| DLAA 重建 | 0.637 → 0.652 | 0.655 → 0.629 |
| 显示变换（图外） | 0.027 → 0.023 | 0.019 → 0.019 |

该回放没有主方向灯，独立 SIGMA 阴影阶段未执行。Vulkan 单次详细采集的光学续追也有变化，接收面复用只修改探针写入。阶段间同时变化的数值不能全部归因于这个改动。

## 图像验证

Bistro 固定机位的两端均检查整图和像素差。RGB8 的全图平均绝对通道差，DX12 前后两次为 0.039 和 0.032，基线重复为 0.034。Vulkan 前后两次为 0.032 和 0.028，基线重复为 0.034。两端 99% 的通道差均不超过 1/255。较大的单像素差异位于右侧路灯的高反差边缘，放大检查未发现连续的轮廓偏移。该回放支持对固定机位画面的判断，未评估相机运动质量。原始帧、计时和前后拼图存于工作树的 `artifact/render-graph`。另逐一核对了允许的探针容量、方向数与一至六层的整数地址公式。

DX12 与 Vulkan 单线程 Release 验证均通过 `hybrid_split_intervals_keep_indirect_energy_and_forget_disappearing_surfaces`、`hybrid_front_probe_samples_a_mirror_light_once` 和 `gpu_profile_follows_the_submission_not_the_current_context_setting`。`cargo fmt` 与两个后端的 Release Clippy 通过，Clippy 仍报告仓库已有告警。

## 直接光的最近遮挡搜索

此轮以接收面复用版本为基线，场景、资产、画质和前文的 A/B/B/A 采样一致。D113 修复后，局部灯的漫射降噪输入需要最近的实际遮挡距离。旧硬件循环在着色器里记最近实心命中，但一直让硬件搜到原光源距离。确认实心命中可以把剩余搜索缩短到这个距离，同时允许更近的命中替换它。透明候选未确认，继续合成原覆盖率。这个改动适用于所有真实阻断光线的命中，沿用原出发面、光源端点和裁切判定。 [D113 修复记录](../snapshot-review.md#d113--occluded-samples-at-diffuse-contact) · [Microsoft DXR `CommitNonOpaqueTriangleHit`](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-commitnonopaquetrianglehit) · [Khronos Vulkan Ray Closest Hit Determination](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html#ray-closest-hit-determination)

| 后端 | 平均 GPU 帧时（ms） | GPU FPS | P95（ms） | P99（ms） | 峰值显存（MiB） | 直接光阶段（ms） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 26.950 → 24.450 | 37.11 → 40.90 | 28.368 → 25.806 | 29.247 → 27.612 | 5519.2 → 5512.1 | 4.340 → 1.737 |
| Vulkan | 25.496 → 23.319 | 39.22 → 42.88 | 27.012 → 24.822 | 28.633 → 25.717 | 6032.1 → 6036.1 | 4.202 → 1.670 |

两端完整帧的四次无详细标记采样分别为 DX12 26.844 / 24.256 / 24.643 / 27.056 ms，Vulkan 25.382 / 23.313 / 23.325 / 25.611 ms。直接光列来自另外的带阶段标记短测。全帧省 2.50 / 2.18 ms，保留实心命中确认。软件 BVH 沿用其原有的求交与覆盖计算。

两端各通过四项单线程 Release GPU 检查，覆盖面灯接触阴影、太阳半影、分数透明覆盖及 OMM 与精确裁切对照。`TILEINK_REQUIRE_NRD_CONTROLS=1`。本机同时核对 375,000 种合成候选顺序及覆盖组合，遮挡距离和透过率输出相等。Bistro 的两端前后图检查未见阴影轮廓偏移，99% 的 8 位 RGB 通道相差至多 1 个色阶。格式检查和两端 Release Clippy 通过。

### Bistro 固定移动轨迹

原生 1080p，沿导出机位的本地横轴正弦往返 0.4 个场景单位，沿深度轴往返最大 0.5 个场景单位，叠加 ±0.035 弧度偏航。固定曝光和光照，预热 60 帧后记录一整周期 120 帧。GPU 计时未开启阶段标记。这是当前室外轨迹基线。计时口径为离屏提交，未覆盖呈现、跨室内外轨迹或 Lumenfold 宿主。

| 后端 | 模式 | 平均 GPU 帧时（ms） | GPU FPS | P95（ms） | P99（ms） | 峰值显存（MiB） |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 混合 | 24.422 | 40.95 | 25.981 | 27.572 | 5512.9 |
| DX12 | 全路径 RR F | 11.858 | 84.33 | 12.963 | 13.475 | 5197.4 |
| Vulkan | 混合 | 23.357 | 42.81 | 26.909 | 29.133 | 6032.0 |
| Vulkan | 全路径 RR F | 11.413 | 87.62 | 12.097 | 12.688 | 5516.6 |

120 GPU FPS 对应 8.33 ms。当前混合档的静止和室外移动测量均还未满足两端门槛。原始结果见工作树 `artifact/render-graph/{dx12,vulkan}-motion-{hybrid,path}`。

## 探针工作分配与可比较的研究

当前用 `hy_prepare` 按可见接收像素分类，wave 内前缀计数把任务写到队列两端。每个有效的 `hy_probe` 线程消费一个任务。普通任务对一次随机方向做初始求交，随后按命中求值和选灯，部分路径有后续求交及平面镜光源连接。粗糙表面可用联合任务复用反射结果。`directions` 配置控制区间的角度桶数，多个任务可以写入一个桶，线程不会逐桶发射同样数量的射线。任务不按射线方向排序。当前分阶段时间仍包含多种次级查询。

在同一静止 Bistro 回放的第 90 帧结束后，独立诊断读回了 GPU 工作缓冲的前两个计数。DX12 为 1,964,587 个前侧任务、89,049 个后侧任务，Vulkan 为 1,964,547 和 89,049。两端前侧任务均约占 2,073,600 个输出像素的 94.7%，前后合计约占 99.0%。在漫射 NRD 有效范围内，当前 `hy_support` 对普通漫反射禁用相邻样本的直接复用，要求各像素有自己的估计。计数表示真实入队任务，射线总数还受无效方向、遮挡与续追影响。诊断读回在正式计时窗口之后，未进入生产渲染管线。 [分类与接收面共享](../../../src/shaders/hybrid/occlusion.hlsli) · [队列写入](../../../src/shaders/hybrid/work.hlsli) · [探针消费](../../../src/shaders/hybrid/cascades.hlsli)

下面的原始资料用于区分减少样本数、降低命中着色成本与改善执行一致性。此轮保留现有采样分布和探针更新策略。

- Zander Majercik、Jean-Philippe Guertin、Derek Nowrouzezahrai、Morgan McGuire，2019，[Dynamic Diffuse Global Illumination with Ray-Traced Irradiance Fields](https://jcgt.org/published/0008/02/01/) 与 Zander Majercik、Adam Marrs、Josef Spjut、Morgan McGuire，2021，[Scaling Probe-Based Real-Time Dynamic Global Illumination for Production](https://research.nvidia.com/publication/2021-05_scaling-probe-based-real-time-dynamic-global-illumination-production)。用于规划有界探针更新及按状态跳过对画面无贡献的探针，不沿用 SDK 的代码。
- Guillaume Boissé 等 AMD GPUOpen 团队，2022，[GI-1.0](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf) 与 AMD GPUOpen [Brixelizer GI 1.0.1](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/brixelizer-gi/)，以及 Kenta Eto、Sylvain Meunier、Takahiro Harada、Guillaume Boissé，2023，[Real-Time Rendering of Glossy Reflections Using Ray Tracing and Two-Level Radiance Caching](https://gpuopen.com/download/SA2023_RealTimeReflection.pdf)。参考光路命中后用世界空间缓存获取漫反射或粗糙反射的低频照明，按路径需要保留真实求交。此轮未移植这些方案。
- Fengqi Liu 等，2023，[Generate Coherent Rays Directly](https://arxiv.org/abs/2310.07182)。直接生成相近方向可避免排序，但要管理相关采样带来的噪声。Daniel Meister、Jakub Bokšanský、Michael Guthe、Jiří Bittner，2025，[On Ray Reordering Techniques for Faster GPU Ray Tracing](https://arxiv.org/abs/2506.11273)。作者在 RTX 遍历中看到孤立的加速，加入重排成本后很难收回全部收益。Tileink 旧实验已试过方向代理与 SER，当前先量有效任务规模。 [旧试验](bistro-hybrid-lanes.md)
- Jack Tollenaar，[Split Radiance Cascades](https://www.jacktollenaar.top/articles/split-rc.html#basic-optimizations--improvements)，查阅于 2026 年。参考按单探针写入序号使用 R2 或蓝噪声、降低每帧接收像素覆盖并验证收敛，以及分开统计追踪、写入和级联。作者在 San Miguel 的实现报告约 2 ms 级联处理、约 13 ms 光追、约 2 ms 写入。其场景、设备和预算与 Bistro 不同。 [作者实测](https://www.jacktollenaar.top/articles/split-rc.html#performance)
- entropylost 维护的 Chandra 参考实现，2026 年查阅。先按探针统计射线数、跨层分配序列区间，再由可见像素发射首条射线。可选追加射线独立限制密度。使用这一分工分析 Tileink 目前将多段后缀放入同一任务的成本。 [Chandra `trace.rs`](https://github.com/entropylost/chandra/blob/main/src/algorithm/trace.rs)

## 2×2 接收面探针共享试验

基线为 `5f6dc3767` 上的阶段标记、接收面地址优化和实心遮挡命中确认。使用前文的 RTX 4090、驱动 621.47、Bistro Outside 原生 1080p 和光照设置。正式 GPU 时长每次预热 30 帧、测 60 帧，另用独立带标记回放预热 30 帧、测 30 帧。每个变体独立启动。射线队列只在计时结束后读回。

在 RELAX 的有效距离内，当前漫射路径为每像素生成自己的候选。本轮测试同一不透明实例和材质、同一级联单元，并通过现有世界空间共面、距离和法线检查后，从 2×2 的代表接收点共享间接漫射样本。不兼容像素仍可自行追踪。共用既有的局部间接光重建和约束，光学与后侧接收面仍有各自的任务。第二个候选只在已经借到漫射样本的像素上把必要的光泽改交独立反射。两者都改变样本密度或分工，属于新估计方案验证。源码和命令暂存于 `artifact/render-graph/candidate`、`measure-sparse.ps1` 和 `measure-sparse-motion.ps1`。

| API / 模式 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 最后一帧前侧任务 | 前侧探针 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 逐像素基线 | 23.410 | 42.72 | 23.793 | 5506.7 | 1,964,587 | 10.052 |
| DX12 合格接收面共享 | 19.325 | 51.75 | 19.700 | 5502.6 | 1,189,686 | 5.975 |
| DX12 再独立部分反射 | 19.107 | 52.34 | 19.482 | 5511.3 | 1,160,806 | 5.845 |
| Vulkan 逐像素基线 | 22.282 | 44.88 | 22.668 | 6036.1 | 1,964,547 | 9.444 |
| Vulkan 合格接收面共享 | 18.119 | 55.19 | 18.471 | 6032.3 | 1,189,667 | 5.623 |
| Vulkan 再独立部分反射 | 18.004 | 55.54 | 18.409 | 6037.1 | 1,160,784 | 5.517 |

在固定机位 RGB8，全图平均通道差的共享候选在 DX12 为 1.020、Vulkan 为 1.043。独立反射进一步变为 1.183 和 1.205，两端的 P99 通道差各为 9。它相对于共享候选的整帧变化仅约 0.1–0.2 ms，因此移动轨迹采用第一组接收面共享候选。

| 固定移动轨迹 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12，逐像素 → 共享 | 23.356 → 19.187 | 42.82 → 52.12 | 23.775 → 19.732 | 5513.5 → 5508.4 |
| Vulkan，逐像素 → 共享 | 22.812 → 18.522 | 43.84 → 53.99 | 26.493 → 21.501 | 6026.0 → 6024.2 |

同一轨迹预热 60 帧、测 120 帧。计时停止后沿轨迹继续运行并保存 12 个匹配帧。RGB8 配对平均通道差为 1.154 和 1.157，P99 均为 9。相邻显示帧平均通道差 DX12 6.512 → 6.511、Vulkan 6.512 → 6.508，这个统计也包含相机运动。两端最大的 32×32 区块平均差均在画面最右侧的石墙，分别为 10.87 和 11.00。该差异跨后端出现，不能用整图平均近似相同来判断局部画质。原图和裁剪位于 `artifact/render-graph/*-sparse-motion-*`。

首个保存帧的最大差异区在共享候选中出现额外黄亮斑，区块有符号 RGB8 平均差在 DX12 为 +18.90、Vulkan 为 +19.01，随后沿轨迹衰减。前侧任务减少约 39%，固定与移动均省约 4 ms。现有重建路径把共享数据送入按像素独立样本设计的 RELAX，局部异常尚不能归因到特定的原始光路或滤波阶段。仅保留实验结果。后续验证应保留独立支持样本、给缺失信号实际置信度，并用本段活动机位检查局部回归。120 FPS 门槛依旧未满足。

共享候选在两个后端通过间接光遮蔽记账、面积光接触阴影和平面镜光照各一项单线程 Release GPU 测试。简化试验通过，Bistro 的额外亮斑仍是阻止启用默认配置的证据。原始记录在工作树 `artifact/render-graph/sparse-test-*`。移动首帧局部拼图为 `artifact/render-graph/sparse-motion-edge-comparison.png`，上排 DX12，下排 Vulkan，左基线，右候选。

### 依据

- Guillaume Boissé 等，AMD GPUOpen，2022，[GI-1.0，第 2.1 节与第 10 页](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf)。参考稀疏探针、按深度和法线加权、拒绝不在接收面附近的探针。本轮独立实现了受限的临近接收面共享，保留自身已有的网格和重建路径。
- Jack Tollenaar，[Split Radiance Cascades，Basic optimizations & improvements](https://www.jacktollenaar.top/articles/split-rc.html#basic-optimizations--improvements)。少射线可减少成本，伴随收敛与移动覆盖的取舍。与前节 Chandra 方向分配核对，本轮独立控制接收面覆盖率，方向生成使用原序列。
- NVIDIA RTX 团队，[NRD 4.18.0，Performance optimization](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#performance-optimization)及 [`NRDSettings.h`](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)。核对棋盘格和降分辨率模式的输入打包条件。当前候选通过空间复用提供全尺寸输入，不使用该可选 SDK 路径。与项目旧实验 [qa54、qa55 和 qa121](bistro-hybrid-transport.md) 的区别是减少实际入队数，未共享随机方向或修改主次级随机序列。

## 共享样本与 RELAX 历史诊断

复测同一 Bistro Outside 移动轨迹，RTX 4090 / 621.47、原生 1920×1080、硬件求交与 OMM、前后侧探针、光学事件上限 6、RELAX、REBLUR 和一次 DLAA。回放的独立主方向灯阴影阶段未执行。实际 DX12 Agility SDK 为 620，两端用普通 DXC 1.8.2502，Probe Trace 使用 inline 求交。基线仍为 `5f6dc3767` 上的帧图标记、接收面地址复用和实心遮挡命中确认。每组预热 60 帧、计时 120 帧、再输出 12 帧。只在截图期间，逐帧复制右侧墙面附近 160×128 的原始探针和借用标记，以及 RELAX 的实际输入与输出。复制插在 RELAX 前后，共用的暂存图尚未被 REBLUR 覆盖。

在原 2×2 共享上测试两个独立实现。去重只防止局部重建的盘内采样重复加入中心探针。独立邻居在借用像素上优先用通过原有几何检查的其余探针，找不到时回落到代表样本。两者均保留相同的射线任务和命中距离编码，既未改 NRD 设置，也未加入新的历史。此试验比较局部样本权重与着色残差，距离未随权重重新估计。

| 后端 | 模式 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 首帧墙面 RGB8 有符号均差 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 逐像素 | 23.459 | 42.63 | 23.852 | 5511.0 | 对照 |
| DX12 | 2×2 共享 | 19.281 | 51.86 | 19.710 | 5508.6 | +18.89 |
| DX12 | 去重 | 18.874 | 52.98 | 19.302 | 5511.1 | +18.91 |
| DX12 | 独立邻居 | 18.856 | 53.03 | 19.323 | 5510.9 | +19.80 |
| Vulkan | 逐像素 | 22.549 | 44.35 | 25.254 | 6025.2 | 对照 |
| Vulkan | 2×2 共享 | 18.412 | 54.31 | 21.192 | 6024.2 | +19.02 |
| Vulkan | 去重 | 18.368 | 54.44 | 21.159 | 6037.9 | +19.01 |
| Vulkan | 独立邻居 | 18.497 | 54.06 | 21.708 | 6038.6 | +20.00 |

DX12 和 Vulkan 的逐像素前侧任务分别为 1,964,630 和 1,964,708。三种共享模式都是 1,188,308 和 1,188,374。后侧均为 88,867。计数单位是完整入队任务，单个任务内的可见性和连灯影线没有单独计数。相同 32×32 墙面区域首帧，2×2 共享的 RELAX 输入线性亮度均差两端约 −0.008，输出分别为 +0.014 和 +0.015。之后输出的偏差逐渐衰减。两端去重的整图误差和黄斑几乎相同，独立邻居的全图平均绝对通道差由约 1.15 增至 1.32。两项候选均留在实验。帧时次序较近的差值只有一次短测，不能用来确定比原共享更快。


DX12 补采固定原轨迹相位和全局帧索引，预热 60 帧、计时 84 帧，随后保存第 144–191 帧。第 169 帧，逐像素和共享版在 (1902, 602) 取得完全相同的高亮原始样本，线性亮度 3637.10、第一命中距离 13.27。逐像素版送入 RELAX 的这一 2×2 区域只有一个输入超过 1，峰值 281.78。共享版三邻像素的借用标记均为 2，四个输入亮度分别为 850.73、540.23、913.08、655.77。第 170 帧该块输入已接近正常，32×32 墙面内的 RELAX 输出仍比基线高 0.038。由此确认极端样本在接收面重建中扩散，再进入时域输出。该样本经过的具体光源与反射事件尚未分类。数据见 `artifact/render-graph/sparse-early-metrics.csv` 及 `dx12-sparse-early-*`。根据用户决定结束 2×2 共享试验，转向不改变光路估计量的优化。

回放、原始信号和首帧墙面拼图位于 `artifact/render-graph` 下的 `measure-sparse-recon.ps1`、`sparse-recon-analysis.py`、`*-sparse-recon-*`。拼图从左到右为逐像素、初版共享、去重、独立邻居。

### 依据

- Guillaume Boissé 等，AMD GPUOpen，2022，[GI-1.0，第 2.4.1 节](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf#page=11)。按深度、法线和局部平面筛选探针，讨论同一组探针在附近像素造成结构化误差。这两项试验独立验证单个样本重复和局部支持，未采用 GI-1.0 的双层缓存。
- NVIDIA RTX 团队，[NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/tree/v4.18.0)。核对 hit distance 和未采样像素的棋盘格输入契约。前后复制检测本机既有 RELAX 调用，不改变 SDK 参数。棋盘格输入未在本轮试验。
- Christoph Schied 等，2017，[Spatiotemporal Variance-Guided Filtering](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/)。以时域累积和局部方差估计作为诊断背景，未将该滤波器引入。
- Zander Majercik 等，2019 [DDGI](https://jcgt.org/published/0008/02/01/)、2021 [生产规模 DDGI](https://research.nvidia.com/publication/2021-05_scaling-probe-based-real-time-dynamic-global-illumination-production)及 NVIDIA [RTXGI-DDGI 探针追踪集成](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/docs/Integration.md#tracing-probe-rays-for-a-ddgivolume)。作为重建计划的独立限额探针路线，参考探针更新、命中距离与辐照度查询。本轮未实现 DDGI。

## 末端只求值发光的试验

沿用 `5f6dc3767` 上的帧图标记、接收面地址复用和实心遮挡变体。使用逐像素探针，在原生 1920×1080 Bistro Outside 固定机位短测。RTX 4090 / 621.47，硬件求交、OMM、光学事件上限 6、RELAX、REBLUR 和一次 DLAA。DX12 加载 Agility 620，使用普通 DXC 1.8.2502 的 inline 求交着色器。无独立主方向灯。每次预热 30 帧、采集 60 帧，以基线、候选、候选、基线顺序执行。

`hy_extend` 的末端顶点只可能贡献信号中的自发光，命中距离先照常记录。在候选中，末端没有发光估计时跳过解码。有发光估计时先检查材质行的发光因子与 unlit 标志，其余情况沿用完整材质求值。任何可见自发光、程序材质、反射、透射和命中遮挡继续使用原有路径。上层没有改射线、选灯或重建设置。该试验用 RGB 与强度相乘的结果判断零，正式实现需按各因子是否为零判断，规避先乘再读高动态发光贴图时的小量下溢。无新缓冲分配。源代码在 `artifact/render-graph/candidate`，详见 `measure-terminal-emission.ps1`（首轮）与 `*-terminal-emission-*`（两轮）。

| 后端 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 23.423 → 23.134 | 42.69 → 43.23 | 23.849 → 23.541 | 5512.7 → 5514.0 |
| Vulkan | 22.188 → 22.023 | 45.07 → 45.41 | 22.559 → 22.446 | 6026.4 → 6239.1 |

两个后端的前侧任务为 1,964,587 / 1,964,547，后侧 89,049，两轮每种模式任务计数相同。内部的影线没有另计。本试验只采全帧。固定机位两次前后图像 RGB8 平均绝对通道差为 0.037/0.038（DX12）和 0.030/0.036（Vulkan）。对应基线重复为 0.034 / 0.029，四组 P99 均为 1。检查了原始图及 `terminal-emission-fixed-comparison.jpg`。移动和边界材质未验证。

DX12 两次省 0.247 / 0.330 ms，Vulkan 省 0.203 / 0.126 ms。Vulkan 两次设备用量各增加 210.6 / 214.9 MiB，第一帧前只相差 3.6 / 7.9 MiB。它与这版管线一起出现，具体分配来源仍待核对。保持候选，暂不默认启用。若继续，应先验证更短的材质标志读取路径能否避开这笔显存，并检查贴图自发光、unlit、镜面及移动。

### 依据

- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，《Physically Based Rendering》第四版，[A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)。参考终点只消费发光，把材质散射与发光求值分开。本试验按 Tileink 现有材质行独立实现。
- Khronos [glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#material-emissiveFactor) 用于核对发光因子和贴图的乘法关系。Tileink 的 unlit 与程序材质仍按自身现有语义处理。
- Juha Sjoholm，NVIDIA，[RTX 光线追踪实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)，2022，以及 Samuli Laine、Tero Karras、Timo Aila，[Megakernels Considered Harmful](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)，2013。用于核对昂贵材质分支、候选控制流与寄存器的关系。不能从文献推断本次 Vulkan 显存来源。也核对了 [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags) 和 [Vulkan 光线遍历](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html) 的不透明标志，目前仍使用原有求交路径。

## 次级最近命中恢复原生不透明标志

RTX 4090 / 621.47、Bistro Outside 固定机位原生 1080p、硬件求交与 OMM、光学事件上限 6、RELAX、REBLUR 和 DLAA。无独立主方向灯。基线为 `5f6dc3767` 加帧图标记、接收面地址复用、实心遮挡命中确认。逐像素探针，关闭共享和末端发光实验。DX12 实际加载 Agility 620，两端使用普通 DXC 1.8.2502。本轮只记录完整 GPU 帧时。每种模式独立进程预热 30 帧、采样 60 帧。

`hy_closest` 仍从原精确起点发射相同方向和距离的射线。第一遍让原生标志处理实心实例、OMM 已证明的区域和需要着色器检查的裁切实例。若最近交点属于原实例且现有 `ti_self` 判为出发面或数值接触，则从原点以旧的强制候选流程重查。得到第一候选后才能判断是否需要重查，不能忽略真实折边处的命中。只改次级最近命中，连灯和阴影查询使用原实现。比较仅探针应用、探针与光学都应用，另有把重查放入同一调用点的循环版本。未改变 BVH、光源、随机序列或材质。

| 后端 | 模式 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| DX12 | 基线 | 23.421 | 42.70 | 23.972 | 5510.8 |
| DX12 | 仅探针 | 25.700 | 38.91 | 26.168 | 5497.2 |
| DX12 | 探针和光学 | 26.049 | 38.39 | 26.483 | 5511.2 |
| DX12 | 探针循环 | 32.803 | 30.49 | 33.081 | 5510.0 |
| Vulkan | 基线 | 22.242 | 44.96 | 22.507 | 6020.1 |
| Vulkan | 仅探针 | 24.145 | 41.42 | 24.514 | 6024.2 |
| Vulkan | 探针和光学 | 24.407 | 40.97 | 24.821 | 6024.2 |
| Vulkan | 探针循环 | 30.174 | 33.14 | 30.582 | 6020.1 |

DX12 与 Vulkan 所有上述模式的前侧探针队列保持 1,964,587 和 1,964,547 个任务，后侧都是 89,049。通过原生标志的候选在固定图像的 RGB8 平均绝对通道差约 0.029–0.041，各组 P99 约 1。检查差异最大的裁剪。没有完成运动和切边回归。性能退步使这些变体止于临时试验。

另开一轮着色器计数，只记录探针着色器的最近命中调用和接触重查，两端预热 15 帧、执行 8 帧、读回最后一帧。DX12 记录到 5,168,233 次初查和 2,310,265 次重查，占 44.70%。Vulkan 为 5,168,561 次初查和 2,305,571 次重查，占 44.61%。这些计数跨前后侧探针，连灯遮挡查询不计入，不能把 517 万当成完整路径数。重查率说明为何单独删掉候选着色存在明显代价，尚未将帧时差分解成遍历、动态控制流与寄存器代价。插桩帧时不进入上表。原始数据及裁剪保存在 `artifact/render-graph/*-native-closest-*`，复测入口 `measure-native-closest.ps1` 和 `measure-closest-counts.ps1`。

### 依据

- Microsoft，[DXR Functional Spec，实例标志与 Ray Flags](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#d3d12_raytracing_instance_flags) 与 Khronos Vulkan 工作组，[Ray Opacity Culling 和 Closest Hit Determination](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html#ray-opacity-culling)。核对实例级标志、射线覆盖优先级及最近命中行为。Tileink 根据自身 `record.hlsli` 的 TLAS 标志和 `ti_self` 独立实现这次试验。
- NVIDIA，Juha Sjoholm，2022，[Best Practices for Using NVIDIA RTX Ray Tracing](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/#non-opaque-geometries)。参考减少非实心候选导致的遍历中断，未用指南预测本机速度。

## 次级间接光的探针更新路线

当前 Bistro 的前侧工作约 196 万个完整任务。每个任务还可能包含次级材质读取、连灯遮挡和后续求交。它们应该与计划中的世界探针更新射线分开计数。Tollenaar 的 Split RC 说明也将区间合并与追踪成本分别计时，不能用合并帧时代替整个间接光阶段。 [Jack Tollenaar，Split Radiance Cascades](https://www.jacktollenaar.top/articles/split-rc.html#conclusions)

| 路线 | 证据与适用边界 |
| --- | --- |
| DDGI 型世界探针，固定更新上限 | Majercik、Marrs、Spjut、McGuire 的生产版 DDGI 按探针状态裁剪更新并使用多分辨率体积。RTXGI 的文档另外给出用跨次更新变异系数判断体积能否暂缓更新，并在场景发生变化时重新启用。Tileink 优先验证固定总预算、距离引导可见性和受控失效。 [Production DDGI，2021](https://research.nvidia.com/publication/2021-05_scaling-probe-based-real-time-dynamic-global-illumination-production) · [NVIDIA RTXGI-DDGI Probe Variability](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/docs/DDGIVolume.md#probe-variability) |
| 跨探针空间 MIS | Tuo Chen、Zi-Heng Zhou、Lingqi Yan、Shi-Min Hu 在固定追踪成本下复用相邻探针的射线交点，伴随探针筛选和可见性估计。论文展示的是降低方差和闪烁。Tileink 的速度增益、附加可见性成本、偏差和薄墙误差都需要同预算实测。这项方法适合在已有世界探针更新器后做对照。 [Spatial Multiple Importance Sampling for Real-Time Irradiance Probes，2026](https://www.computer.org/csdl/journal/tg/2026/07/11419929/2eyKFg8N37a) |
| GIBS 表面元素与体积探针 | Henrik Halén、Andreas Brinck、Kyle Hayward、Xiangshun Bei 的 2021 年报告用运行时生成的 surfel 在表面缓存间接光。Diede Apers 的 2024 年生产报告进一步按更新或新移入位置、几何邻近性安排体积探针，明确限制射线。可作为薄墙或近场细节不足时的比较路线。缓存散布、寿命和动态几何会增加实现成本。 [EA SEED，GIBS，2021](https://www.ea.com/seed/news/siggraph21-global-illumination-surfels) · [Frostbite，Shipping Dynamic Global Illumination，2024，第 14 页](https://www.realtimerendering.com/advances/s2024/content/EA-GIBS2/Apers_Advances-s2024_Shipping-Dynamic-GI.pdf#page=14) |

首个限额原型按重建计划每帧 4,096–16,384 条更新射线单独计量，增加实测前先按纯漫反射、联合光泽和后侧折射分类现有工作。保留发光归属和近场镜面/折射路径。不把收敛缓存的间接光当作一批独立像素噪声送入 RELAX。对照需包括薄墙漏光、突然亮灯和移动揭露，原生 1080p 两端分别核对平均、P95 和阶段耗时。以上是原型设计的依据，尚无 Tileink 实现结果。预训练的 Neural Irradiance Volume 和需要注视区域的 FovGI 不进入普通屏幕与动态区块的首轮候选。 [Arno Coomans、Giacomo Nazzaro 等，Neural Irradiance Volume，2026](https://doi.org/10.1111/cgf.70400) · [Ziling Chen、Lu Wang，FovGI-1.0，2026](https://www.sciopen.com/article/10.26599/CVM.2026.9450506)

## 固定预算世界探针首个 GPU 原型

在 `artifact/render-graph/candidate` 独立实现了两层相机跟随的世界辐照度网格。每层 16 × 8 × 16 个环形槽。细层间距是原级联基础间距的两倍，粗层是细层四倍。每层每帧轮转更新 128 个探针。每个更新以 64 个分层球面方向查询，合计每帧严格调度 16,384 条主探针射线。首交最多再发起一个主方向灯和一个局部灯的遮挡查询。记录的主探针射线不含这些影线。两层都在 16 帧内轮到全部槽。原世界单元键逐项验证，环形槽被重新使用时不会继承旧单元的统计。视口历史失效时清场。

辐照度用六个半球方向值存储，使用相同射线形成六组距离的一、二阶矩。着色时使用几何法线、三线性距离、方向矩估计的可见性和世界单元覆盖权重。可用支撑很弱时切到粗层，未覆盖和有效黑分开。上一帧积分后的低频场可给首个间接命中提供后续漫反射，随后另一派发才更新场，避免同帧反馈。背面占半数以上时拒绝探针。目前没有探针重定位、优先刷新移动物体周围探针或精细方向图。首交自发光和天空的直接贡献仍由现有直接光通道负责。间接缓存在现有 RELAX 之后合成。联合光泽工作和后侧折射接收面保留，原型仍给联合任务保留级联写入。

首次 DX12 运行被着色器 ABI 验证拒绝。RELAX 改为独立直接输入后，旧打包阶段仍声明不再读取的级联 UAV。移除该阶段的旧绑定，分开声明世界探针模式的输出版式。世界场只在清零时用完整覆盖的导入，后续帧读写已有持久资源。修正后 DX12 与 Vulkan 均完成回放。

Bistro Outside，RTX 4090 / 621.47，原生 1920×1080、固定相机和快门时刻、同一曝光、硬件求交和 OMM、光学事件上限 6、RELAX、REBLUR 和一次 DLAA。场景没有独立主方向灯。Agility 620 与普通 DXC 1.8.2502。基线是 `5f6dc3767` 加帧图标记、接收面地址复用与实心遮挡确认。每个模式预热 128 帧、计时 60 帧。先取得全帧时间和峰值显存，末帧读取队列数。

| 后端 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 前侧探针任务 |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 23.359 → 15.164 | 42.81 → 65.95 | 23.770 → 15.520 | 5511.5 → 5504.1 | 1,964,630 → 638,477 |
| Vulkan | 22.240 → 14.580 | 44.96 → 68.59 | 22.620 → 14.914 | 6029.1 → 6036.3 | 1,964,708 → 638,520 |

两端后侧接收面均为 88,867 个任务。前侧任务下降约 67.5%，独立世界探针的固定 16,384 条主射线另计。联合光泽任务仍可发出多条光线。设备用量受驻留影响，双层统计表和更新样本显式增加 0.875 MiB。全图 RGB8 平均绝对通道差 DX12 7.63、Vulkan 7.71，P99 分别为 35 和 36。路面和墙脚偏暗，画面右侧局部出现颜色偏移。它是新估计量，静止画质尚不足以启用。整图见 `artifact/render-graph/world-field-bistro-comparison.jpg`，左为 Split RC 基线，右为候选，上 DX12，下 Vulkan。

另外用 128 帧预热、30 帧分阶段计时，结果单独列出。基础光照阶段包含场查询、GTAO 合成、材质权重和直接光合成，不能把整项都归为探针查询。

| 候选阶段 | DX12 ms | Vulkan ms |
| --- | ---: | ---: |
| 世界探针追踪 | 0.061 | 0.065 |
| 方向积分与距离矩 | 0.016 | 0.008 |
| 基础光照与场查询 | 1.207 | 1.339 |
| 保留的前侧联合反射探针 | 2.789 | 2.734 |
| 后侧接收面 | 0.870 | 0.623 |
| 光学续追 | 3.749 | 3.565 |

深一层看画质，Bistro 左侧铺路石区域的 RGB8 亮度由 74.7 → 65.5（DX12）、74.4 → 65.0（Vulkan）。右侧墙脚 RGB8 平均通道从 [106.3, 89.9, 82.2] → [83.5, 84.8, 92.3]，Vulkan 从 [106.4, 90.0, 82.2] → [83.9, 85.2, 92.7]。色偏在两个 API 上一致。彩色间接光缺失或重分布与新估计有关，具体是探针位置、六方向积分、可见性权重还是近场光路简化，需要保持预算逐层核对。静止图无资格证明移动稳定性。

临时几何验收用同一个 64 × 48 场景。镜头只见白色接收面，次级光线另可见一块被点光照亮的红色反射板。插入一层不透光的黑板，再移除反射板并显式增加代次。DX12 与 Vulkan 单线程 Release 均通过。中心 8×8 的线性 RGB，两端开放时同为 [0.4970, 0.0986, 0.0493]，加遮挡后与重置后均为 [0, 0, 0]。这组测试验证一个隔墙布置和显式代次失效，未验证平滑的方向插值或大型场景自动失效。测试在实验副本的 `hybrid_budgeted_world_field_thin_wall_and_reset`，日志为 `artifact/render-graph/world-field-test-*.log`。Bistro 的右墙放大图在 `*-ddgi-wall-crop.png`，候选出现明显的颜色区域边界。

### 依据

- Zander Majercik、Jean-Philippe Guertin、Derek Nowrouzezahrai、Morgan McGuire，2019，[Dynamic Diffuse Global Illumination with Ray-Traced Irradiance Fields](https://research.nvidia.com/publication/2019-05_dynamic-diffuse-global-illumination-ray-traced-irradiance-fields)。参考方向辐照度、几何引导和距离矩插值。六方向简化和双层布局是 Tileink 的独立试验。
- Zander Majercik、Adam Marrs、Josef Spjut、Morgan McGuire，2021，[Scaling Probe-Based Real-Time Dynamic Global Illumination for Production](https://research.nvidia.com/publication/2021-05_scaling-probe-based-real-time-dynamic-global-illumination-production) 与 NVIDIA RTXGI 团队，[DDGI Integration](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/docs/Integration.md#tracing-probe-rays-for-a-ddgivolume)。区分更新方向、距离统计、状态和复用上一帧场。未使用 RTXGI SDK 源码。
- Diede Apers，Frostbite，2024，[Shipping Dynamic Global Illumination](https://www.realtimerendering.com/advances/s2024/content/EA-GIBS2/Apers_Advances-s2024_Shipping-Dynamic-GI.pdf#page=14)。比较优先级更新与固定轮转的成本。首版用固定轮转确定预算，未采用 GIBS 面元。
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，[Split RC v2，2026](https://arxiv.org/abs/2607.20384v2)及 Jack Tollenaar 的 [Split RC](https://www.jacktollenaar.top/articles/split-rc.html#lowering-ray-count)。核对本项目基线已经从可见表面追踪，但仍产生大量接收面任务。Epic [Lumen Technical Details，5.9](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine#surfacecache) 将 Surface Cache 定义为光线命中处查询光照的表面参数化。三者在本轮用于辨别表面稀疏存储与射线预算。未把 Lumen 的 Cards 或 Screen Tracing 混进本试验。

## 可见表面分配与世界探针休眠

在同一实验副本上比较两种独立候选。场景、机位、曝光、采样、降噪和硬件与上一节相同。两个候选都保留独立光学续追及前后两侧接收面，不使光学出射依赖当前屏幕是否看见其命中面。

- 可见表面分配。每帧从 G-Buffer 的 4×4 区域抽取实际可见的不透明漫反射表面。双层世界单元以 GPU 原子操作保留一个表面代表，空单元不发射射线。保留每层最多 128 个探针的轮转预算，投影到表面半球后追踪每探针 64 个方向。插值检查法线、接收与出射平面、距离矩。相同世界键、位置和法线才允许继承探针样本。它仍扫描固定的更新槽，使用单代表的体素记录来验证表面分配。
- 世界探针休眠。固定网格的位置、光照估计和轮转预算与世界探针对照一致。仅首次遇到某个世界坐标时发射最多 26 条几何分类射线，测试半径覆盖该探针支持的三线性单元。近处有正面图元才可提前进入活跃状态，无命中暂眠，所有方向均命中背面则暂时视为埋入几何。后两类的光照追踪为零。相机滚动露出不同世界键时重分类，查询场景标识变化时保守清零再分类。有限方向没有空单元或封闭几何的证明，且试验按整个场景失效，未实现论文的局部动态 AABB 唤醒或探针位置优化。

休眠版首次构建遭遇 Windows 脚本将小节标记写成了非 UTF-8 字节。转成 UTF-8 后，首次 DX12 提交又因分类着色器继承了紧凑表面布局而引用未绑定的接收面。分类内核使用全版式的公共定义，自己只绑定几何和读写统计，无需接收面。

### 阶段计时和画质

计时单位为平均 GPU ms。固定网格有 128 帧预热和 30 帧采集，另外两项有 128 帧预热和 60 帧采集。主射线和分类射线分别计数，为最后一帧。另有前侧联合光学任务约 638,500 个和后侧任务 88,867 个，两组候选均未改变它们，任务会产生不同数量的求交。

| 后端与方案 | 漫反射探针主射线 | 分类射线 | 分配或分类 | 探针追踪 | 方向积分 | 小计 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 固定世界网格 | 16,384 | 0 | — | 0.0610 | 0.0164 | 0.0773 |
| DX12 可见表面 | 832 | 0 | 0.0850 | 0.0563 | 0.0164 | 0.1578 |
| DX12 休眠 | 4,544 | 0 | 0.0085 | 0.0588 | 0.0163 | 0.0836 |
| Vulkan 固定世界网格 | 16,384 | 0 | — | 0.0652 | 0.0083 | 0.0735 |
| Vulkan 可见表面 | 832 | 0 | 0.0555 | 0.0766 | 0.0147 | 0.1468 |
| Vulkan 休眠 | 4,544 | 0 | 0.0071 | 0.0684 | 0.0084 | 0.0839 |

两个 API 的可见表面主射线减少 94.9%，但要为稀疏分配多扫一遍 G-Buffer。固定轮转遍历到 13 个当前有代表的单元，只有这些单元发射射线。当前实现依然派发固定大小的网格。相对于原 Split RC，全画面 RGB8 平均绝对差由固定网格的 7.63／7.71 增至 10.48／10.55，P99 从 35／36 增至 60／60。容易观察到路面和遮棚下的间接光变暗。休眠减少 72.3% 的世界探针主射线，稳态实际分类射线为零，仍有分类派发和同步。休眠与固定网格的全画面 RGB8 平均绝对通道差为 DX12 0.059、Vulkan 0.096。这只衡量相对固定网格的变化，不能验证色偏是否正确。固定网格自身和 Split RC 仍有可见差异。

按画质评审淘汰两种基于世界网格的候选。历史对照归档在 `artifact/render-graph/probe-allocation-world-experiments.html`，保留原始 PNG 和计时数据以便复查。日常对照页改为原 Split RC 的独立试验。

### 全帧复测

用同一测试程序串行重跑固定网格、可见表面、休眠三档，关闭阶段采集以避免混用帧时统计。各档原生 1080p，预热 128 帧、计时 60 帧。DX12 日志确认加载 Agility 620，普通计算着色器固定使用 DXC 1.8.2502。显存是设备局部显存高水位，统计包含不同驻留波动。

| 后端与方案 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 固定世界网格 | 15.813 | 63.24 | 17.259 | 5514.8 |
| DX12 可见表面 | 15.652 | 63.89 | 16.850 | 5505.7 |
| DX12 休眠 | 15.770 | 63.41 | 16.927 | 5505.4 |
| Vulkan 固定世界网格 | 15.578 | 64.19 | 17.141 | 6037.1 |
| Vulkan 可见表面 | 15.301 | 65.36 | 16.344 | 6035.4 |
| Vulkan 休眠 | 16.275 | 61.44 | 18.375 | 6030.8 |

分阶段采集显示两个候选的探针阶段小计均增加。全帧数据跨运行略有波动，DX12 休眠未量出明显提速，Vulkan 该次全帧退步 0.697 ms，不能把事后差值全部归因于 0.007 ms 的分类派发。可见表面无插桩短测快 0.161／0.277 ms，但分阶段结果未支持分配和追踪有稳定节省，画面变化也更大。两项都留在实验副本。全帧短测数据为 `artifact/render-graph/*-plain/run.json`，阶段数据为 `*-ddgi-profile`、`*-surface-field` 和 `*-sleep-field`。

### 本次查阅

- Guillaume Boissé、Sylvain Meunier、Heloise de Dinechin、Matthew Oliver、Pieterjan Bartels、Alexander Veselov、Kenta Eto、Takahiro Harada，AMD GPUOpen，2022，[GI-1.0: A Fast Scalable Two-Level Radiance Caching Scheme for Real-Time Global Illumination](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf)，§2.1、§2.4.1。参考稀疏屏幕探针和接收面深度、法线、平面约束。当前原型将可见表面映射到两层世界单元，为独立实验。
- Henrik Halén、Andreas Brinck，EA SEED，2021，[Global Illumination Based on Surfels](https://www.ea.com/seed/news/siggraph21-global-illumination-surfels)；Diede Apers，Frostbite，2024，[Shipping Dynamic Global Illumination](https://www.realtimerendering.com/advances/s2024/content/EA-GIBS2/Apers_Advances-s2024_Shipping-Dynamic-GI.pdf#page=14)。参考把光照更新挂在已有表面以及维持更新预算的做法。未采用其表面元素生命周期和优先级调度。
- Epic Games，5.9，[Lumen Technical Details](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine#surface-cache)；Freeman、Sannikov、Pitt-Francis，2026，[Split Radiance Cascades v2](https://arxiv.org/abs/2607.20384v2)；Jack Tollenaar，[Split RC](https://www.jacktollenaar.top/articles/split-rc.html#lowering-ray-count)。比较表面命中着色缓存、可见表面探针以及稀疏区间。Tileink 的对照已从当帧表面发射，省去空单元的结果只适用于固定世界网格对照。
- Zander Majercik、Adam Marrs、Josef Spjut、Morgan McGuire，2021，[Scaling Probe-Based Real-Time Dynamic Global Illumination for Production](https://www.jcgt.org/published/0010/02/01/paper-lowres.pdf#page=17)，§6、§7.1。参考静态近邻、离几何过远的休眠，以及分开统计几何射线与完整更新射线。论文中的离屏探针仍可能承担多跳输运。
- NVIDIA RTXGI 团队，[RTXGI-DDGI Integration](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/docs/Integration.md#tracing-probe-rays-for-a-ddgivolume)、[ProbeClassificationCS](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/rtxgi-sdk/shaders/ddgi/ProbeClassificationCS.hlsl) 与 [ProbeTraceRGS 示例](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/samples/test-harness/shaders/ddgi/ProbeTraceRGS.hlsl#L648-L655)。SDK 示例给休眠探针保留固定的几何分类射线。独立原型由世界坐标或几何失效触发分类，没有复用 SDK 源码。

## 在原 Split RC 上暂缓收敛样本更新

场景继续使用原 Split RC 的可见接收面、区间划分、合并、输出和一次 RELAX。上面的世界网格和可见表面世界网格没有参与本次两档对照。传统 DDGI 的空气探针分类在原管线没有可跳过的同类任务，因为队列是在有漫反射的可见表面上建立的。这里试验的是收敛后暂缓更新。

独立原型用两个交替的屏幕历史纹理存放每个像素的漫反射估计、距离、三角形身份、有效样本数和亮度二阶矩。至少有 24 个同接收面的估计，亮度标准误差进入相对阈值后，可暂缓当前帧的纯漫反射任务。历史权重至多为 64 个观测，8×8 小块按不同相位在八帧内重新追一帧。保留玻璃后侧、镜面、联合反射任务和所有直接光路径。相机未加抖动的投影矩阵、求交场景标识、材质或灯光变化即丢弃历史。表面三角形不匹配也立即重新采样。无限期保留旧结果不在本次范围内。

原型的观测来自已有 Split RC 的重建，像素之间有共享的插值贡献。暂缓期间深度或表面法线仍可能随亚像素抖动发生小变化。亮度标准误差是启发式，无法证明低概率光路已收敛。显存额外分配是 `2 × 1920 × (2 × 1080) × 16` 字节，即 126.6 MiB，包含两个完整的双平面 RGBA32F 纹理。该资源只为试验分配。

首帧没有可导入的历史纹理，录制器拒绝读取未初始化资源。无有效历史时改绑已初始化的接收面占位，着色器在读取前检查状态。重新提交时 DXC 将 HLSL 全局 `const` 生成为未声明的 `$Globals`（反射显示 `cb1`），改用 `static const`。另外修复了光路诊断声明被 `HY_ENCLOSED` 条件 `else` 包住而失去作用域的问题，两端均重新构建实验程序。

- Jack Tollenaar，[Split RC 的 Spatial and Temporal Stability](https://www.jacktollenaar.top/articles/split-rc.html)。参考为已经空间对齐的探针保留时序信息。Tileink 单独缓存已有 RC 的接收面估计，未采用该文的探针分配表。
- NVIDIA RTXGI 团队，[DDGIVolume Reference · Probe Variability](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/docs/DDGIVolume.md#probe-variability)。参考证实收敛后暂缓和由光场变动驱动失效的策略，未使用 RTXGI 的体积、统计代码或阈值。
- Guillaume Boissé 等，AMD GPUOpen，2022，[GI-1.0](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf)，§2.1。参考检查历史探针的几何一致性和重新暴露时重建。试验仅允许静止相机保留漫反射历史，没有实现运动重投影。

### 静止短测

Bistro Outside，固定机位和曝光、硬件查询、OMM、原生 1080p、六个光学事件、RELAX、REBLUR、DLAA。RTX 4090 / 621.47，两端各预热 128 帧并采 60 帧。DX12 加载 Agility 620，DXC 1.8.2502。静态基线和候选均打开阶段计时。后侧接收面均为 88,867 个任务。下表为原 Split RC → 休眠候选。

| 后端 | 平均 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 前侧任务 | 前侧 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 24.945 → 24.556 | 40.09 → 40.72 | 26.519 → 25.746 | 5507.9 → 5641.2 | 1,964,630 → 1,922,594 | 10.424 → 10.213 |
| Vulkan | 24.327 → 23.203 | 41.11 → 43.10 | 26.444 → 24.522 | 6032.8 → 6161.3 | 1,964,708 → 1,922,686 | 9.949 → 9.379 |

原 Split RC 休眠暂缓了约 2.14% 的前侧探针任务，相对各自基线的全图 RGB8 平均绝对通道差为 0.220／0.223，P99 均为 2。未改变光学续追算法，而该阶段本身有 0.236／0.355 ms 的跨运行波动，所以不把整帧差值视为已复现的休眠收益。局部显存峰值额外 133.3／128.5 MiB。只验证了本场景和当前光照。浏览器对照为 `artifact/render-graph/split-rc-sleep.html`。

同一候选程序做了 48 帧预热、24 帧计时的横向及纵深移动短测。计时关闭阶段插桩，两端各自与基线取相同末帧。前后两道队列计数分别在 DX12 为 `[1964395, 89100]`、Vulkan 为 `[1964429, 89100]`，开关前后一致。DX12 41.97 → 41.95 FPS，P95 24.356 → 24.335 ms，峰值 5513.3 → 5638.8 MiB；Vulkan 44.12 → 43.90 FPS，P95 23.356 → 24.159 ms，峰值 6033.6 → 6163.8 MiB。末帧相对原版的平均 RGB8 差为 0.041／0.036。没有看到移动时仍减少任务，符合每次机位改变唤醒的设计。该轨迹未分别验证光源动画或物体变化。浏览器实测两端、静止／移动选择、滑块、局部放大和原图。少量静态减少的工作不足以承担这组历史纹理，留作试验。

实验副本通过 `cargo fmt --check` 和两端 `cargo clippy --release`，有警告。两端实际固定和移动回放均完成。正式重建分支仅补充实验记录与署名，未启用这些临时着色器开关。

## 次级光线与级联写入的候选核对

`hy_extend` 会在次级材质上继续采样 BSDF、直射照明和末端发光。`hy_visible_irradiance` 已能在近镜面反射命中时重用匹配的屏幕接收面；`irradiance.hlsli` 现有散列表为当帧的光学照度融合，在探针完成后才读取，不能作为已经具有跨帧收敛的终止缓存。前文独立的世界网格做过单次命中加上次漫反射的替换，其静止画质未通过。早期路径追踪曾在 Bistro 对照 SHaRC，包含更新成本的整帧性能没有改善。不能将上述结果外推为经过正确校验的局部漫反射终止在混合光追中的效果。 [路径追踪旧试验](bistro-rtxpt.md#458463--sharc-逐段更新重采样与相机移动)

距离场或代理网格的近似受薄壁约束。官方区别粗略全局追踪、逐网格详细追踪及硬件 Hit Lighting，也说明细薄几何可能漏光。本轮只核对设计，未用代理覆盖原来的光路。强制不透明会改变 alpha 裁切；原管线已经按使用场景区分最近命中和遮挡，之前的原生不透明硬件尝试仍须重查接触和裁切。阶段可并行的前提是数据独立，本帧 Merge 消费本帧 probe 的区间采样。要跨队列并行必须另外衡量资源复制和同步。 [Epic Games，Lumen Technical Details，5.9](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine?application_version=5.9) · [Epic Games，Lumen Global Illumination and Reflections，5.9](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-global-illumination-and-reflections-in-unreal-engine)

现有最低级 gather 已批量查短签名再验证完整接收面键，见 [b39](bistro-hybrid-lanes.md)。待测的一项是保留所有原始样本，在同一活动波内只有相邻两 lane 命中同一个级联方向桶时，合并它们已单独量化的低位、高位、进位和计数。无匹配使用原来的标量沉积，每条光路、方向、概率和量化均相同。无需增加世界探针或滤波，反射与光学续追保持原样。 [NVIDIA，Andy Adinets，Warp-Aggregated Atomics，2014／2017](https://developer.nvidia.com/blog/cuda-pro-tip-optimized-filtering-warp-aggregated-atomics/) · [NVIDIA，Elmar Westphal，Voting and Shuffling to Optimize Atomic Operations，2015](https://developer.nvidia.com/blog/voting-and-shuffling-optimize-atomic-operations/) · [Microsoft，HLSL WaveReadLaneAt](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat)

DX12 同程序的静止短测（RTX 4090、1080p、128 帧预热、60 帧阶段计时、Agility 620、DXC 1.8.2502）。同桶规约让前侧探针从 10.424 增至 10.579 ms，区间合并 0.146 → 0.142 ms，光学续追 4.172 → 4.176 ms。整帧 24.945 → 25.109 ms，GPU 帧率 40.09 → 39.83 FPS，P95 26.519 → 26.673 ms，峰值显存从 5507.9 到 5507.9 MiB，前后任务数一致。RGB8 两张图的平均绝对差 0.031，P99 为 1。散列表写入顺序会波动，不能据此宣称像素逐字节相同。Vulkan 参考阶段为前侧 9.949、区间合并 0.138、光学续追 3.994 ms。Vulkan 候选触发 DXC 1.8.2502 的 SPIR-V `lib_6_5` 内部访问冲突，退出码 `0xc0000005`，无帧时或 PNG。该候选不进入默认实现。

空间交错更新与这里的分块定期刷新都增加历史依赖。先验证上面的原 Split RC 休眠对照，再评估更低更新率。现有 NRD 输入已经用 RGBA16F，方向桶的 HDR 和与样本计数需要当前的定点范围。只给部分中间量用半精度是独立带宽试验，不能等同于吞吐量翻倍。早期路径试验多段同时切 FP16 没有整帧收益。神经缓存仅用于对照缓存终止的工作量，没有作为混合光追候选。 [Microsoft，Using HLSL minimum precision](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/using-hlsl-minimum-precision) · [AMD GPUOpen，FidelityFX Single Pass Downsampler 2.2](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/single-pass-downsampler/) · [Müller、Rousselle、Novák、Keller，Real-Time Neural Radiance Caching for Path Tracing，2021](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/)

### 光路分流与屏幕引导

现实现区分普通探针、联合漫反射和光泽、后侧接收面、镜面和玻璃入口。联合任务会尝试用同一个查询方向得到两类贡献，透明命中可继续发送到专用光学队列。当前最重前侧探针还要解码真实材质、采样灯光、发射可见性并运行混合 BSDF 的 `hy_extend`。只靠材质粗糙度无法保证从中分离出低频光。候选诊断在实际选中首个漫反射 lobe 时跳过它的续追，仅限普通探针的非透射、非边界命中。直接着色、镜面、透射、原透射预算、剩余光泽采样均保留。没有用近似缓存补回，因此这是删去该光路的性能隔离，不作为成品画质。

Bistro 使用选灯池和硬件。该分支先确认真实的最近命中，再把相同实例与三角形、正面朝向和合适材质的命中投回屏幕以节省着色。另一分支支持先屏幕步进，失败时走场景查询。两者读当前帧的 `base_hdr`，玻璃透射及联合任务保留自身逻辑。AMD 的 Hybrid Reflections 样例也明确把是否重新着色列作可选项。 [AMD GPUOpen，FidelityFX Hybrid Reflections](https://gpuopen.com/manuals/fidelityfx_sdk/samples/hybrid-reflections/)

现有光学路径使用 `ti_advance_cone` 选择纹理足迹。扩散角可以辅助判断缓存是否足够细，不能证明镜像里的遮挡或高强度光源已经变成可替换的漫反射。吞吐量硬阈值会截掉尚未估计的贡献。按概率停止后对存活路径重加权才是轮盘，介质内应区分可逆折射率权重与真实吸收，避免增加玻璃出射噪声。本轮未改变折射、镜面粗糙度或光线锥预算。 [Akenine-Möller、Nilsson、Andersson、Barré-Brisebois、Toth、Karras，Texture Level of Detail Strategies for Real-Time Ray Tracing，2019](https://research.nvidia.com/publication/2019-03_texture-level-detail-strategies-real-time-ray-tracing) · [Akenine-Möller 等，Improved Shader and Texture Level of Detail Using Ray Cones，2021](https://research.nvidia.com/publication/2021-04_improved-shader-and-texture-level-detail-using-ray-cones) · [NVIDIA，Refraction Ray Cones for Texture Level of Detail，2021](https://research.nvidia.com/publication/2021-08_refraction-ray-cones-texture-level-detail) · [Pharr、Jakob、Humphreys，PBRT 4e §13.4](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)

薄片光学续追已经有基于 RGB 吞吐量的 `hy_survival`。它只在允许随机继续的薄片路径上应用，并补偿被保留的续追。封闭介质和有色透射继续依赖真实传播、界面和全内反射。

### 普通探针的漫反射续追消融

同样的 Bistro 配置、128 帧预热与 60 帧阶段计时。控制侧为 `rc-sleep-v2`，候选为 `rc-sleep-v5`，候选的实际着色改动只有在非联合、非透射、非边界命中选中前述漫反射 lobe 时停止其新增段。方向分箱、原光源采样、前后任务与光学续追派发保持。统计不是额外阴影或最近命中的射线计数。

| 后端 | 前侧 GPU ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB | RGB8 平均绝对差 / P99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 10.424 → 9.842 | 24.945 → 23.916 | 40.09 → 41.81 | 26.519 → 25.410 | 5507.9 → 5497.8 | 1.303 / 6 |
| Vulkan | 9.949 → 9.063 | 24.327 → 22.795 | 41.11 → 43.87 | 26.444 → 23.342 | 6032.8 → 6029.0 | 1.304 / 6 |

前侧相差 0.582／0.886 ms。未修改的光学续追本身也有跨运行波动（4.172 → 3.964 ms、3.994 → 3.625 ms），不可把整帧差值归为缓存可赚到的时间。消融缺失漫反射能量，未接入任何新终止缓存，保持为测量上界的诊断数据。要估计可交付收益还要扣除缓存更新、查询与拒绝所需的成本。

### Lumen 架构与当前热点的关系

Epic 的 Screen Probe Gather 在当前可见表面放置较稀疏的方向探针，在几何细节和深度边界补采样，并进行表面引导重建。UE5 5.9 的 Performance Guide 将 Surface Cache 光照更新、Screen Probe Gather 和光滑面的专用 Reflections 分开统计。报告的 World Space Radiance Cache 是远处的另一层方向数据，Surface Cache 则是实际几何表面属性及光照的 Cards 参数化。按画质评审拒绝的规则世界网格不会带回活动实现。屏幕探针与匹配几何的命中照度复用可以分别实验。

Lumen 对粗糙反射允许复用漫反射采样形成近似，光滑表面仍单独求交。官方文档把提升粗糙度阈值、棋盘格、减少屏幕探针密度分别列为质量和时间的交换。硬件路径的 Hit Lighting 可在命中处重新着色。没有 Cards 覆盖的几何可能不参与反弹、在反射中发黑，视角相关材质也可能失真。将其移植到动态网格需要自行处理表面更新、薄壁、覆盖、视角相关光泽和介质失效。主机 1080p 内部分辨率的官方 4／8 ms 是 GI、反射和体积雾预算，对应整机 60／30 FPS 档，不能直接代入 Tileink 在 RTX 4090 上的整帧计时。

Bistro 当前主要成本是前侧探针（DX12 10.424 ms、Vulkan 9.949 ms），其次是光学续追。比起当前每像素任务少量休眠，产生射线前降低漫反射探针密度有机会缩减主热点。需要在墙角、窗洞、细几何和新暴露区域补探针，禁止跨表面借用。镜面和透射保留真实几何、材质及多界面路径。整套 Lumen 和这一针对 Tileink 的分支尚未实现或跑 Bistro 性能对照。

- Daniel Wright、Krzysztof Narkowicz、Patrick Kelly，2022，[Lumen: Real-time Global Illumination in Unreal Engine 5](https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf)。查阅 Screen Space Radiance Caching 的定向采样、几何补采样和远处独立缓存。这里只作体系取舍，没有复用实现。
- Epic Games，5.9，[Lumen Performance Guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)、[Lumen Technical Details](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine?application_version=5.9) 与 [Lumen Global Illumination and Reflections](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-global-illumination-and-reflections-in-unreal-engine)。核对主机预算、专用光滑反射、Screen Probe Gather 取舍、异步计算依赖、Cards 覆盖与 Hit Lighting。

## 自适应屏幕采样与级联区间重建

被淘汰的世界探针和直接 2×2 借单样本试验作为历史参照。本候选保留逐像素基线的可见接收面、方向和距离区间、反射及透射队列。只对有两个独立支持点的纯漫反射接收面减少入队。4×4 小块按左右两半各保留一个真实样本，两个相位各自每八帧覆盖整个半块。每个可能跳过的像素都验证两个支持点的实例、材质、深度范围、几何法线、着色法线、世界平面、投影足迹以及原有最细级联键。透明、背面、出范围、尺寸尾块、不匹配面和联合反射的工作仍正常派发。

未追踪的接收面先从原 Split RC 空间与角域积分重建。若插值邻域完全缺失，查同一准确级联键；键也缺失时允许平均两个独立支持样本。该分支向 RELAX 标记无本地击中距离，保留同像素独立的直接光距离。正常入队的接收面继续原有本地重建，并通过 `ambient` 标记避开没有本地观测的像素。没有新建世界探针、GPU 历史或额外光学通道。估计会改变漫反射观测密度，需要检查未采样接收面的近场误差。

以 `5f6dc3767` 上的当前 Restart 帧图和接触修复为基础。在实验副本构建同一程序，`--screen-probes` 控制候选。Bistro Outside 原生 1080p，RTX 4090、621.47、硬件求交和 OMM、六个光学事件、RELAX／REBLUR／DLAA 与固定曝光。移动场景预热 60 帧、计时 84 帧、相位 179，计时之后读取 144–191 帧和同一右侧墙面邻域的原始探针、RELAX 输入与输出。第 169 帧是旧共享的已知异常帧。任务数来自计时后的队列，不含单独的影线与次级段计数。

| 后端 | GPU FPS | 平均 GPU ms | P95 ms | 峰值 MiB | 最后一帧前侧任务 |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 41.18 → 44.18 | 24.285 → 22.636 | 25.899 → 23.768 | 5514.8 → 5523.0 | 1,964,107 → 1,705,907 |
| Vulkan | 43.67 → 46.56 | 22.898 → 21.479 | 24.375 → 22.375 | 6032.3 → 6032.3 | 1,964,098 → 1,705,852 |

前侧任务减少约 13.1%，后侧任务数均为 89,693。两个后端的整帧平均各省 1.649／1.419 ms，仍高于 120 FPS 对应的 8.33 ms。配对检查 48 帧，DX12／Vulkan 的整图平均 RGB8 绝对通道差为 0.672／0.680。第 169 帧的旧黄色光斑已不再显眼，但两端第 188 帧都在右上窗边新增一条过亮区域。该处 32×32 像素的平均绝对通道差分别为 23.85／24.21。全图平均值掩盖了这处局部变化。暂不接入默认管线。DX12 和 Vulkan 的逐帧对照保存在工作树本地的 `artifact/render-graph/screen-intervals.html`。

DX12 在右上裁区重放，确认异常先发生在第 179 帧的 RELAX 输入。坐标 (1899, 175) 的单条本地探针样本在两版均为 RGB (8953.49, 8058.14, 6267.44)，记录距离 47.828。候选让同一 4×4 块的三个跳过像素收到约 3810 的线性亮度，基线的三个像素都低于 0.1。三处合计占当帧裁区新增输入亮度约 94%。已追踪的匹配像素原始探针信号未变。当前回读证据把回归定位到稀疏像素的输入重建。还没有区分用到的具体级联项、两支持点兜底或照亮该探针的完整光路。

第 188 帧该区的新旧平均输入亮度已回到接近的 0.04065／0.03696，RELAX 输出仍为 0.27237／0.03677。强样本扩散后在滤波历史中持续约十余帧。相同的右侧窗边变化在两端的最终画面均可见。应先控制缺样时的支持范围和估计置信度，局部亮脉冲及后续衰减是下一轮的必要检查。未运行额外静止、软件 BVH 或 Lumenfold 验收。实验副本通过 `cargo fmt --check` 和两端 Release Clippy，Clippy 有警告。Chrome 离屏校验了对照页的切换与帧定位。

### 本次查阅

- Daniel Wright、Krzysztof Narkowicz、Patrick Kelly，2022，[Lumen: Real-time Global Illumination in Unreal Engine 5，第 146 页](https://www.realtimerendering.com/advances/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf#page=146)。参考按几何细节分配屏幕探针和限制跨平面插值；没有采用 Lumen 的世界辐射场或 Cards。
- Guillaume Boissé 等，AMD GPUOpen，[GI-1.0，第 2.1、2.4 节](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf)。参考实际可见表面生成、每像素角向积分及结构噪声。这里以 Tileink 已有区间重建替代了原始单样本借用，属于独立试验。
- Jack Tollenaar，[Split Radiance Cascades，Lowering ray count](https://www.jacktollenaar.top/articles/split-rc.html#lowering-ray-count)。参考减少有效发射量与覆盖／运动稳定性的权衡。Split RC 仍沿用已有分箱及方向规则。

### 隔离缺样时的光照兜底

用同一 DX12 工作树、机位、48 帧及相同裁区再跑一次。只在级联插值和准确键查询都没有方向支持时，关闭两个实际探针样本的平均兜底。两条邻近光路、区间工作分配与所有降噪参数保持。强光原始探针像素 (1899, 175) 进入滤波前的亮度在三版均为 2943.95。第 179 帧，候选新增的三个亮像素各低至 0，确认传播来自两点平均兜底。第 188 帧亮斑也随之消失，裁区 RELAX 平均亮度从 0.27237 回到 0.03541，接近原逐像素的 0.03677。

填零又删掉了缺支撑区域的真实间接光。第 188 帧整图相对逐像素的 RGB8 平均绝对通道差从 0.691 增至 1.836，窗边平均由比基线亮 21.64 色阶变成偏暗 3.83 色阶。第 179 帧也有同类变化。隔离回放的 22.973 ms 只记为诊断。两点平均和缺样填零都排除在生产管线之外。应测试只对无有效区间的接收面恢复独立追踪，保留已有正常远端区间与源探针的真实高亮。回放前后快照位于本机 `artifact/render-graph/dx12-screen-intervals-omit-fallback.jpg`。

本次区分了「几何支持」与「实际采样覆盖」。Lumen SIGGRAPH 2022 第 146 页限制跨面插值，第 161 页用独立的远处方向缓存补较少射线造成的覆盖不足。AMD GPUOpen 的《GI-1.0》2022 第 2.1.2 节对时域覆盖不足的位置重新分配射线。Tileink 此处使用当前帧和已有 Split RC 工作集，拟补的是缺失的区间样本。Christoph Schied 等人的 2017 年 SVGF 提供采样方差影响时空重建的背景，本次没有改 NRD。Alex Keller、Ken Dahm、Nikolaus Binder 的 2014 年 Path Space Filtering 提供在路径贡献阶段抑制噪声的背景，本试验没有使用它的核。Evgeny Makarov 的 NVIDIA 文章给出次级命中时屏幕材质和光照复用的适用面，旧版 Bistro 已验证相同命中的屏幕光照复用，现有反射分支保留。 [Lumen 远场方向](https://www.realtimerendering.com/advances/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf#page=161) · [GI-1.0](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf#page=3) · [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) · [Path Space Filtering](https://research.nvidia.com/publication/2014-10_path-space-filtering) · [NVIDIA, Practical Tips for Optimizing Ray Tracing, 2023](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [旧版同面复用](bistro-hybrid-lanes.md#二次命中候选分布与屏幕复用)

按用户要求保留原屏幕采样候选为默认关闭的实验开关 `Settings::adaptive_screen_probes`。启用要求 Beauty、Split RC 和漫射 NRD，运行报告记录实际状态。DX12 与 Vulkan 各通过单线程 Release 的开关／历史重置／回退测试和原面灯接触阴影测试。不开新派发和资源。已知窗边亮斑作为启用风险记录，当前独立 Demo 仅有路径追踪入口。新阶段优化以关闭实验开关的完整探针队列为基线。

## 保留全部探针的阶段预算检查

沿用本页原生 1080p 固定移动轨迹和配置，采集 60 帧预热后 84 帧，并启用独立 GPU 阶段标记。两端保持实时漫射 NRD 和 DLAA。依次比较完整版本、`indirect.levels=0`、`reflections=None`。关闭光学时镜面滤波也不派发。它们都是成本隔离，精确画质复测用完整版本。第一次无光学运行被临时宿主校验拦下，因为其仍期待镜面 NRD，改为校验实际应为 Off 后重跑。DX12 与 Vulkan 的图像由同一回放工具在计时后截取。

| 后端 | 隔离方式 | 平均 GPU ms | FPS | P95 ms | 峰值 MiB | 前侧 / 后侧探针任务 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 完整 | 24.878 | 40.20 | 26.822 | 5505.5 | 1,964,107 / 89,693 |
| DX12 | 停用级联 | 9.304 | 107.48 | 10.354 | 5434.4 | 0 / 0 |
| DX12 | 停用光学 | 14.011 | 71.37 | 14.592 | 5194.5 | 1,964,107 / 0 |
| Vulkan | 完整 | 24.191 | 41.34 | 27.303 | 6053.6 | 1,964,098 / 89,693 |
| Vulkan | 停用级联 | 9.226 | 108.39 | 10.361 | 5781.5 | 0 / 0 |
| Vulkan | 停用光学 | 13.482 | 74.18 | 14.393 | 5352.2 | 1,964,098 / 0 |

完整场景的前侧追踪 DX12／Vulkan 为 10.419／9.620 ms，合并 0.142／0.137 ms，漫射打包 1.934／2.095 ms，光学续追 4.020／3.647 ms。首交相机查询约 0.43／0.42 ms。停用光学后前侧队列任务数每端保持，追踪降到 7.063／6.630 ms。光学介质续段、联合着色、后侧导向和首帧编译后的阶段结构也随配置变化，不能从整帧差值反推单条查询成本。停用级联后仍超过 8.33 ms，说明单独压缩探针数量不足以满足计划。后续保留全覆盖，先评估每个任务避免的额外材质读取、重复求交和阴影选择，并测量光学侧可独立去掉的工作。数据在 `artifact/render-graph/budget-ablation-summary.json`。

### 前侧任务读取后侧镜面资格

后侧队列的生产者已经读取首交材质并检查导向资格。对其中采到的同一条候选记录，在队列字的现有高位保存原镜面资格。前侧任务用相同随机数选择相同范围的后侧队列位置。只有标记为镜面的像素才读取几何法线和位置，再按原方法构造候选平面。玻璃及其他非镜面记录无需在消费端再次读材质。读取负例的优化不改变实际光路、分布、透射、滤波或探针数量。候选仅在本机实验副本，开关关闭时使用原消费路径。

以本节两端 84 帧移动短测配置执行，前侧与后侧任务数在每个后端分别核对。这个尝试与曾经失败的跨光学阶段命中状态搬运不同，只使用任务字已有位。依据是 Evgeny Makarov（NVIDIA，2023）关于复用屏幕可见面的材质数据，以及 NVIDIA RTX 团队的着色器数据与寄存器建议。均为独立实现。 [Makarov，Practical Tips for Optimizing Ray Tracing](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [NVIDIA RTX，更新版最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)

| 后端 | 前侧 GPU ms | 整帧 GPU ms | FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 10.219 → 10.214 | 24.347 → 24.421 | 41.07 → 40.95 | 25.858 → 25.938 | 5508.7 → 5497.6 |
| Vulkan | 9.758 → 9.628 | 25.045 → 23.567 | 39.93 → 42.43 | 30.486 → 25.402 | 6064.1 → 6032.2 |

DX12 前侧／后侧为 1,964,107／89,693，Vulkan 为 1,964,098／89,693，每端前后相同。末帧整图平均 RGB8 绝对通道差为 0.040／0.057，P99 都是 1。检查整图及差异最大区的前后拼图。Vulkan 的整帧差远大于受改动的前侧阶段差，同轮其余阶段也波动。运行时并行了测试编译，没有并行 GPU 回归。DX12 的阶段收益约 0.005 ms。两端没有足够一致的收益证据，候选留在实验副本。没有新设生产开关。原始文件见 `artifact/render-graph/{dx12,vulkan}-rear-mirror-tag-*`，对照图和汇总为 `{dx12,vulkan}-rear-mirror-tag.jpg`、`rear-mirror-tag-summary.json`。

### 特化普通探针与联合探针

使用原生 1080p 的 Bistro Outside 轨迹，RTX 4090 / 621.47，两端各预热 60 帧、采集 84 帧并打开阶段时间戳。DX12 Agility 620，主 DXC 1.8.2502.8。本轮两边都使用完整前侧探针数、OMM、原次级选灯、六个光学事件和 NRD / DLAA，关闭自适应探针。以当前工作树的 `5f6dc3767` 及现有帧图、遮挡最近命中修复为基线。

后侧接收面保持原有独立派发。普通探针与联合反射探针共用原前侧列表，使用任务字已有的 `HY_JOINT` 标志。两个消费者分别把联合状态编译成常量，每次只处理自身类型。复用原随机维度、材质、求交、选灯、场景资源、级联写入和光学续追。这是一次独立试验。同一队列需要读取两遍，额外扫描、同步与空线程都计入实际时长；只有实测足够快才继续验证紧凑调度。与早期 `prejoint` 只按同一状态给 SER 提示的试验不同，两类入口可独立分配着色器寄存器。

参考 Samuli Laine、Tero Karras、Timo Aila，2013 年 Wavefront Path Tracing 对控制流分歧、活跃寄存器、队列派发成本的说明。参考 Juha Sjoholm，NVIDIA RTX 2022 年更新指南对着色状态占用的说明，以及 Alex Dunn，NVIDIA RTX 2019 年指南对不同复杂度的光线使用独立管线的建议。作者的硬件和样例表现不能替代当前双后端的测量，Tileink 候选独立实现。 [Laine 等，论文第 4 页](https://research.nvidia.com/sites/default/files/pubs/2013-07_Megakernels-Considered-Harmful/laine2013hpg_paper.pdf#page=4) · [Sjoholm，RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Dunn，RTX 最佳实践](https://developer.nvidia.com/blog/rtx-best-practices/)

首轮 DX12 冷态绑定验证拒绝了被编译器优化掉的光学输出。普通探针不写该输出，独立管线按实际资源删除声明和绑定后重测，未绕过验证。Bistro 的前侧和后侧任务保持 DX12 1,964,107／89,693、Vulkan 1,964,098／89,693。两遍扫描的末帧整图平均 RGB8 绝对通道差为 0.057／0.073，P99 都是 1，整图和最大差异区均已检查。

随后让原有接收面分类同时分流两类前侧任务。一个备用缓冲从头和尾写入两列，容量为每像素一个 32 位任务字加两个计数所在的头部，1080p 增加约 7.91 MiB。两类消费者分别在各自计数后提早退出，保持原来的标准派发维度。比较中包括计数清零、入队、两个消费者、额外同步和帧尾。是否改用 GPU 间接派发取决于现有结果。

| 后端 | 排布 | 前侧 GPU ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 混排 | 10.189 | 24.192 | 41.34 | 25.781 | 5513.4 |
| DX12 | 混排队列扫描两遍 | 14.469 | 28.652 | 34.90 | 29.438 | 5510.3 |
| DX12 | 紧凑分流 | 9.395 | 23.565 | 42.44 | 24.329 | 5522.7 |
| Vulkan | 混排 | 9.759 | 25.102 | 39.84 | 31.861 | 6066.2 |
| Vulkan | 混排队列扫描两遍 | 13.652 | 27.380 | 36.52 | 28.555 | 6232.2 |
| Vulkan | 紧凑分流 | 9.329 | 23.385 | 42.76 | 25.087 | 6245.7 |

首轮紧凑分流的两段前侧派发分别实测 DX12 6.579／2.815 ms、Vulkan 6.422／2.907 ms。队列排序让专用着色器可以用连续的活跃 lane，消除了双扫描的大部分代价。Vulkan 首轮 GPU 基线 P95 为 31.861 ms，直接光同轮也偏高，因此单次帧率差不可归于队列本身。紧凑分流的末帧平均 RGB8 差为 0.058／0.070，P99 都是 1。检查放大窗边及路灯，未发现明显形变。额外逻辑缓冲只有 7.91 MiB，Vulkan 设备峰值上升远大于该数，且两遍扫描版也出现，具体分配来源未归因。CPU 以两种波宽检查了 540 组含满队列的双向分配，未重叠或越界。该检查不代替 GPU 图像和阶段验证。

反向复测用候选→基线顺序，每个配置两轮合计 168 帧。紧凑分流在两轮都省前侧 GPU 时长，DX12 省 0.79／0.77 ms，Vulkan 省 0.43／0.42 ms。Vulkan 反向配对的完整帧改善为 0.353 ms，可与首轮的直接光异常波动区分。

| 后端 | 前侧 GPU ms，混排 → 紧凑 | 平均 GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 10.303 → 9.518 | 40.81 → 42.08 | 26.186 → 24.818 | 5515.9 → 5522.7 |
| Vulkan | 9.759 → 9.333 | 40.96 → 42.77 | 27.887 → 25.062 | 6066.2 → 6245.7 |

候选保留在隔离工作区。当前数据覆盖 Bistro 移动回放及末帧图像。进一步采用前需定位 Vulkan 显存增长，检查持续运动中可能由哈希插入顺序产生的差异，并验证软件 BVH 与独立场景。120 FPS 尚未达到。已有最慢的普通前侧队列和独立光学续追阶段可继续按材质求值及实际光段数量分析。原始数据 `artifact/render-graph/*-front-probe-class-*`，汇总 `front-probe-class-repeat-summary.json`，对照 `{dx12,vulkan}-front-probe-class.jpg` 从左到右为混排、双扫描、紧凑分流。

### 紧凑队列执行方式与 Vulkan 显存

固定前述双端正反实验的种子、队列和 1920 × 1080 Bistro 轨迹。首批 Vulkan 数据各 60 帧预热、84 帧阶段计时，RTX 4090／621.47、DXC 1.8.2502.8，保留硬件求交、OMM、六个光学事件、RELAX／REBLUR、DLAA。将普通或联合探针改为 Compute 执行时仍用相同 BLAS／TLAS 和线内 RayQuery。清队列、接收面、间接光和光学路径保持。基于同一隔离源码比较五种入口组合。下表一次顺序用于区分执行成本，未把偶发整帧波动归给单个阶段。

| Vulkan 前侧入口 | 前侧 GPU ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 实际 RayGen PSO 总数 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 原混排 | 9.911 | 25.331 | 39.48 | 30.063 | 6070.1 | 4 |
| 紧凑队列，两类 RayGen | 9.437 | 23.744 | 42.12 | 26.119 | 6245.6 | 5 |
| 普通改 Compute | 11.368 | 26.718 | 37.43 | 30.756 | 6060.3 | 4 |
| 联合改 Compute | 10.553 | 25.944 | 38.55 | 32.226 | 6066.2 | 4 |
| 两类 Compute | 12.206 | 27.562 | 36.28 | 34.495 | 5897.3 | 3 |

两类 Compute 以及任一类单独转 Compute 均慢于原混排的前侧阶段。五组总任务数不变，末帧相对原混排的平均 RGB8 通道差为 0.071–0.093，P99 均为 1。Vulkan 对每个活跃 RayGen 的调用栈查询都返回 0，不能把设备显存增长归为着色器调用栈。换掉一条 RayGen 后峰值掉回原混排附近，两条均换后更低。设备预算接口不给分配归属，另用显存事件回调读取预热前后的活跃分配，并按唯一内存对象标识去重。诊断回调运行与正式帧时分开。

显存诊断另外运行 60 帧预热和 24 帧移动回放，三个版本的最后一帧均为 1,963,788 个前侧任务和 88,826 个后侧任务。事件统计止于 GPU 完成渲染后、图像读回前。右侧两列是驱动每帧报告的设备本地 heap usage。此前的 84 帧性能样本未开启回调。

| Vulkan 入口 | 活跃本地分配 MiB | DEVICE_MEMORY MiB | PIPELINE MiB | Heap usage 中位 MiB | Heap usage 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 原混排 | 5225.90 | 5126.33 | 1.77 | 6032.14 | 6064.14 |
| 两类 RayGen | 5200.88 | 5133.31 | 1.77 | 6207.14 | 6207.14 |
| 两类 Compute | 5202.94 | 5134.43 | 2.71 | 5863.27 | 5863.27 |

分配事件里能定位到新增的约 7.91 MiB 队列，分类 DEVICE_MEMORY 净差约 6.97 MiB（RayGen）。DEVICE 类同时少了约 32 MiB，PIPELINE 类净变化约为 0。设备预算中位差 175 MiB 没有对应的回调记录，无法归给具体分配、调用栈或显存泄漏。原始文件位于 `artifact/render-graph/vulkan-front-probe-memory-*`，汇总为 `front-probe-memory-summary.json`；执行方式汇总为 `front-probe-launch-summary.json`。

另设一个 RayGen 同时消费紧凑队列的两段。按普通段计数和联合段计数将同一派发的索引映射到前向和反向队列，每个像素的处理状态及两种估计器不变。它仅构建一个前侧 PSO，两个分支共用一份编译后的寄存器分配。用于区分实际任务排列与专用管线本身的收益。正式 DX12 比较沿用自动选择并核对实际 Agility 620，两个后端用相同图像与计时口径。

查阅 Khronos Vulkan 工作组的 Ray Traversal、RayQuery 示例、`vkGetRayTracingShaderGroupStackSizeKHR`（VK_KHR_ray_tracing_pipeline）、`VK_EXT_memory_budget` rev. 1 与 `VK_EXT_device_memory_report` rev. 2。分别用于确认线内求交支持、调用栈的定义、预算查询的估计口径以及按对象排查真实内存事件。Juha Sjoholm 的 NVIDIA RTX 2022 年更新指南提供线程组与活跃度背景。此处由 Tileink 独立实现诊断和不同执行方式的比较。 [Khronos 求交](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html) · [RayQuery 示例](https://docs.vulkan.org/tutorial/latest/Building_a_Simple_Engine/Advanced_Topics/Ray_Query_Rendering.html) · [调用栈查询](https://docs.vulkan.org/refpages/latest/refpages/source/vkGetRayTracingShaderGroupStackSizeKHR.html) · [动态调用栈](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdSetRayTracingPipelineStackSizeKHR.html) · [显存预算](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_memory_budget.html) · [显存事件](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_device_memory_report.html) · [事件字段](https://docs.vulkan.org/refpages/latest/refpages/source/VkDeviceMemoryReportCallbackDataEXT.html) · [回调限制](https://docs.vulkan.org/refpages/latest/refpages/source/PFN_vkDeviceMemoryReportCallbackEXT.html) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)

### 单条 RayGen 消费分组前侧队列

两端各以候选先跑及原混排先跑复测，合计每配置 168 帧。仍使用 Bistro Outside 1080p 移动轨迹、RTX 4090、621.47、硬件求交与 OMM、原次级选灯、六个光学事件、NRD、DLAA。参照同一隔离构建在原混排模式下的结果。前侧时间包含派发，整帧统计包含队列准备和同步。DX12 实际装载 Agility 620，主 DXC 路径指向 1.8.2502.8，1.9.2609 配给 SER 编译。两端原混排和分组 RayGen 的光源采样与几何求交代码相同，配置未增加额外阴影或可见性查询。

| 后端 | 前侧 GPU ms | 整帧 GPU FPS | P95 ms | 设备报告峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 10.043 → 9.325 | 41.95 → 43.63 | 24.361 → 23.399 | 5508.3 → 5518.5 |
| Vulkan | 9.410 → 8.884 | 41.98 → 44.90 | 27.802 → 22.713 | 6064.3 → 6072.1 |

每端前侧任务数与原混排一致，DX12 为 1,964,107，Vulkan 为 1,964,098。两端后侧任务均为 89,693。DX12 两轮前侧分别省 0.709 和 0.725 ms，Vulkan 省 0.536 和 0.518 ms。Vulkan 的实际 RayGen PSO 总数回到 4，设备峰值差与新增队列容量约 7.91 MiB 接近。两轮中包含 Vulkan 原混排的阶段波动，整帧 P95 差不能全部归到前侧。DX12 两轮末帧平均 RGB8 绝对通道差为 0.055–0.058，Vulkan 为 0.064–0.070，P99 均为一级。检查整图及差异最大的灯边和墙边。原始文件和拼图为 `artifact/render-graph/{dx12,vulkan}-front-probe-packed-*` 和 `{dx12,vulkan}-front-probe-packed.jpg`。

活动工作树接入单条 RayGen 版本。保留模块原有的 RayGen 能力检查，只在前侧原本可独立走 RayGen 时分组。分类阶段直接写入队列，前侧不需要再扫描分组。软件求交、无 RayGen 的后端和未分派独立前侧的配置沿用原始队列。Bistro 120 FPS 仍是待验收目标。分组版本在 DX12／Vulkan 的光学续追分别为 3.693／3.534 ms，漫反射信号准备为 1.810／1.986 ms。后者包括 NRD 前的接收面邻域读取及级联 gather。两项均为阶段计时。

工作树的 DX12 和 Vulkan Release 队列布局、能力检查、分组生产和消费着色器编译与镜面能量检查通过。用原快照入口复测 `omm_leaf_reflection`，两端实际附着了 32 个 OMM 三角形。混合和 Alpha 裁切 PNG 均与原快照逐字节一致，使用既有 Cycles 参考。快照对照从左到右是旧图、工作树和 Cycles，保存在 `artifact/render-graph/grouped-raygen-{dx12,vulkan}/omm-leaf-reflection.jpg`。

硬件剖析准备了 Nsight Graphics 2026.4.1 的四配置短采，时钟保持原值。普通权限的 Nsight Systems 按 `--gpu-metrics-devices=help` 返回 `ERR_NVGPUCTRPERM`。获授权的采集进程执行了 DX12 混排启动，Agility 620 实际加载，随后 Nsight 等候附加超时。此次没有导出计数器数据，也没有进入 Vulkan 显式层注册。粒度选择参考 [NVIDIA Nsight Graphics Shader Profiler](https://docs.nvidia.com/nsight-graphics/UserGuide/shader-profiler.html)、[Ada Tuning Guide 13.5](https://docs.nvidia.com/cuda/ada-tuning-guide/index.html) 及 Louis Bavoil 2020 年的 [L2 工作组重排](https://developer.nvidia.com/blog/optimizing-compute-shaders-for-l2-locality-using-thread-group-id-swizzling/)。寄存器、分支及内存停顿仍待实测。日志位于 `artifact/render-graph/nsight-grouped-raygen/`。

附加超时后，回放继承的标准输出让批次无法进入下一项。另用已批准的清理关闭了本轮进程，并复核 Vulkan 显式层无新增项。隔离采集脚本已改用独立日志文件和有时限的等待，在管理员进程内校验并回收该轮回放。脚本语法已检查，尚无重新采集结果。

原日志顺序为启动回放、实际加载 Agility 620、在 `localhost:49152–49215` 等待可附加进程，最后超时。没有记录可附加进程或连接成功。本次只能归因到连接建立过程，无法确认拦截组件未载入还是未注册。NVIDIA 将 GPU Trace 的拦截连接与性能计数器授权分别说明。 [启动与连接](https://docs.nvidia.com/nsight-graphics/UserGuide/launch-application-overview.html) · [附加故障排查](https://docs.nvidia.com/nsight-graphics/UserGuide/troubleshooting.html#i-can-t-attach-to-the-application)

### 光学续追复用已确认命中

本轮在隔离回放保留分组 RayGen、原生 1080p、原 Bistro Outside 移动轨迹、RTX 4090／621.47、硬件求交、OMM、原始灯和曝光、六个光学事件、RELAX、REBLUR、DLAA。使用 `5f6dc3767` 上的帧图继续实验。前侧和后侧探针数、采样率、轮盘条件与介质状态不变。每配置 60 帧预热、84 帧阶段时间戳，两端使用主 DXC 1.8.2502.8，DX12 核对加载 Agility 620。

光学首段遇到需要继续的透射接口时只入队。续段从同一相机像素重建第一条反射射线，重新查询可见性并走原玻璃路径。联合探针也可能生成相同的续追任务。候选只保存两种生产者的首个已确认命中，按当前帧的像素暂存实例、三角形、未降精度重心坐标与距离，同时保存射线起点和方向。消费端只在起点和方向逐位相同时采用，在同一帧同一几何上重建命中。原光锥推进、材质求值、透射和实际选灯全部继续执行。原本直接进入延续队列的玻璃像素和未生成记录的路径继续求交。候选新增每像素 44 字节容量，只写实际续追的像素。调试的命中计数在单独进程采集，其帧时不进入正式对照。

设计对照 Samuli Laine、Tero Karras、Timo Aila 的波前论文（2013），用于衡量紧凑命中在阶段间传递与重复计算的代价。Alexey Panteleev 的 NVIDIA PSR（2020）提供保存交点与视线处理的背景，本实验用自己的工作队列和同帧几何，与 PSR 的虚拟 G-buffer 无关。Jakub Bokšanský、Cyril Crassin、Tomas Akenine-Möller 的折射光锥（2021）用于核对命中后依然推进纹理足迹。Juha Sjoholm（2022）与 Louis Bavoil（2025）的 NVIDIA 技术文讨论减少射线活跃状态。候选独立实现。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [Bokšanský 等](https://research.nvidia.com/publication/2021-08_refraction-ray-cones-texture-level-detail) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

| 后端 | 续追平均 ms | GPU FPS | P95 ms | 设备报告峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 3.949 → 3.890 | 42.03 → 41.98 | 24.807 → 25.131 | 5505.1 → 5594.7 |
| Vulkan | 3.836 → 3.777 | 42.35 → 42.50 | 25.049 → 25.101 | 6072.2 → 6130.3 |

移动末帧两端均约 22.30 万续追任务。其中约 21.10 万（94.6%）是主视线直接命中的透射材料，约 0.21 万来自普通反射首段，约 0.99 万来自联合探针。记录主要只覆盖后两类。候选显存理论容量增加 87.01 MiB，驱动整帧报告的峰值增量如表。前侧与后侧探针末帧数量逐端相同，Bistro 两端末帧平均 RGB8 绝对通道差分别为 0.045 和 0.045，P99 都为一级。GPU 整帧时间的轻微波动不作为提速证据。两端续追只省约 0.06 ms，收益与空间成本不匹配，保留隔离试验。原始数据为 `artifact/render-graph/{dx12,vulkan}-optical-hit-*`。

另一次 60 帧预热加 24 帧的诊断中，结束帧两端续追任务均为 231,754。DX12／Vulkan 分别复用了 13,793／13,481 次相同射线的最近命中，含分支重放同一首段的情况。两帧的普通反射续追加联合续追任务分别为 12,705／12,706 项。这里的次数代表实际省掉的最近命中调用，不是减少的完整像素光路或阴影查询。

### 光学 RayGen 以较小范围派发

原版光学两段各按 2,073,600 个逻辑线程派发，末帧实际任务约 77,000 和 223,000。候选保留原队列，将派发高度按四分之一取整到八行边界，1080p 时每段启动 522,240 个线程。队列超过一次派发容量时，着色器按整个派发的线程数继续读取后续任务。CPU 验证覆盖 483 组尺寸与任务数，包含不满 8×8 块、空队列、一次派发边界及满队列，检查每个任务恰好消费一次。沿用相同着色、随机序列和两段的依赖关系。禁用命中缓存和着色器诊断计数。对照保留 RayGen 及全部探针。

Tileink 独立按现有队列映射实现。参考 Mark Harris，NVIDIA，2013 年 Grid-Stride Loops 的线程分配原则，以及 Khronos、Microsoft 的设备侧间接 RayGen 命令，后者供判断是否值得加入两套原生命令。当前实验只更改着色器派发与循环，不使用间接派发。 [Harris](https://developer.nvidia.com/blog/cuda-pro-tip-write-flexible-kernels-grid-stride-loops/) · [Khronos，vkCmdTraceRaysIndirectKHR](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdTraceRaysIndirectKHR.html) · [Microsoft，DXR 1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#d3d12_indirect_argument_type)

| 后端 | 两条光学派发合计 ms | GPU FPS | P95 ms | 设备报告峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 4.449 → 4.322 | 41.91 → 42.16 | 25.746 → 24.690 | 5507.6 → 5515.3 |
| Vulkan | 4.074 → 3.938 | 43.66 → 44.83 | 23.605 → 22.754 | 6032.2 → 6253.3 |

各 60 帧预热、84 帧测量。两端探针、前光学和续追的各类末帧任务数全相同。DX12／Vulkan 平均 RGB8 绝对通道差为 0.053／0.045，P99 都为一级。光学阶段两端分别省 0.127／0.136 ms。Vulkan 的前侧探针与其他未改阶段也变快，不能把整帧的差归给光学。没有增加显式缓冲区，Vulkan heap usage 增量仍约 221 MiB，来源未确认。高覆盖队列的时长也未完成 GPU 复测，因此不进入默认配置。数据在 `artifact/render-graph/{dx12,vulkan}-optical-stride-*`。

从 Bistro 导出资料可数出 3462 个物件的材质条目，其中 43 个声明非零厚度，折射率共有多种。这是导入表的物件计数，不能代替像素覆盖或真实介质进出计数。结合续追的队列划分，接下来优先区分主玻璃的逐界面着色、真实介质栈与重复阴影查询的规模。维持薄片、实心介质以及后续命中完整兼容。

### DX12 Nsight 连接复查

已授权的复查只针对 DX12，未设置 Vulkan 层。复查的首个管理员进程因 Windows PowerShell 启动参数拼接错误在启动采集器前退出。改用参数表并在同版 PowerShell 以两款 Nsight 的 `--version` 验证。之后获准重启，确认回放同时加载 `D3D12Core.dll`、`WarpViz.Injection.dll` 和 `WarpVizTarget.dll`。此前确立的超时点可缩小到注入组件加载后的初始化、注册或连接。按这个回放 PID 查询本机套接字时未发现监听记录，该观测不能用于判断防火墙或主机端状态。日志保存在 `artifact/render-graph/nsight-dx12-retry-repaired`。

GPU Trace 仍在等待连接时超时，未导出报告。同一个管理员进程关闭本轮回放，随后用 Nsight Systems 2026.6.1 以 2 kHz 读取 RTX 4090 的整卡计数器，关闭 API 与 CPU 跟踪。Bistro 版仍用分组 RayGen、Agility 620、191,446 个 OMM 三角形及同一移动轨迹。48 帧预热、340 帧回放用来对齐指标，按预热结束与 GPU 计时写入位置截取会话的 10.220–17.640 秒，头尾各收 0.3 秒。整份报告 39 项指标、2,341,677 条记录，窗口内各项 14,839 个采样。管理员采集进程已退出，复核未加入 Vulkan 层。

| DX12 整卡指标 | 采样窗口内均值 |
| --- | ---: |
| GR Active | 98.53% |
| SMs Active | 86.05% |
| SM Issue 吞吐 | 15.84% |
| Compute Warps in Flight | 29.71% |
| DRAM 读取吞吐 | 16.85% |
| DRAM 写入吞吐 | 6.92% |

观察到的整卡读写带宽均低于峰值。现阶段证据支持优先拆着色器执行和数据依赖，不能把整卡数值解释为特定阶段的寄存器占用、RT Core 吞吐或单条指令停顿。未采到这些逐着色器指标。原始报告、SQLite 和已对齐概要分别为 `device-counters.nsys-rep`、`device-counters.sqlite` 和 `device-counters-summary.json`。 [NVIDIA Nsight Systems 2026.6.1 User Guide，GPU Metrics Sampling](https://docs.nvidia.com/nsight-systems/UserGuide/index.html#gpu-metrics)

### 玻璃分支回放的照明开销

在 `5f6dc3767` 上的分组 RayGen 工作树中，先区分主透射材质、光学界面与选灯成本。诊断保留原生 1080p、RTX 4090／621.47、Bistro Outside 同一移动轨迹（起点 179）、硬件求交、191,446 个 OMM 三角形、六个光学事件、原探针与灯光预算、NRD 与 DLAA。DX12 实际加载 Agility 620，使用 DXC 1.8.2502.8，SER 编译配置指向 1.9.2609。用 60 帧预热、24 帧回放，读取最后一帧的着色器计数。带计数运行的帧时不计入性能比较。

| DX12 续追末帧计数 | 数量 |
| --- | ---: |
| 主玻璃任务：薄片／封闭体／定向界面 | 216,844／2,205／0 |
| 续追中的最近命中函数调用／进入介质后的调用 | 436,475／38,064 |
| 选灯估计函数调用／独立可见性函数调用 | 411,992／286,976 |
| 最终回到预定分叉的子路径 | 8,833 |
| 重放公共前缀时可跳过的表面选灯估计 | 15,566 |

薄片占这个诊断帧的主玻璃任务 99.0%。非主玻璃任务和第二次及以后的命中仍可能进入封闭体。可见性计数是函数入口数，一次调用可能提前返回或遍历多个透明面。它既不是完整路径数，也不等于硬件阴影射线数。

每个延伸的玻璃分支已从头重放父路径，到预定分叉后清掉此前的照明。候选仅对能证明随后仍会分叉的池采样路径跳过将被清掉的表面着色，推进同样的太阳和局部灯随机数维度。仍执行原始交点、材质、吞吐量、菲涅尔分支、微表面采样以及介质传播。色散、程序材质和体积散射的 NEE 保留原入口。候选增加零条可见性或阴影查询，也未分配新图形资源。仅诊断模式扩充计数区。

Laine、Karras、Aila（2013）的波前路径追踪论文用于区分公共前缀的冗余计算与保存状态代价。Louis Bavoil（NVIDIA，2025）的报告用于区分跨射线活跃变量与射线数量，两者均需在本实现中实测。Pharr、Jakob、Humphreys 的 PBRT 第四版（2023）第 13.4 节用于核对选灯、可见性与路径采样的关系。候选和诊断由 Tileink 独立实现。查询先前的[全路径介质栈试验](bistro-rtxpt.md)发现 #236 和 #245 的 IOR 重读是不同的空间换时间方案，这里未重复该变体。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [PBRT 13.4](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)

每端两轮，每轮 60 帧预热、84 帧计时。第二轮反转顺序。表中阶段和帧时是两轮均值，P95 合并 168 帧计算。显存是设备用量峰值。

| 后端 | 续追 GPU ms | 全帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 3.986 → 3.970 | 24.195 → 24.331 | 41.33 → 41.10 | 26.092 → 26.092 | 5519.6 → 5516.0 |
| Vulkan | 3.877 → 3.554 | 23.695 → 23.087 | 42.20 → 43.31 | 25.721 → 25.153 | 6041.6 → 6074.8 |

DX12 插桩复测确认跳过了 15,566 个命中处的照明，选灯函数调用降到 396,429，可见性函数调用降到 285,783，约省 0.42% 的可见性调用。两次诊断的续追最近命中调用同为 436,475。正式短测的任务数、队列各类计数均逐端相同。首轮末帧整图的 RGB8 平均绝对通道差为 DX12 0.0473、Vulkan 0.0472，P99 均为一级。Vulkan 两次续追分别省 0.313、0.334 ms，DX12 分别增加 0.024 ms、减少 0.056 ms。整帧有未改阶段的波动，不能将总差归给本次改动。候选保留在隔离副本，尚未做复杂层叠玻璃和移动回归。原始记录为 `artifact/render-graph/{dx12,vulkan}-optical-prefix-*`，图像为 `{dx12,vulkan}-optical-prefix.jpg`。

### 用有窗口的 DX12 应用复现 GPU Trace 附加超时

在普通 Windows 权限运行 Nsight Graphics 2026.4.1。目标为本机 AMD GPUOpen 的 D3D12 Memory Allocator 窗口示例，使用系统 D3D12Core。按窗口帧触发，固定 GPU 时钟选项为原值。原先的离屏 Bistro 实验有 Agility 620、NRD 和 DLAA，此示例不依赖这些功能，可以检验是否为 Bistro 的启动方式所特有。所有工作写入 `artifact/render-graph/nsight-windowed-*`。

第一次运行 `ngfx-capture` 在 Vulkan 隐式层安装提示等待，无 DX12 结果。第二次以 N 回答同一提示，工具随后启动示例，连接成功并捕获一帧，导出 214,392 字节的 `d3d12-sample.ngfx-capture`。本次没有注册 Vulkan 层。按同一示例启动 `ngfx` GPU Trace Profiler，确认窗口存在且 `WarpViz.Injection.dll` 与 `WarpVizTarget.dll` 均已载入。采集器仍在 `localhost:49152–49215` 搜索后超时，没有 GPU Trace 报告。搜索过程的一次 TCP 快照记录采集器发出 63 个 `SYN_SENT`，快照内无示例 PID 的 TCP 端点，无搜索范围内的监听或已建立连接。此观测不能确认监听在其他时刻或地址的状态，不能据此归因于防火墙。退出码和采集结果保存在各自日志；只回收由本轮启动的示例。

再用 NVIDIA 的 `ngfx --replay` 接入上面保存的有效文件。可见回放窗口成功创建，初始化完成后仍在相同端口超时。回放自身记录 NVAPI `-166`，官方枚举为应用不在驱动配置中。窗口示例的实时附加同样失败，回放的 NVAPI 信息未用于归因。 [NVAPI 状态定义](https://docs.nvidia.com/nvapi/group__nvapistatus.html)

Windows 的 IPv4 和 IPv6 排除表都覆盖 `49152–49251`，包含 GPU Trace 客户端寻找的全部 64 个端口。在两个回环地址上逐个尝试绑定，128 次均返回 `WSAEACCES (10013)`。同一脚本在排除范围之外的 `49650` 成功绑定并建立 IPv4 和 IPv6 连接。结合模块、端口和重复启动证据，当前默认 GPU Trace 附加路径的已验证阻塞条件是 Windows 的端口排除。原始记录为 `nsight-windowed-trace-dx12/loopback-check.txt`。未确认创建该排除范围的服务。本轮未修改端口、防火墙、驱动权限和频率。

本地 2026.4.1 的 `ngfx --help-all` 与 NVIDIA 的 Graphics 连接手册未给出该搜索范围的换端口选项。Nsight Compute 有单独的 `--port`，不能据此推定 Graphics 支持。SDK 文档说明程序内 GPU Trace 仍需附加主机，不能替代端口验证。Graphics Debugger 的 Live Replay 另有 UI 入口，尚未验证。NVIDIA 论坛中 Crashy（2021）的远程连接观察与 NVIDIA 的 An（2026）的重启排查建议均未用作本机根因判定。 [Microsoft Winsock 10013](https://learn.microsoft.com/en-us/windows/win32/winsock/windows-sockets-error-codes-2) · [Microsoft 排除端口说明](https://learn.microsoft.com/en-us/troubleshoot/windows-server/networking/error-10013-wsaeacces-is-returned) · [Graphics 连接选项](https://docs.nvidia.com/nsight-graphics/UserGuide/launch-application-overview.html) · [Compute CLI](https://docs.nvidia.com/nsight-compute/NsightComputeCli/) · [Graphics SDK](https://docs.nvidia.com/nsight-graphics/UserGuide/sdk.html) · [Graphics Debugger](https://docs.nvidia.com/nsight-graphics/UserGuide/graphics-capture-ui.html) · [2021 论坛](https://forums.developer.nvidia.com/t/cant-find-any-process/165035) · [2026 论坛](https://forums.developer.nvidia.com/t/nsight-is-stuck-in-searching-for-attachable-process/356411)

NVIDIA Nsight Graphics 2026.4.1 的《Troubleshooting》用于区分启动、目标内拦截和主机附加，《Graphics Capture CLI》与《GPU Trace Overview》用于确认两个采集入口和帧触发定义。《After a Process is Connected》用于核对连接先于报告采集。AMD GPUOpen 的 D3D12 Memory Allocator 示例仅作为本机诊断负载，未集成。 [故障排查](https://docs.nvidia.com/nsight-graphics/UserGuide/troubleshooting.html#i-can-t-attach-to-the-application) · [Graphics Capture CLI](https://docs.nvidia.com/nsight-graphics/UserGuide/graphics-capture-cli.html) · [GPU Trace CLI](https://docs.nvidia.com/nsight-graphics/UserGuide/gpu-trace-overview.html#generate-gpu-trace-capture-from-a-command-line) · [连接后流程](https://docs.nvidia.com/nsight-graphics/UserGuide/after-launch.html) · [AMD 示例](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator/blob/master/src/D3D12Sample.cpp)

### 用窗口回放拆分前侧探针成本

在 `5f6dc3767` 上的分组 RayGen 工作树旁复用现有 `reference_trace` 回放、Win32 窗口和 DX12／Vulkan 呈现宿主。内部渲染维持 1920 × 1080，显示窗口为 960 × 540。每帧先等待并读取 3D GPU 时间戳，再在同一个设备上将结果交给窗口呈现。以下 GPU 时间口径不包含窗口拷贝和 Present 等待。用本地 Agility 配置核读 DX12 实际加载版本，并比对每个诊断模式的图形后端报告、探针数量和相机轨迹。

用同一条前侧 RayGen 管线、同一运行时分支基线切换诊断模式。分别让延伸段不执行、对抽到的光源使用常量可见性、跳过选灯、保留实际首交和区间地址但合成命中颜色、以及跳过间接光入级联的写入。跳过池选灯的试验保留原随机数维度。诊断改动会影响写入数据和下游工作，按同一模式的前侧阶段边界比较。各部分的差值不可相加，也不可解释成单个 GPU 指令的代价。没有把这些诊断模式接进生产选项。

首轮构建暴露原窗口示例的 Win32 模块从示例 app 取结果类型。改为引用已有的宿主结果类型。保留原测试宿主的 Agility 选择。查阅 Microsoft DXGI 和 Khronos WSI 定义区分 GPU 计时、队列提交和窗口同步，NVIDIA Nsight Graphics 工作流和 Shader Profiler 定义了阶段定位和单着色器停顿分析的差别。Evgeny Makarov（NVIDIA，2023）用于评估次级表面照明复用。已有的[混合光追屏幕复用试验](bistro-hybrid-lanes.md#二次命中候选分布与屏幕复用)表明要验证同一表面与可见性，本试验没有用替代值作为生产估计。 [Microsoft Present](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-present) · [Khronos Present](https://docs.vulkan.org/refpages/latest/refpages/source/vkQueuePresentKHR.html) · [NVIDIA 工作流](https://docs.nvidia.com/nsight-graphics/UserGuide/expected-workflow.html) · [Shader Profiler](https://docs.nvidia.com/nsight-graphics/UserGuide/shader-profiler.html) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/)

RTX 4090／621.47，Bistro Outside 横向兼景深移动、轨迹原点 179。每个模式 60 帧预热与 84 帧采样，实际呈现 144 帧。硬件求交、191,446 个 OMM 三角形、NRD 双路、DLAA、六个光学事件。DX12 实际加载 Agility 620，前／后探针末帧为 1,964,107／89,693。对照的诊断基线含测试分支但不跳过工作。在 DX12，诊断基线和普通回放末帧 RGB8 平均绝对通道差 0.0455、P99 一级。窗口和已有离屏基线 P99 同为一级。

| DX12 模式 | 前侧 GPU ms | 前侧 P95 ms | 整帧 GPU ms | 整帧 P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 普通基线 | 9.577 | 10.125 | 23.707 | 24.695 | 5519.8 |
| 诊断基线 | 9.729 | 10.181 | 23.861 | 24.777 | 5530.4 |
| 跳过续追以及续追结果的局部辐照度写入 | 3.427 | 3.841 | 17.405 | 18.094 | 5531.0 |
| 抽灯后使用常量可见性 | 8.056 | 8.681 | 22.004 | 22.862 | 5530.3 |
| 跳过池内选灯 | 6.420 | 7.021 | 20.565 | 22.079 | 5530.2 |
| 首次探针求交后用固定命中值 | 2.293 | 2.643 | 16.258 | 17.158 | 5528.9 |
| 跳过级联区间写入 | 9.313 | 9.858 | 23.557 | 24.347 | 5535.4 |

首交固定值仍支付探针发射、遍历、已知命中距离导向的级联定位和区间输出，同时没有为联合探针生产透明续追任务。此组下游计时不能与其他组独立相减。DX12 前侧的续追块消融为 6.302 ms，级联写入为 0.417 ms，方向调度或空间级联地址无法解释这 6.302 ms。实际代码同时执行后续几何查询、材质解码、光源估计，并为特定路径追加辐照度写入。三项工具和开关为局部诊断，不包含可替代的照明。原始图和时间表位于 `artifact/render-graph/dx12-front-window-*`。

| Vulkan 模式 | 前侧 GPU ms | 前侧 P95 ms | 整帧 GPU ms | 整帧 P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 普通基线 | 9.167 | 9.633 | 23.171 | 24.708 | 6064.2 |
| 诊断基线 | 9.025 | 9.623 | 22.886 | 24.839 | 6071.7 |
| 跳过续追以及续追结果的局部辐照度写入 | 3.331 | 3.704 | 16.841 | 17.515 | 6058.2 |
| 抽灯后使用常量可见性 | 7.504 | 7.893 | 21.352 | 21.990 | 6073.2 |
| 跳过池内选灯 | 6.064 | 6.529 | 19.807 | 21.188 | 6072.5 |
| 首次探针求交后用固定命中值 | 2.156 | 2.174 | 15.557 | 16.156 | 6073.5 |
| 跳过级联区间写入 | 8.573 | 8.806 | 21.976 | 22.501 | 6072.2 |

Vulkan 前／后探针末帧分别为 1,964,098／89,693，所有模式一致。普通与诊断基线的 RGB8 平均绝对通道差 0.0460、P99 一级。两端均在渲染完成之后另行产出对比图并检查。续追块占带诊断前侧阶段约 63%–65%。单独跳过全段抽灯可见性约少 1.5–1.7 ms，级联区间写入约少 0.4–0.5 ms。即使丢掉整个续追块，整帧也还有 16.8–17.4 ms。达到 120 FPS 还需解决其他阶段。Vulkan 原始文件为 `artifact/render-graph/vulkan-front-window-*`，两端摘要为 `{dx12,vulkan}-front-window-summary.json`。

复查 Boissé 等（AMD，2022）《GI-1.0》和 AMD FidelityFX Brixelizer GI 1.0.1 的间接光缓存传播。它们利用已缓存的照明省掉部分后续射线，需分别验证远场可见性、动态遮挡和光照传播。此次只用于判断下一轮拆解位置，未引入其稀疏采样、世界缓存或 SDK 代码。 [GI-1.0 技术报告](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf) · [AMD 技术说明](https://gpuopen.com/fidelityfx-brixelizer/) · [Brixelizer GI 1.0.1](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/brixelizer-gi/)

#### DX12 续追逐跳读回

同一轨迹与配置，60 帧预热、24 帧回放。只对该末帧读回函数入口数量，计数运行的帧时排除。前侧有 1,912,833 次探针射线最近命中查询入口，得到 1,623,945 个命中。1,623,151 个命中进入常规续追，794 个进入封闭介质求解。常规续追额外发起 2,912,536 次最近命中查询，前两跳分别为 1,543,418 和 1,284,003，第三跳及以后共 85,115。实际子路径还得到 2,577,008 个后续命中，其中 2,498,885 个非末端命中各自执行选灯。78,123 个末端命中中只有 167 个确实读取到非零的可见自发光。

前侧的抽灯可见性函数调用总数为 2,896,780，包含续追和探针首个命中的选灯。最近命中次数为 Tileink 查询入口，可能在函数内部使用其他 RT 检查。遮挡次数同样为函数调用，不能直接换算成硬件射线。前两跳占常规续追查询的 97.1%，仅优化稀有的末端发光无法触及大多数工作。保留 196 万探针时，优先考虑如何重用前两跳的实际着色与光源估计，并继续保留镜面与透射的实际路径。原始计数为 `artifact/render-graph/dx12-front-window-detail-counts/log.txt`。

在这一构建另开同配置的 60+84 帧回放，关闭计数。所有组保留同样的前／后探针数、透明续追队列数和原始样本种子。只跳过后续命中的池内照明时，仍维持向后传递的随机数维度。截断诊断都保留首次续追的命中距离。DX12 结果如下。

| 前侧续追内的隔离项 | 前侧 GPU ms | 整帧 GPU ms | 整帧 P95 ms | 相对本组基线 RGB8 通道差均值 |
| --- | ---: | ---: | ---: | ---: |
| 完整诊断基线 | 9.925 | 24.176 | 25.332 | — |
| 跳过末端追加查询 | 9.449 | 23.497 | 24.513 | 0.086 |
| 保留查询，跳过续追命中处的选灯和该光源遮挡 | 7.555 | 21.720 | 23.502 | 5.391 |
| 只保留首次续追 | 7.241 | 21.487 | 22.489 | 2.028 |

第二次及更多的续追即使在相机射线处理结束后仍由探针主动发起。现有代码在漫反射使用 NRD 时为普通续追选两次常规延伸，随后只允许满足条件的末端高光事件。这些射线和选灯发生在送入 NRD 之前。全删末端追加查询会少量丢失发光贡献，跳过后续灯光和截断第二跳也有可见差异，三组均只作为诊断。计时差有交叉范围，不相加。对照顺序为原始、跳过末端、跳过后续选灯、只保留首次续追。图与摘要见 `dx12-front-window-detail-diagnostic.jpg`、`dx12-front-window-detail-summary.json`。

### 前侧探针按材质需求准备命中属性

逐跳计数表明前侧探针在一帧中额外查询约 291 万次最近命中，需要为其中约 258 万个后续交点解析表面。已有全路径试验 #320–321 预计算了四个纹理槽的存在位及块纹理层级地址。Bistro 的混合光追已经实际选中 `CoreRepeat`，其材质循环已跳过未绑定纹理。此次测量的空工作发生在采样前的三角形属性准备。 [已有全路径材质目录](bistro-rtxpt.md#320321-重复寻址材质的图页记录和预计算层级偏移)

候选从实际编码后的图页描述生成当前材质的纹理槽、材质图和 CoreRepeat 层级过滤标记，写到现有材质行中的保留位置，不增加资源容量。前侧探针在没有消费者时跳过纹理坐标、切线或纹理导数。检测到法线图或涂层法线图时仍计算相同切线。CoreRepeat 原使用贴图坐标导数选择层级时沿用同一算法。通用过滤分支有任意纹理即继续计算导数。自定义点材质仍走原路径。有材质图的材质保留 UV。几何锚点、光圈直径、法线插值、贴图和阴影采样公式未改。这个独立候选只特化前侧探针，不添加完整光路、可见性查询或遮挡查询。

首次试验把保留字段仅放在 GPU 材质表初始化中。逐帧材质比较从原始编码重新生成行，误报表面发生变化，导致 DX12 与 Vulkan 的历史每帧重置。两端这一轮的候选帧时和图像排除。修正版让初始化和变更比较共同使用 `Atlas::query_material` 写入派生信息。复测校验目标帧已累计到 143 且历史有效，再比同轨迹前侧队列和图像。初次失败日志为 `artifact/render-graph/{dx12,vulkan}-front-window-attrs-candidate`。

Matt Pharr、Wenzel Jakob、Greg Humphreys 的 PBRT 第四版（2023）中《Texture Sampling and Antialiasing》用于验证纹理足迹何时必需，《Wavefront Rendering on GPUs》用于核对材料特化的边界。Jakub Bokšanský、Cyril Crassin、Tomas Akenine-Möller（2021）的《Refraction Ray Cones for Texture Level of Detail》用于确认继续保留其层级选择精度。NVIDIA 的 Evgeny Makarov（2023）和 Louis Bavoil（2025）用于区分次级着色需求、活跃字段和重用代价。Samuli Laine、Tero Karras、Timo Aila（2013）讨论动态分歧的开销。Microsoft HLSL《Flow Control》用于核对按材质分支的语义。候选没有移植这些作品的源码或纹理过滤器。 [PBRT 纹理足迹](https://pbr-book.org/4ed/Textures_and_Materials/Texture_Sampling_and_Antialiasing) · [PBRT 材质特化](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation) · [折射光锥](https://research.nvidia.com/publication/2021-08_refraction-ray-cones-texture-level-detail) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Microsoft HLSL](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-flow-control)

RTX 4090 上的 Bistro Outside 窗口回放沿用同一 1920×1080 轨迹，60 帧预热后记录 84 帧，分别交换运行顺序。保留 1 SPP、6 跳光学预算、硬件 OMM、NRD 和 DLAA。前侧探针均用现有分组 RayGen。两端各对照组的探针任务和光学队列计数完全一致，最后一帧历史有效。下表为同一对照中基线到候选的变化，显存为采样期间峰值。

| 后端与顺序 | 前侧探针均值（ms） | 整帧 GPU 均值（ms） | GPU FPS | GPU P95（ms） | 显存（MiB） |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 9.552 → 9.966 | 23.756 → 24.028 | 42.09 → 41.62 | 24.902 → 24.796 | 5529.8 → 5528.9 |
| DX12 候选先跑 | 9.631 → 10.031 | 23.675 → 24.158 | 42.24 → 41.39 | 24.715 → 24.964 | 5534.3 → 5531.9 |
| Vulkan 基线先跑 | 8.935 → 9.076 | 22.809 → 22.719 | 43.84 → 44.02 | 24.699 → 24.187 | 6072.5 → 6072.5 |
| Vulkan 候选先跑 | 9.004 → 9.082 | 22.602 → 22.754 | 44.24 → 43.95 | 23.380 → 24.388 | 6061.9 → 6072.5 |

同帧 RGB8 通道绝对差均值 0.041–0.046，P99 均为 1。检查了整图及差异最大区域。两轮前侧探针均变慢，整帧也没有稳定收益，候选留在实验副本。无每条着色器指令的硬件计数，不能区分增加的读取、分支或寄存器成本。原始数据与对照图在 `artifact/render-graph/` 内的 `probe-attributes-summary.json` 和 `*-probe-attributes-*-comparison.jpg`。

### 窗口版 Bistro 的 Graphics Capture 兼容性

RTX 4090 驱动 621.47，Nsight Graphics 2026.4.1，Bistro 使用同一有窗口的 DX12 回放、实际加载 Agility 620。`ngfx-capture` 已连接目标，Bistro 完成前 60 帧和历史预热。拦截层先报告 `ID3D12Device::CheckFeatureSupport1` 不兼容，随后在捕获第 61 帧的 `Capture Begin` 退出，文件为 0 字节。用户提供的栈将一次读地址 `0x8` 的访问冲突定位在 `ngfx-capture-interception.dll`。当前符号和日志不足以将故障精确归到该查询函数。GPU Trace 的默认本机连接超时另见窗口示例的端口复查。

诊断对照用 `TILEINK_DX12_SYSTEM_RUNTIME=1` 加载系统运行时 616，工具仍能连接，但回放宿主按已有的 Agility 校验退出，未进入采集。这个对照不能判定 616 下的帧捕获是否可用。两次日志在 `artifact/render-graph/nsight-windowed-bistro-dx12*/`。NVIDIA 的 2026.4.1 驱动要求是 Windows Release 620 或更新，实测驱动符合。Microsoft 的 DirectX 规范说明 `CheckFeatureSupport1` 增加 SDK 版本参数以限制报告的能力分级。应用在 1.620 上也能调用原查询，因而可以保持运行时不变来隔离这个接口。诊断避免使用忽略不兼容的选项，保持捕获有效性检查。 [NVIDIA 发行说明](https://docs.nvidia.com/nsight-graphics/ReleaseNotes/index.html) · [NVIDIA 捕获 CLI](https://docs.nvidia.com/nsight-graphics/UserGuide/graphics-capture-cli.html) · [NVIDIA 捕获与 Live Replay](https://docs.nvidia.com/nsight-graphics/UserGuide/graphics-capture-ui.html#gpu-trace) · [NVIDIA 捕获 SDK 设置](https://docs.nvidia.com/nsight-graphics/NsightGraphicsSdk/struct_n_g_f_x___graphics_capture___injection_settings___v1.html) · [Microsoft D3D12 能力查询规范](https://github.com/microsoft/DirectX-Specs/blob/master/d3d/D3D12CheckFeatureSupportWithSDKVersion.md) · [Microsoft 访问冲突说明](https://learn.microsoft.com/en-us/shows/Inside/C0000005)

第二次对照保持 Agility 620、7,386,522 个三角形（191,446 个使用 OMM）、NRD、DLAA 和轨迹，只在实验回放副本改用 `CheckFeatureSupport`。原警告消失，工具报告另一个不兼容调用 `ID3D12VideoDevice::CreateVideoEncoder`。采集仍止于 `Capture Begin`，文件仍为 0 字节。Microsoft 文档确认该调用用于创建视频编码器，与光追能力查询分属不同接口。项目代码中没有找到直接调用，无法从目前的栈识别调用方。局部回退查询不能单独解决 Bistro 的捕获。原始记录在 `artifact/render-graph/nsight-windowed-bistro-dx12-legacy-query/`。 [Microsoft 视频编码器 API](https://learn.microsoft.com/en-us/windows/win32/api/d3d12video/nf-d3d12video-id3d12videodevice3-createvideoencoder)

第三次对照沿用旧查询、Agility 620、同样的几何和 NRD，只关闭临时宿主的 DLAA。渲染器报告 `anti_aliasing: Off`，第 60 帧历史有效。`CreateVideoEncoder` 警告继续出现。第 61 帧 `Capture Begin` 后仍然退出，捕获文件为 0 字节。可以排除 DLAA 渲染步骤是这个复现的必要条件，无法从警告判断视频编码器调用是否直接引发崩溃。窗口示例抓帧有效和 Bistro 抓帧失败同时成立。所有兼容性对照均使用窗口且没有产出可用的 Bistro 抓帧或着色器计数器。没有改动渲染器、全局驱动配置或网络配置。原始记录在 `artifact/render-graph/nsight-windowed-bistro-dx12-legacy-query-no-dlaa/`。

### 前侧探针首次续追命中后的硬件重排

同一分组 RayGen 的逐跳计数中，首次常规续追约发出 154 万次最近命中查询。旧混合实验在任务入口和玻璃续追中测试过 SER。这次将重排点移到前侧探针的首个常规续追命中之后、材质解码与选灯之前。未命中的线程已退出续追。通过命中实例号低六位提示局部性，保留每条路径的随机数、材质、原始命中和光线。未增加可见性、遮挡查询或完整路径。只有支持实际重排的 DX12 设备上的分组 RayGen 编译候选，控制侧使用原 RayGen。这里实测的差包含从主编译器到 SM 6.9 的切换，不能单独归因给重排指令。

以 `5f6dc3767` 上已接入的分组前侧探针为基线。RTX 4090／621.47，窗口 Bistro Outside 内部及输出皆为 1920×1080。原生求交、OMM、1 SPP、6 个光学事件、NRD、DLAA、相同移动轨迹和灯光。DX12 加载 Agility 620，控制侧 DXC 1.8.2502.8，候选前侧使用配置的 DXC 1.9.2609。计时使用 60 帧预热、84 帧测量，另交换运行顺序。阶段时间和整帧分别统计。

Louis Bavoil（NVIDIA，2025）指出重排可能改善命中后工作的一致性，也可能因跨重排点的活跃状态增加溢出和传输成本。Microsoft 的 DXR 规范用于核对重排与波行为。Khronos 的 Vulkan 与 SPIR-V 规范用于核对另一端接口，本轮现有 Vulkan 编译路径没有接入该能力。此前恢复原生不透明标志的试验约有 45% 重查。Van Antwerpen（NVIDIA，2023）的保守偏移和 Sjoholm（NVIDIA，2022）的遍历建议提供另一个方向，此轮保留精确起点及接触测试。 [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#maybereorderthread-divergence-behavior) · [Khronos Vulkan](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_ray_tracing_invocation_reorder.html) · [Khronos SPIR-V](https://github.khronos.org/SPIRV-Registry/extensions/EXT/SPV_EXT_shader_invocation_reorder.html) · [van Antwerpen](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [旧混合 SER 试验](bistro-hybrid-lanes.md)

首轮的编译产物用 DXC 1.9.2609.5 反汇编，确认包含 `dx.op.maybeReorderThread`（六个提示位）。所有运行完成 144 次窗口呈现，各对照的前侧任务、光学队列和第 143 帧历史状态一致。阶段时间是整个前侧探针派发，不是单个重排点的计时。

| DX12 顺序 | 前侧探针均值（ms） | 整帧 GPU 均值（ms） | GPU FPS | GPU P95（ms） | 显存峰值（MiB） |
| --- | ---: | ---: | ---: | ---: | ---: |
| 基线先跑 | 9.535 → 14.227 | 23.991 → 28.341 | 41.68 → 35.28 | 25.938 → 29.169 | 5535.0 → 5574.7 |
| 候选先跑 | 9.594 → 14.238 | 23.972 → 28.534 | 41.72 → 35.05 | 25.889 → 29.547 | 5538.3 → 5574.3 |

检查了 DX12 整帧和差异最大的区域，RGB8 平均绝对通道差 0.055–0.058，P99 为 1。首次续追命中处的重排候选出现可复现的性能回退。原始数据与拼图在 `artifact/render-graph/probe-ser-summary.json` 和 `artifact/render-graph/dx12-probe-ser-*-comparison.jpg`。

随后用同一编译后的回放程序构建两份前侧 DXIL，均选择 DXC 1.9.2609.5 与 SM 6.9，控制侧仅省去调用。两个顺序中仍保持探针计数 1,964,107／89,693（前侧／后侧）、相同光学任务和历史。复测数据如下。

| 同编译器 DX12 顺序 | 前侧探针均值（ms） | 整帧 GPU 均值（ms） | GPU FPS | GPU P95（ms） | 显存峰值（MiB） |
| --- | ---: | ---: | ---: | ---: | ---: |
| 关闭重排先跑 | 9.471 → 14.131 | 23.904 → 28.215 | 41.83 → 35.44 | 25.817 → 29.145 | 5532.7 → 5564.1 |
| 开启重排先跑 | 9.519 → 14.137 | 23.811 → 28.362 | 42.00 → 35.26 | 25.173 → 29.413 | 5534.6 → 5576.9 |

同编译器的平均前侧增量为 4.64 ms。仅切换编译路径的耗时接近原 DXIL 基线。回退随添加重排点复现，尚无法区分重新分组、寄存器分配或跨重排点活跃状态的成本。本轮不接入该重排点，不扩展 Vulkan。保留原分组 RayGen。数据与质量对比为 `artifact/render-graph/probe-ser-compiler-summary.json` 和 `artifact/render-graph/dx12-probe-ser-compiler-*-comparison.jpg`。同编译器的 RGB8 平均绝对通道差为 0.058–0.059，P99 为 1。后续只有在缩短跨阶段状态后才值得重新测试该位置。

### 前侧探针剔除完整落在背面的三角形灯样本

上一轮每帧前侧有约 250 万个续追命中需要重新选灯。当前的池内抽取会对采到的网格灯计算三角形立体角、端点和发光贴图，再用接收面几何法线判断响应。对于无背面透光的材质，灯面三个顶点均在接收面背面时，整个三角形在同一半空间。原实现对这种样本的漫反射与高光响应都为零。

隔离候选只改前侧探针的灯池分支。沿用抽到的灯号和随机数，读取现有三角形的中心与边，从三个有向距离判定整体不受光。容差用参与重建的坐标和边的绝对量计算，保留接近分界的样本。保留薄片背面透光、所有跨接收面边界的灯、未剔除样本的原立体角、PDF、发光贴图及可见性。没有改灯池分布、没有重抽，输出是同一个零贡献样本。未修改主阴影、镜面续追、后侧探针或全路径。另用末帧计数记录三角形灯估计次数和提前结束数量；计数构建与计时构建分开。

以 `5f6dc3767` 上已有分组 RayGen 为基线。RTX 4090／621.47、窗口 Bistro Outside 原生 1920×1080，移动轨迹 179，相同曝光、灯状态、1 SPP、6 个光学事件及 191,446 个 OMM 三角形。维持 NRD、DLAA、硬件求交和全部探针。DX12 核验实际加载 Agility 620，两个后端用原主 DXC 1.8.2502.8。60 帧预热、84 帧计时，交换基线与候选的顺序。阶段与整帧均使用 GPU 时间戳。

Pharr、Jakob、Humphreys（2023）PBRT 第四版《Triangle Meshes》《Diffuse Reflection》和《Light Interface》用于核对立体角取样与反射半球。James Arvo（1995）的球面三角形论文是现有采样器的背景。半空间判断独立实现。Khronos Vulkan 工作组的《Ray Traversal》用于确认微图的候选语义。Aila、Laine（2009）讨论遍历和执行效率，本轮不更改 BVH、射线分组或阴影算法。PBRT 的球光支持域同属相关背景，本试验仅限三角形。 [PBRT 三角形](https://pbr-book.org/4ed/Shapes/Triangle_Meshes) · [PBRT 漫反射](https://pbr-book.org/4ed/Reflection_Models/Diffuse_Reflection) · [PBRT 灯接口](https://pbr-book.org/4ed/Light_Sources/Light_Interface) · [PBRT 球光](https://www.pbr-book.org/4ed/Shapes/Spheres) · [Arvo](https://cs.brown.edu/stc/resources/pub-a-g.html#ARVO95a) · [Khronos](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html) · [Aila 和 Laine](https://research.nvidia.com/publication/2009-08_understanding-efficiency-ray-traversal-gpus)

CPU 侧用 1,048,576 组 float32 三角形和接收平面验证判定的数值边界，涵盖多种绝对坐标和边长。456,443 个通过提前结束条件的三角形，对三个顶点和两个内部样点，使用面积采样与立体角采样的两种位置重建式均未得到位于接收面正侧的点。这个随机检查仅核对半空间条件，不能代替 GPU 图像。

| 后端与顺序 | 前侧 GPU 均值（ms） | 整帧 GPU 均值（ms） | GPU FPS | GPU P95（ms） | 峰值显存（MiB） |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 9.566 → 9.853 | 23.775 → 24.222 | 42.06 → 41.29 | 25.771 → 25.210 | 5527.8 → 5528.7 |
| DX12 候选先跑 | 9.576 → 9.849 | 23.990 → 24.318 | 41.68 → 41.12 | 25.533 → 26.002 | 5530.1 → 5534.2 |
| Vulkan 基线先跑 | 8.929 → 8.916 | 22.574 → 22.476 | 44.30 → 44.49 | 23.594 → 22.957 | 6072.4 → 6073.7 |
| Vulkan 候选先跑 | 8.897 → 8.952 | 22.564 → 22.530 | 44.32 → 44.39 | 23.213 → 23.222 | 6072.5 → 6076.7 |

各对照均完成 144 次呈现且第 143 帧历史有效。同一后端的前后探针与光学队列计数相同。检查两端整图与差异最大裁区，末帧 RGB8 平均绝对通道差 0.044–0.047，P99 为 1。DX12 前侧耗时两轮都增加，Vulkan 无稳定的前侧收益。候选留在隔离副本。原始数据及图在 `artifact/render-graph/mesh-horizon-summary.json` 与 `artifact/render-graph/*-mesh-horizon-*-comparison.jpg`。

独立的第 83 帧计数中，DX12 提前结束 191,294／1,103,432 次网格灯取样（17.34%），Vulkan 为 191,334／1,103,159（17.34%）。两端均仍产生约 290 万次可见性函数调用。提前结束发生在本来已判零的样本上，去掉了发光面求值，没有就此减少相交或遮挡查询。数据在 `{dx12,vulkan}-front-window-mesh-horizon-counts/log.txt`，计数运行的时间不纳入前表。

继续评估可见表面上的照明复用时，需要先计数真实次级命中与当前帧接收面记录的重合率，并单独检查离屏、材质响应和运动。Epic Games 的 UE 5.9 资料区分了 Screen Tracing、Surface Cache 与 Hit Lighting，参考其分工来设计下一步诊断。该候选没有引入投影复用或历史缓存。 [Epic Games 屏幕追踪](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine?application_version=5.9) · [Epic Games Lumen Performance Guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)

### 前两跳次级命中与当帧接收面的重合率

当前前侧探针逐跳计数约有 250 万次续追命中现场选灯。现有光学入口的 `hy_screen_hit` 在硬件命中后检查同一三角形，部分反射可以读取当帧 `base_hdr`。前侧探针发生在 Base 合成之前，无法读同一份合成图。另外 `sunlight` 的第 2 层是 RELAX 前的未乘反照率直接漫反射，包含主相机处已求得的选灯与可见性。两者都不能直接代表任意次级交点的出射辐射，尤其是镜面、薄片透光、法线贴图及不同位置的接触阴影。

本轮只统计对应关系。在隔离回放的前侧探针内，真实最近命中、光路与材质照常执行。只计前两次普通延伸中实际走到选灯的顶点。先投影到当前帧最近像素，核对 `receivers` 中同实例与同三角形及有效命中，继续检查朝向。然后记录材质相同、无金属、无透射、无背面透光、漫反射正值、着色法线符合已有直接光重用阈值的分组，再限定到一个相机像素的世界空间足迹内。最后单独统计已有设置不会给该材质追踪独立光泽的分组，该条件不代表镜面项为零。所有约束从通用材质和现行几何记录推导，没有物体、灯或机位特例。没有将屏幕照明写回，也没有新增相交和遮挡查询。

以 `5f6dc3767` 上已有分组 RayGen 为基线。RTX 4090／621.47，Bistro Outside 原生 1920×1080 窗口、原曝光、1 SPP、6 个光学事件、原生硬件求交与 191,446 个 OMM 三角形、NRD 与 DLAA。DX12 核验 Agility 620，主 DXC 1.8.2502.8。两端都有固定机位与原移动轨迹（相位 179）的 60+24 帧回放，报告第 83 帧计数。同一个实验构建另跑移动对照，仅开启已有的计数器。原始记录为 `artifact/render-graph/{dx12,vulkan}-probe-screen-match-{control,motion,static}`。所有插桩帧时排除在性能结论之外。

Evgeny Makarov（NVIDIA，2023）给出同侧的次级命中使用屏幕材质或照明的建议。AMD GPUOpen 的 FidelityFX Hybrid Reflections 样例提示屏幕着色可能引入伪影。AMD 的《GI-1.0》（2022）定义屏幕与世界缓存的不同覆盖范围，并指出次级位置未必有屏幕样本。FidelityFX Brixelizer GI 与其植被文章介绍用前帧照明构建稀疏缓存，本诊断没有使用前帧照明或世界缓存。Ouyang、Liu、Kettunen、Pharr、Pantaleoni（2021）的 ReSTIR GI 属于另一种路径重采样，仅用于区分路径样本和现成颜色的复用。自动对照独立实现，沿用 Tileink 已有光学路径的同三角形确认思路。 [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [AMD Hybrid Reflections](https://gpuopen.com/manuals/fidelityfx_sdk/samples/hybrid-reflections/) · [AMD GI-1.0](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf#page=9) · [AMD Brixelizer GI](https://gpuopen.com/fidelityfx-brixelizer/) · [AMD Foliage](https://gpuopen.com/learn/brix-foliage-gi/brix-foliage-gi-foliage_in_brixelizer_gi/) · [Ouyang 等](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing)

| 后端与机位 | 前两跳选灯点 | 投影到屏幕 | 同一三角形 | 同侧 | 漫反射材质条件 | 像素足迹内 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 移动 | 2,498,885 | 51.86% | 16.72% | 15.41% | 11.70% | 8.82% |
| DX12 固定 | 2,520,478 | 51.25% | 16.45% | 15.19% | 11.63% | 8.89% |
| Vulkan 移动 | 2,499,042 | 51.85% | 16.72% | 15.41% | 11.70% | 8.82% |
| Vulkan 固定 | 2,520,541 | 51.25% | 16.46% | 15.20% | 11.63% | 8.89% |

同一后端的移动对照与插桩版，继续求交、选灯和探针任务的总数一致。可见性函数计数相差 DX12 3 次、Vulkan 10 次，末帧全图 RGB8 绝对差平均分别 0.039 和 0.044、P99 均为 1。拼图与数据为 `artifact/render-graph/*-probe-screen-match-comparison.jpg` 和 `probe-screen-match-summary.json`。固定与移动两端结论一致。即便允许这些符合足迹的表面全部复用，也只能覆盖约 22 万个选灯点，并仍需原来的求交和未复用的方向相关项。不能从覆盖率线性外推 GPU 时间。不推进这条屏幕直读路径作为主性能方案。

调研范围也核对了 Müller 等（2021）的神经辐射缓存、Nicolet 等（2023）的递归控制变量，以及 PBRT 第四版的蒙特卡洛习题。它们是另一个估计量的背景，本次没有引入神经模型或用概率校正来替代照明。 [Müller 等](https://research.nvidia.com/publication/2021-06_real-time-neural-radiance-caching-path-tracing) · [Nicolet 等](https://research.nvidia.com/publication/2023-05_recursive-control-variates-inverse-rendering) · [PBRT](https://www.pbr-book.org/4ed/Monte_Carlo_Integration/Exercises)

### 前侧探针用硬件确认实心遮挡

同一配置的前侧约有 290 万次可见性函数调用，屏幕样本只能覆盖少数选灯点。基线为强制把三角形送到着色器逐个检查。候选让普通 RayQuery 在硬件确认第一处不透明命中时结束，验证其不是出发面、发光端点、相邻数值接触、排除对象或区间外命中，再确认原覆盖函数也返回 1。硬件若先返回无效命中，从完全相同的起点、方向和边界重走基线。非不透明候选沿用实际贴图覆盖与端点判断，保留分数覆盖的透过率。没有使用固定起点偏移、截短光线或强制 Alpha 为不透明。只改前侧探针的可见性函数，保留场景、探针、灯号与 PDF、近邻样本、主阴影和产生半影的最近遮挡距离。

Microsoft DirectX Raytracing Functional Spec 的 `ACCEPT_FIRST_HIT_AND_END_SEARCH` 与 Khronos《Ray Traversal》说明硬件可提交不透明候选、可见性查询不要求最近命中，以及 OMM 与不透明标志的关系。Tileink 独立实现了端点复核和回退。之前对**最近命中**恢复原生不透明标志时存在约 45% 接触重查。此轮查询的是二值或分数遮挡，单独统计回退，不能沿用该比例。 [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html) · [Khronos Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html) · [已有最近命中试验](#次级最近命中恢复原生不透明标志)

同一实验程序，Bistro Outside 原生 1080p 的窗口移动回放，RTX 4090／621.47、60 帧预热后计时 84 帧，相位 179。保留 DX12 Agility 620、原 DXC、NRD、DLAA、191,446 个 OMM 三角形和所有探针。额外重查数量在独立 60+24 帧读回记录为 RayQuery 调用，未计作新光路或附加独立阴影样本。

| 后端与顺序 | 前侧 GPU 均值（ms） | 整帧 GPU 均值（ms） | GPU FPS | GPU P95（ms） | 峰值显存（MiB） |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 9.516 → 10.952 | 23.798 → 25.207 | 42.02 → 39.67 | 25.299 → 26.276 | 5528.6 → 5538.2 |
| DX12 候选先跑 | 9.574 → 11.008 | 23.924 → 25.084 | 41.80 → 39.87 | 26.019 → 25.812 | 5519.4 → 5523.1 |
| Vulkan 基线先跑 | 8.922 → 10.126 | 22.587 → 23.808 | 44.27 → 42.00 | 23.322 → 24.622 | 6064.4 → 6079.2 |
| Vulkan 候选先跑 | 8.917 → 10.091 | 22.565 → 23.625 | 44.32 → 42.33 | 23.232 → 24.262 | 6064.4 → 6063.3 |

按端验证 144 次呈现、第 143 帧历史有效、前后探针数和光学任务计数一致。末帧全图 RGB8 平均绝对通道差 0.043–0.048，P99 为 1。回退在两个后端、两种顺序都出现，候选留在实验副本。原始数据及两轮拼图在 `artifact/render-graph/native-front-visibility-summary.json` 与 `artifact/render-graph/*-native-front-visibility-*-comparison.jpg`。

| 第 83 帧计数 | 可见性函数 | 原生确认实心阻挡 | 回退重走同一区间 | 无不透明提交 | 在着色器中确认遮挡 |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 2,896,776 | 1,899,208 | 765,571（26.4%） | 122,572 | 109,425 |
| Vulkan | 2,896,782 | 1,903,474 | 760,305（26.2%） | 123,293 | 109,710 |

候选每帧额外发起约 76 万次原区间重查，整帧实测更慢。现有数据不能把回退遍历、分支与寄存器的成本分别定量。当前回退保留精确出发面与灯面处理，同一次实验没有调整这些条件。后续试验按 [DX12 先筛、Vulkan 复核](../hybrid-restart-plan.md#验证与停止条件)。这批 Vulkan 结果在切换流程前已采完。

### 前侧探针首交拆为独立 RayGen

复用 `5f6dc3767` 上的分组前侧队列，按线程在队列中的原索引暂存首条光线的全精度方向、距离、实例、三角形和重心坐标。第一个 RayGen 只执行接收面读取、方向采样和已有最近命中查询。第二个 RayGen 读同一队列及首交结果，继续原有材质求值、选灯、可见性、联合反射、续追和级联写入。两个派发各自计时，合计后与原分组派发比较。候选不减少探针和光线；首交查询移到生产者，不是附加路径。队列尾部为整个派发容量增加每项 32 字节，1080p 增量为 63.28 MiB。两个阶段通过原有的缓冲区写入依赖排序。

Laine、Karras、Aila（2013）用 wavefront 队列分离遍历、着色与阴影，论文同时指出中间状态的读写开销。Pharr、Jakob、Humphreys（2023）在 PBRT 第四版给出最近命中和阴影的独立工作队列。本次独立实现并只移动前侧首交，沿用 Tileink 自己的采样与命中表示。Bavoil（NVIDIA，2025）报告减少光线调用处存活状态可以降低着色器局部存储成本，此处仅据此设立假设。项目全路径 #187、#199–201 的粗粒度交接已付出额外带宽，此次只交接单次最近命中，不携带整条路径状态。 [Laine、Karras、Aila](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [论文 §4.2](https://research.nvidia.com/sites/default/files/pubs/2013-07_Megakernels-Considered-Harmful/laine2013hpg_paper.pdf#page=4) · [PBRT](https://www.pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Tileink 全路径记录](bistro-rtxpt.md)

Bistro Outside 1920×1080 窗口，同一相位 179 的移动轨迹。RTX 4090／621.47，硬件求交、191,446 个 OMM 三角形、1 SPP、六个光学事件、NRD 与 DLAA。DX12 核对 Agility 620 和 DXC 1.8.2502.8，60 帧预热、84 帧采样，交换运行顺序。准备阶段两次触发 `DXIL user shader output missing`，原因是纯缓冲写入的首交派发继承了后续阶段的可写纹理与缓冲绑定。校验保持开启，改为按首交实际写入的缓冲声明绑定后复测。失败运行不计入下表。

| 后端与顺序 | 首交派发 ms | 前侧 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 1.056 | 9.523 → 8.935 | 23.837 → 23.515 | 41.95 → 42.53 | 25.914 → 25.274 | 5538.3 → 5586.8 |
| DX12 候选先跑 | 1.067 | 9.504 → 8.859 | 23.548 → 23.013 | 42.47 → 43.45 | 24.498 → 24.018 | 5528.7 → 5595.9 |
| Vulkan 基线先跑 | 0.949 | 8.903 → 8.301 | 22.718 → 21.894 | 44.02 → 45.67 | 24.325 → 22.753 | 6073.0 → 6252.0 |
| Vulkan 候选先跑 | 0.948 | 8.922 → 8.270 | 22.647 → 21.937 | 44.16 → 45.59 | 24.163 → 23.212 | 6064.4 → 6241.7 |

DX12 前侧两段合计节省 0.59–0.64 ms，整帧节省 0.32–0.54 ms。达到 DX12 性能筛选条件后，Vulkan 复用同一回放，前侧节省 0.60–0.65 ms，整帧节省 0.71–0.82 ms。单个后续着色派发两端缩短 1.55–1.71 ms，新增的首交派发占 0.95–1.07 ms。GPU 时间戳没有提供占用率或硬件缓存命中率，不能单独归因于其中一项。

同一后端对照的末帧前后探针任务与光学任务计数一致，144 次呈现完成且历史有效。检查整图与差异最大局部，未发现新增结构性伪影。末帧 RGB8 平均绝对通道差为 0.042–0.048，P99 为 1。比较只覆盖 Bistro 移动末帧，未做静止、其他场景或连续帧画质验收。报告峰值显存增加 DX12 48–67 MiB、Vulkan 177–179 MiB。首交记录明确占用 63.28 MiB 的容量，尚未归因 Vulkan 其余增量。

保留该候选和开关于隔离实验副本。进入默认配置前仍需核对 Vulkan 的显存来源，并完成静止、相邻材质和小显存配置验证。当前 42–46 GPU FPS 未达到 120 FPS 门槛。原始记录在 `artifact/render-graph/{dx12,vulkan}-front-window-split-probe-hit-*`，汇总在 `split-probe-hit-summary.json`，拼图在 `{dx12,vulkan}-split-probe-hit-*-comparison.jpg` 及各后端同名前缀的 `comparison.jpg`。

### 首交队列的显存归因与 20 字节布局

沿用前节的 Bistro Outside 1080p 移动配置和 `5f6dc3767` 分组 RayGen 实验基线。对原管线和 32 字节首交拆分各重跑一次 Vulkan，60 帧预热后采 24 帧。额外启用驱动显存事件，按唯一内存对象标识追踪，取渲染完成、截图读回前的活跃分配。两份记录都确认回调已启用、完成 84 次呈现，末帧前后探针数量为 1,963,788／88,826。此轮专用于区分实际资源的分配和设备预算报告，时间不作为性能对照。

| Vulkan 显存口径 | 原分组 | 32 字节拆分 | 增量 |
| --- | ---: | ---: | ---: |
| 显式前侧队列分配 | 7.91 MiB | 71.19 MiB | 63.28 MiB |
| 回调中全部活跃本地分配 | 5211.49 MiB | 5266.78 MiB | 55.28 MiB |
| 其中 `DEVICE_MEMORY` 类 | 5141.72 MiB | 5196.88 MiB | 55.16 MiB |
| 其中 `PIPELINE` 类 | 3.34 MiB | 3.34 MiB | <0.01 MiB |
| 每帧设备预算报告峰值 | 6072.48 MiB | 6241.67 MiB | 169.19 MiB |

显式前侧队列是已确认的主要新增分配。其他显式资源与池的小幅变化抵消了部分增量。设备预算报告与回调净差相差约 114 MiB，未找到可匹配的活跃分配，无法归给管线或着色器调用栈。原始记录在 `artifact/render-graph/vulkan-front-split-probe-hit-memory-{control,candidate}`，分类汇总为 `split-probe-hit-memory-summary.json`。

候选把固定容量从每像素 32 字节降到 20 字节，1080p 少 23.73 MiB。独立的连续距离数组记录拒绝、未命中和有效距离，只有有效命中写与读 16 字节交点数组，完整保留实例 ID、三角形 ID 与两个全精度重心坐标。后段持有原接收面和随机样本，用原公式重算方向。两个派发内的浮点生成代码可能不同，因此用同端末帧任务和图像对照验证。探针、首交与续追查询的设计数量及样本预算不变。

Laine、Karras、Aila（2013）的 wavefront 论文用于复核交接带宽成本。Pharr、Jakob、Humphreys（2023）的 PBRT 第四版 §15.2.3 用于连续字段布局设计，Tileink 独立实现距离与交点分区。Khronos Vulkan 工作组的 `VK_EXT_memory_budget` rev. 1 和 `VK_EXT_device_memory_report` rev. 2 用于区分估计的 heap usage 与按对象报告的分配。 [Laine 等](https://research.nvidia.com/sites/default/files/pubs/2013-07_Megakernels-Considered-Harmful/laine2013hpg_paper.pdf) · [PBRT §15.2.3](https://www.pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Implementation_Foundations#StructureofArraysLayout) · [Khronos heap usage](https://docs.vulkan.org/refpages/latest/refpages/source/VkPhysicalDeviceMemoryBudgetPropertiesEXT.html) · [Khronos 显存事件](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_device_memory_report.html)

32 字节与 20 字节都从同一二进制启动，比较 60 帧预热后 84 帧。DX12 核验实际 Agility 620 与主 DXC 1.8.2502.8。保留原生 1080p、运动相位 179、NRD、DLAA、OMM 和六个光学事件。表中前侧是两个派发的 GPU 时间之和。

| 后端与顺序 | 前侧 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 32 字节先跑 | 8.968 → 8.935 | 23.214 → 23.161 | 43.08 → 43.18 | 25.082 → 24.599 | 5593.5 → 5573.6 |
| DX12 20 字节先跑 | 8.875 → 8.961 | 22.936 → 23.157 | 43.60 → 43.18 | 24.042 → 24.311 | 5593.5 → 5557.7 |
| Vulkan 32 字节先跑 | 8.325 → 8.492 | 21.914 → 22.136 | 45.63 → 45.18 | 23.192 → 22.986 | 6253.7 → 6217.9 |
| Vulkan 20 字节先跑 | 8.278 → 8.353 | 22.072 → 22.087 | 45.31 → 45.28 | 23.680 → 23.759 | 6249.7 → 6225.4 |

DX12 两轮结果无一致速度变化，前侧差异绝对值小于 0.09 ms，整帧差异绝对值不超过 0.23 ms。按 DX12 持平的条件继续验证 Vulkan。Vulkan 前侧两轮均增加 0.075–0.167 ms，整帧增加 0.015–0.222 ms。20 字节版在两端每轮的报告峰值少约 20–36 MiB，队列容量实际减少 23.73 MiB。

同一后端移动末帧的前后探针与光学任务数相同。各组均完成 144 次呈现且末帧历史有效。四份整图及差异最大局部的对照未发现新增结构性伪影，RGB8 平均绝对通道差 0.042–0.046，P99 为 1。没有验证运行时方向重算逐位相同或静止场景的一般性。以速度为优先时继续把 32 字节版作为后续实验的对照，20 字节记录留作显存压力下的候选。两个版本均留在隔离副本。结果在 `artifact/render-graph/compact-probe-record-summary.json` 和同目录 `{dx12,vulkan}-compact-probe-record-comparison.jpg` 及反序对照图。当前仍远高于 120 FPS 对应的 8.33 ms 整帧预算。

### 首交拆分接入重建分支

正式前侧首交使用独立的 RayGen 缓冲区更新入口，绑定接收面、G-buffer、前侧队列和既有场景数据。首次求交和消费首交记录都按分组后的同一个队列索引访问原格式。Frame 在间接光阶段内按顺序记录首交、前侧着色、后侧接收面与级联合并。着色器不绑定虚设输出。两个前侧派发的写后读通过 Tileink 原生资源跟踪及同队列屏障同步。DX12 参考 Microsoft 的《Enhanced Barriers》，Vulkan 参考 Khronos 的《Synchronization Examples》，本次沿用 Tileink 已有同步原语。 [Microsoft DirectX](https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html) · [Khronos](https://github.com/KhronosGroup/Vulkan-Docs/wiki/Synchronization-Examples)

沿用 32 字节的全精度记录和既有 RayGen 分组条件。申请队列时验证设备存储缓冲上限，沿用本地路径状态按当前剩余预算八分之一给可选分配留余量的策略。在预算不可用、容量不够或扩展分配失败时继续使用原队列。分配条件随工作队列创建检查，稳态帧复用选择。未接入额外用户设置。光线方向和实际求交条件沿用同一份着色器函数。

在重建分支代码的独立窗口回放副本只给这项分配添加对照开关，两个模式从同一个二进制启动。Bistro Outside 原生 1080p，RTX 4090／621.47、移动相位 179、1 SPP、六个光学事件、191,446 个 OMM 三角形，保留 NRD 和 DLAA，关闭自适应探针。每轮 60 帧预热及 84 帧采样。DX12 验证实际加载 Agility 620，使用主 DXC 1.8.2502.8。生产路径读取驱动预算决定是否启用，不读取对照开关。

| 后端与顺序 | 前侧两段合计 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 9.570 → 8.901 | 24.052 → 23.094 | 41.58 → 43.30 | 25.745 → 24.437 | 5528.7 → 5594.9 |
| DX12 候选先跑 | 9.618 → 8.949 | 23.917 → 23.360 | 41.81 → 42.81 | 24.888 → 25.324 | 5530.2 → 5592.2 |

DX12 前侧收益两轮均为 0.67 ms。P95 随运行顺序一个下降、一个上升，不能确认双轮尾延迟改善。末帧相对对照的 RGB8 平均绝对通道差 0.046–0.049，P99 为 1，回放正常完成 144 次呈现。正式版验证范围另与隔离试验的末帧任务计数分开。

按用户要求结束本轮首交验证，跳过重建分支接入后的 Vulkan 窗口复测和补充快照。接入保留在未提交的工作树。队列边界、派发选择与前侧着色器的 DXIL／SPIR-V 编译检查在 release 通过。隔离版本的双端性能数据仍见上文，不能代替接入后的 Vulkan 回放。

### 光学续追绕开外部薄片的介质栈更新

前述单帧光学诊断中，薄片占主玻璃任务 99%，真实体积与介质内部仍需原路径。本试验只改光学续追派发。当当前交点不封闭且光线的介质栈为空时，边界的入射折射率取现行外部 IOR，出射取同一材质 IOR，操作为薄片。该操作原本通过 `ti_cross` 时既不读写栈也不可能失败，候选直接沿用此结果。其余界面照常计算。菲涅尔、采样、起点、法线、着色、穿透计数、概率补偿完全沿用。只改变对空栈情况的计算和控制流，未加缓冲、光路、可见性或阴影查询。

Bavoil（NVIDIA，2025）用于检查长 RayGen 中的分支与存活状态，不能据此推断本试验的速度。Pharr、Jakob、Humphreys（2023）的《Dielectric BSDF》用于区分薄界面与改变介质的界面。Bokšanský、Crassin、Akenine-Möller（2021）的《Refraction Ray Cones for Texture Level of Detail》用于确认光锥推进仍沿用原折射率和传播距离。Tileink 独立实现空栈分支。 [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [PBRT](https://www.pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) · [Bokšanský 等](https://research.nvidia.com/publication/2021-08_refraction-ray-cones-texture-level-detail)

快速筛选沿用上一节窗口 Bistro 轨迹 179，两组均启用首交拆分、原生 1080p、DXC 1.8.2502.8、OMM、NRD 和 DLAA。每端先跑对照、再跑候选，各 60 帧预热及 84 帧计时。DX12 实际启用 Agility 620。

| 后端 | 光学续追 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 4.115 → 4.134 | 23.433 → 23.415 | 42.67 → 42.71 | 24.936 → 25.360 | 5601.4 → 5594.7 |
| Vulkan | 3.583 → 3.618 | 21.959 → 22.020 | 45.54 → 45.41 | 22.721 → 22.873 | 6253.2 → 6251.4 |

DX12 光学阶段和整帧的均值差均小于 0.02 ms，按持平进入 Vulkan 短测。Vulkan 续追阶段增加约 0.035 ms。两端的光学续追均未提速，候选留在隔离副本。每次均完成 144 帧呈现。移动末帧 RGB8 平均绝对通道差两端都约 0.044，P99 均为 1。阶段计时不代表硬件的寄存器占用测量。原始回放、摘要和拼图在 `artifact/render-graph`，文件名含 `thin-interface-fast`。

### 漫射信号准备复用级联角点哈希

Bistro 的 NRD 漫射信号准备约 1.8–2.0 ms，区间合并另约 0.14 ms。准备阶段既查最低级级联的八角邻域，也按当前接收面在局部圆盘内读原始探针，再录制 RELAX。此前 b39 已把短签名连续读取并在匹配时核对完整键。本试验保持该寻址布局，只将八个角点共用的坐标轴哈希提到角点循环之前。每个坐标轴只会取基坐标或加一，因此最多计算六个轴哈希，而不是为每个有效角点各算三个。接收面法线和局部平面项仍按实际角点进入哈希。角点剔除、权重、完整键验证、支持度、NRD 输入和原始局部圆盘样点沿用原值。未改探针数、光路、查询或缓冲容量。仅在实验副本的漫射信号准备派发启用。

用 262,144 组 32 位坐标和各自八个角点测试原式与分解式，覆盖有符号边界与无符号环绕。2,097,152 个完整哈希逐位相同。该检查仅验证整数索引变换。另做一次 DX12 诊断，只略过局部圆盘内探针邻域混合，仍使用像素原始探针、级联插值和完整重建。用这组计时定位准备阶段的预算，随后单独做画面对照。

Freeman、Sannikov、Pitt-Francis（2026）的 Split Radiance Cascades v2 提供表面射线、稀疏探针和区间合并的背景。NVIDIA CUDA 团队的《CUDA C++ Best Practices Guide 13.5》用于比较线程内复用和使用共享存储的代价。Microsoft 的《WaveReadLaneAt》用于评估跨线程共享，并确认必须保护不活跃的来源；本试验独立实现线程内整数分解。早先研读的 Pharr、Jakob、Humphreys（2023）PBRT §8.6 与 Microsoft《Floating-point rules》用于确认保留现有 Hammersley 样点和取整的必要性，本次不改采样。 [Split RC v2](https://arxiv.org/abs/2607.20384v2) · [CUDA Guide](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/index.html#shared-memory) · [WaveReadLaneAt](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat) · [PBRT §8.6](https://www.pbr-book.org/4ed/Sampling_and_Reconstruction/Halton_Sampler) · [Microsoft 浮点规则](https://learn.microsoft.com/en-us/windows/win32/direct3d11/floating-point-rules)

沿用重建分支窗口 Bistro 的原生 1080p、移动相位 179、1 SPP、六个光学事件、NRD、DLAA 和 191,446 个 OMM 三角形。RTX 4090／621.47，DX12 实际加载 Agility 620，主 DXC 1.8.2502.8。每轮 60 帧预热再采 84 帧。DX12 调换候选顺序，按同一程序核对阶段和末帧。

| 后端与顺序 | 漫射准备 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 1.839 → 1.821 | 23.299 → 23.198 | 42.92 → 43.11 | 25.372 → 25.136 | 5593.7 → 5596.7 |
| DX12 候选先跑 | 1.874 → 2.036 | 23.129 → 23.601 | 43.24 → 42.37 | 24.565 → 25.287 | 5597.2 → 5593.4 |
| Vulkan 基线先跑 | 1.992 → 1.999 | 21.953 → 22.037 | 45.55 → 45.38 | 22.750 → 22.696 | 6246.0 → 6249.5 |

两轮 DX12 漫射准备变化方向相反，按未观测到一致速度变化做一次 Vulkan 短测。Vulkan 的受改阶段基本持平，候选仅留在实验副本。整图和最大差异局部未见新增结构性伪影，移动末帧 RGB8 平均绝对通道差 0.043–0.044，P99 为 1。

### NRD 前的局部探针混合开关

用户查看原生 1080p 对照后接受局部明暗差异，并要求在确实加快时保留关闭局部圆盘混合的路径。复用上节未改着色的基线，DX12 和 Vulkan 各跑一组关闭版本。受影响的阶段为合成漫射信号的 RELAX 输入。保留接收面的原探针、区间插值、原首交距离、接触遮蔽和完整 RELAX，无额外资源或查询。

| 后端 | 漫射准备 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 1.839 → 0.336 | 23.299 → 21.608 | 42.92 → 46.28 | 25.372 → 23.105 | 5593.7 → 5593.4 |
| Vulkan | 1.992 → 0.312 | 21.953 → 20.337 | 45.55 → 49.17 | 22.750 → 21.064 | 6246.0 → 6233.7 |

移动末帧 RGB8 平均绝对通道差为 DX12 3.65、Vulkan 3.64，P99 分别为 15 和 16。原生图放大后，DX12 右侧窗檐裁区的平均显示亮度从 103.7 到 93.5，拱门上沿与红灯附近裁区从 122.6 到 112.0，差别在缩小整图中不突出。这两组对照只衡量和原版的距离，不能判定物理误差。对照在 `artifact/render-graph/dx12-diffuse-pack-cost-local-ablation.png`，左为原混合，右为关闭，每组局部顺序相同。

重建分支在 `FilterSettings::local_probe_mix` 保留该选项，默认关闭。只有 RELAX 输入的这一段特化，非合成视图的追踪与 fallback 保留原样。开关使用既有设置历史键，切换时重新累积。记录用的环境变量和临时哈希变体只在实验副本。 [原局部支撑设计与 NRD 引导参考](../research-credits.md)

NVIDIA NRD 团队的 4.18.0 集成文档与 `NRDSettings.h` 用于核对 SDK 自带的预处理和 `hitT` 契约。RELAX 的 `diffusePrepassBlurRadius`、真实命中距离与 SDK 派发沿用原配置。可选的混合属于 Tileink 提交信号前的独立代码。 [NVIDIA NRD 4.18.0 集成文档](https://raw.githubusercontent.com/NVIDIA-RTX/NRD/v4.18.0/README.md) · [NRDSettings.h](https://raw.githubusercontent.com/NVIDIA-RTX/NRD/v4.18.0/Include/NRDSettings.h)

用 Release 图像测试在 DX12 和 Vulkan 重跑 `indirect_wall_leak` 和 `textured_mesh_light`，分别输出原混合与新默认。两端薄墙的光照边界和纹理面光下的暗线均可辨识。薄墙场景的 RGB8 平均绝对通道差约 1.28、P99 为 7，纹理面光约 0.56、P99 为 3。整图与固定 Cycles 参考并列检查，拼图在 `artifact/render-graph/{dx12,vulkan}-local-probe-mix-snapshots.png`。着色器特化单测覆盖两种开关状态的 DXIL 和 SPIR-V 编译，以及切换时的历史重置。格式检查和双后端 Release Clippy 均通过，Clippy 仍有分支已有的警告。

### 光学续追共用命中重建与材质的顶点读取

前侧探针已经能在材质求值时用同一组三角形顶点恢复精确交点和几何法线。当前光学续追先恢复几何，再读同一三角形的顶点来求材质。隔离候选将探针已有的延迟重建路径用于硬件光学续追。首段反射如果需要投影到当前屏幕，仍先恢复精确交点和法线。投影检查失败时，材质求值直接消费这个交点。其余命中在材质阶段一起恢复三角形数据和几何引导。两种路径都保留重心坐标、导数所需的顶点与现有自交判定。这个变体没有增加查询或缓冲，光学首段派发和软件 BVH 用原入口。

Pharr、Jakob、Humphreys（2023）的《Physically Based Rendering》第四版《Triangle Meshes》用于核对重心重建的精度和法线来源。Evgeny Makarov（NVIDIA，2023）的《Practical Tips for Optimizing Ray Tracing》与 Laine、Karras、Aila（2013）的《Megakernels Considered Harmful》用于核对复用顶点与增加状态对着色器的取舍。候选复用 Tileink 自己的求交和材质函数。 [PBRT](https://www.pbr-book.org/4ed/Shapes/Triangle_Meshes) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)

沿用 `5f6dc3767` 上的窗口帧图、前侧首交拆分和关闭局部探针混合的新默认。RTX 4090／621.47，Bistro Outside 原生 1080p，移动相位 179，1 SPP、六个光学事件、硬件求交、191,446 个 OMM 三角形、NRD 和 DLAA。每轮 60 帧预热及 84 帧采样，完成 144 次窗口呈现。DX12 实际加载 Agility 620。使用相同 DXC 1.8.2502.8 着色器工具链与窗口二进制，以实验开关选择同一光学阶段的命中重建入口。

| 后端与顺序 | 光学续追 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 4.005 → 3.925 | 21.690 → 21.644 | 46.10 → 46.20 | 23.531 → 23.246 | 5584.7 → 5596.6 |
| DX12 候选先跑 | 3.882 → 3.894 | 21.482 → 21.567 | 46.55 → 46.37 | 22.855 → 23.473 | 5585.3 → 5590.6 |
| Vulkan 基线先跑 | 3.512 → 3.481 | 20.160 → 19.988 | 49.60 → 50.03 | 20.731 → 20.515 | 6241.7 → 6250.5 |

DX12 光学续追从省 0.080 ms 到多 0.012 ms，按持平进入 Vulkan。同端末帧 RGB8 平均绝对通道差为 0.043，基线两轮之间为 0.044，P99 均为 1。检查整图和右侧爬藤窗的最大差异分块。

Vulkan 光学续追省 0.030 ms，同轮未改的前侧两段合计也少约 0.11 ms，整帧差无法归因给这次改动。末帧 RGB8 平均绝对通道差 0.042、P99 为 1，整图和窗边裁区未见结构变化。收益太小且 DX12 未复现，候选留在隔离回放。没有运行材质边界回归。原始结果和对照图在 `artifact/render-graph` 中，名称包含 `optics-hit-material`。

### RTXDI ReSTIR GI 替代 Split RC

对照保留 Split RC。候选从可见漫射接收面按余弦方向追踪，最多执行两段漫射续追并使用 Tileink 的灯光采样。NVIDIA RTXDI 3.2.0 将该样本与前帧中心及邻域储样池重采样，Tileink 对连接后的光路检查可见性并输出漫射信号。独立光学阶段承担镜面和透射。候选未启用原联合探针的玻璃与镜面导引，因此照明和光学成本都要随整帧对比。由本机头文件编译，未将 SDK 源码纳入 Tileink。两端对 32 字节结构化储样池进行了步长反射和时空读写验证。 [Ouyang 等，2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [NVIDIA RTXDI 3.2.0](https://github.com/NVIDIA-RTX/RTXDI/tree/v3.2.0) · [SDK GI Shader API](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/ShaderAPI-RestirGI.md)

首轮沿用 `5f6dc3767` 上的帧图基线、RTX 4090／621.47、1080p、1 SPP、六个光学事件、硬件求交、191,446 个 OMM 三角形、NRD 和 DLAA。两端候选先跑，移动相位 179，预热 60 帧、测量 84 帧、呈现 144 帧。DX12 实际加载 Agility 620 和 DXC 1.8.2502.8。

| 后端 | 间接光 GPU 均值 ms | 整帧 GPU 均值 ms | GPU FPS | P95 ms | 峰值显存 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 10.015 → 4.798 | 21.530 → 17.427 | 46.45 → 57.38 | 22.441 → 19.063 | 5581.2 → 5696.8 |
| Vulkan | 9.078 → 4.179 | 20.112 → 16.198 | 49.72 → 61.74 | 20.585 → 16.704 | 6249.8 → 6068.0 |

DX12 的光学追踪与续追由 4.300 增至 6.054 ms，Vulkan 由 3.904 增至 5.534 ms。主要变化来自移除级联追踪，再加上原联合光路改由光学阶段执行。整图肉眼可辨的差异在拱廊、檐下和左侧窗户反射。一次移动末帧无法判定运动稳定性，论文的参考误差也不可用于比较这两张图。窗口原始回放和原图位于 `artifact/render-graph`，文件名含 `official-restir-gi`。

构建诊断首先解决外部头文件识别和 HLSL 标识符冲突。首轮测量之后的移动平面测试发现，当前可见性拒绝原世界坐标后仍会损失当帧间接光。仅要求射线在短区间内命中旧位置的变体在连续静止帧也未通过。下一版由提交后的场景几何版本和光源状态判定历史可用性，再检查当前阴影线段，端点不参与阻挡。动态光路及静止重采样测试单独记录。 [PBRT，Managing Rounding Error](https://www.pbr-book.org/4ed/Shapes/Managing_Rounding_Error)

### DX12 和 Vulkan 的间接光方案窗口比较

同一相机轨迹和画质设置。RTXDI 候选采用上节更新后的历史与遮挡检查。ORCA + SHaRC 复用 Tileink 的双区缓冲和历史合并。每帧选 6.25% 的种子，在首个漫射间接命中存储后缀。种子及查表未命中后的漫射路径允许在第二段查询 SHaRC，跨帧保存其漫反射估计。完整种子像素复用原结果。两种方法均由现有一次 RELAX 和独立光学路径消费。两端在同一回放程序依次跑 Split RC、ReSTIR GI、ORCA + SHaRC。本轮 ORCA 先凭 DX12 的整帧收益进入 Vulkan。 [Jon Greenberg（SIGGRAPH 2026）](https://advances.realtimerendering.com/s2026/index.html) · [NVIDIA SHaRC 集成指南](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)

| 后端 | 方案 | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 间接光 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | Split RC | 21.836 | 45.80 | 23.483 | 5597.4 | 10.131 |
| DX12 | ReSTIR GI | 17.477 | 57.22 | 19.373 | 5697.6 | 4.815 |
| DX12 | ORCA + SHaRC | 16.396 | 60.99 | 17.751 | 5639.4 | 3.627 |
| Vulkan | Split RC | 20.150 | 49.63 | 20.618 | 6241.7 | 9.056 |
| Vulkan | ReSTIR GI | 16.145 | 61.94 | 16.640 | 6067.8 | 4.132 |
| Vulkan | ORCA + SHaRC | 16.574 | 60.34 | 17.200 | 6011.5 | 4.462 |

组合档的 DX12 分项为清表 0.027、种子 0.431、SHaRC 合并 0.100、ORCA 重建 3.069 ms。Vulkan 对应 0.025、0.505、0.087、3.845 ms。阶段计时未单独计数最短命中与灯光可见性查询，也不能说明重建阶段的后端差别来自哪条硬件指令。DX12 组合档画面整体更暗，石墙、地面和车旁阴影可见差别。ReSTIR GI 仍有拱廊与玻璃后照明差别。这些方案保持可选，Split RC 为默认。交互对照与原图在 `artifact/render-graph/hybrid-indirect.html`。

两项对照用于检查可见差异。DX12 和 Vulkan 的 ORCA + SHaRC 与 Split RC 均通过 47×31 漫射折返场景的硬件和软件光能、移动及删除接收面检查。ReSTIR GI 移动平面的检查已经恢复，静止后开始复用的硬件帧在 DX12 测到 0.949、Vulkan 测到 0.944 的线性蓝通道均值，均低于原断言 0.97。该检查保持未通过。RGB 比例对 ReSTIR GI 使用由官方 LogLuv 量化推导的容差，光能标准原值保留。 [NVIDIA RTXDI LogLuv](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/b67f61cd0bfa6792acbf5429bb29a68ee5cdd808/Include/Rtxdi/Utils/Color.hlsli)

### NVIDIA RTXGI NRC 的混合漫射接口

NRC 使用与全路径分支相同的可选 Tileink 桥及 NVIDIA RTXGI 2.9 的 NRC 0.16.0 运行库。Tileink 追踪方向、提交材质与间接命中和测得后缀，官方 SDK 执行训练和预测。微分覆盖、镜面、折射和降噪继续走既有混合阶段。首 16 个成功提交的训练帧仅用完整路径显示，之后允许在首个可用间接漫射命中处停止追踪。输出与实际首个间接命中距离一起传入现有 RELAX。 [Müller 等，2021](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [NVIDIA NRC 接口](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md) · [本机版本和构建方式](../nrc.md)

首次 Windows 回放给 `LoadLibraryExW` 使用斜杠拼出的绝对路径，实际回退到级联，21.650 ms 只算回退结果。用 Windows 原生路径验证桥 ABI 为 1 并成功建立 NRC 会话。随后修正两个集成问题。录制器允许 NRC 之后执行 NRD 和一次末端重建，同时继续拒绝同会话重复录制。NRC 的输出整理着色器也去除了对未绑定 G-buffer 的紧凑存储特化。原始错误日志和回退回放与正式结果分开保存。

Vulkan 首次回放报告 NRC 设备初始化错误并回退。直接调用本机 SDK 的 `GetVulkanInstanceExtensions` 确认它要求 `VK_KHR_get_physical_device_properties2`，窗口创建实例时缺少该扩展。按 SDK 契约补齐后，重复同一窗口轨迹并确认 `nrc: true`。两端各完成 144 帧呈现，预热 60 帧、计时 84 帧。官方采样所需实例扩展与设备扩展的作用域分别核对。 [NVIDIA NRC 配置](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md#step-22-vulkan-only---features-and-extensions) · [Khronos Vulkan 扩展](https://github.khronos.org/Vulkan-Site/guide/latest/enabling_extensions.html)

| 后端 | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB | 间接光 ms | SDK 训练与查询 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 15.483 | 64.59 | 16.864 | 5855.5 | 2.871 | 1.003 |
| Vulkan | 15.527 | 64.40 | 16.113 | 6412.1 | 3.431 | 0.989 |

原始整帧均值含 GPU 上的训练和预测派发，窗口回放串行帧时另为 DX12 17.689 ms、Vulkan 17.182 ms。相对 Split RC 峰值显存分别增加 258.1 和 170.4 MiB。末帧同曝光下店内和路面暗部偏暗。以 8 位显示 RGB 的 Rec.709 权重计算，整帧平均从 90.02 降至 DX12 85.73、Vulkan 85.79。这里描述显示强度变化。可选缓存均保留为预览，120 FPS 验收尚未达到。未测室内切换或 Lumenfold。

Release 检查覆盖帧图裁剪、NRC 合成着色器的 DXIL/SPIR-V 编译、双区缓存合并和旧级联光能。四档原生 1080p 窗口末帧及阶段数据在 `artifact/render-graph/hybrid-indirect.html` 和 `hybrid-indirect-summary.json`。专有 SDK DLL 保存在本机既有路径。

### 移动地板亮斑与替代间接光的着色开销

在 `5f6dc3767` 上的三种间接光预览中检查 Bistro Outside。RTX 4090、驱动 621.47，原生 1920 × 1080，硬件求交、191,446 个 OMM 三角形，六个光学事件，NRD 与 DLAA。相机横移并改变深度，起始相位 179。DX12 加载 Agility 620。Split RC 只沿用既有对照。

每种方案抓取相位 25–72 的 48 张图。按相同帧的方案间差异、局部颜色与帧差过滤后，最明显的是 ReSTIR GI 的橙色路面亮斑。以第一次捕获帧为第 0 帧，选中第 22–37 帧的局部分析。ReSTIR GI 在第 22–25 帧反复选中相同的世界端点 `[-13.319, -27.014, 10.317]`。第 23 帧旧记录辐射度的 RGB 约为 `[2.774, 0.393, 0.003]`，最终逆概率权重约 219.74，接收面原始 GI 为 `[133.035, 18.842, 0.131]`。第 25 帧在 160 × 128 的裁图中有 56 个像素选择了距该端点不足 0.001 的同一位置。显著的显示亮斑持续到该储样停止传播之后。对应位置的原始镜面、镜面 REBLUR 和独立直射未出现同样的峰，漫反射 RELAX 输出及 DLAA 前的线性合成已有亮斑。同一轨迹的 ORCA + SHaRC 和 NRC 没有出现同样的橙斑。

当前抽样未命中场景或落在几何法线下时，Tileink 传给 RTXDI 的空记录把该次尝试写成了 `M=0`。RTXDI 的归一化使用当前记录的 `M`。零贡献样本应参与分母。候选保留实际余弦提议的 PDF，并传入辐射度为零的记录。正常的命中方向、二次遮挡和时空再采样规则照旧。这样会改变原有偏高的局部间接光。对第 22–37 帧的同一地板裁区，线性 RGB 中最高的红减绿由原始 GI 的 114.19 降到 0.71，漫反射 RELAX 输出由 0.489 降到 0.020。仅用当帧新候选的诊断峰值分别为 3.10 与 0.019。由此可以区分进储样池前的高方差样本、错误归一化及后续的历史残留。读回帧不计性能。原始读回和对照在 `artifact/render-graph/{dx12,vulkan}-floor-details-*`，DX12 的逐帧拼图为 `floor-restir-reuse-comparison.png`。

单独验证了三种漫反射 GI 内的次级直接光着色能否省掉未使用的 GGX 响应。对参与球面灯重采样权重的高光保持原计算。正权重漫反射、几何、概率与可见性沿用原代码。表内基线和候选分别有 60 帧预热和 84 帧 GPU 阶段采样。末帧平均绝对 RGB8 通道差分别为 0.025、0.025、0.155，P99 均为 1。保留真实画质和跨后端判定需要超过这轮 DX12 的小差异。

| DX12 | 间接光相关阶段均值 ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| ReSTIR GI | 4.780 → 4.765 | 17.470 → 17.438 | 57.24 → 57.35 | 19.401 → 18.836 | 5696 → 5700 |
| ORCA + SHaRC | 种子 0.439 → 0.424，重建 3.027 → 2.988 | 16.201 → 16.069 | 61.72 → 62.23 | 16.934 → 16.793 | 5642 → 5637 |
| NVIDIA NRC | 追踪 1.862 → 1.834 | 15.419 → 15.398 | 64.86 → 64.94 | 16.301 → 16.396 | 5849 → 5846 |

证据依据见[研究来源与致谢](../research-credits.md)。原始着色试验在 `artifact/render-graph/dx12-floor-light-*`。体积及透射仍由各自阶段计算。

Vulkan 同一裁区与帧范围中，原始 GI 红减绿的峰值从 105.19 降到 31.35，RELAX 输出由 0.368 降到 0.084。两端的响应程度不同，Vulkan 在早期帧仍保留小范围亮峰。不能把 DX12 的消除结论外推到 Vulkan 或其他镜面亮点。

用回放资产的坐标变换和三角形重心坐标查回该世界端点，并匹配到场景对象 ID 5798 的第 75 个三角形。该面是有贴图的非金属漫射接收面，无自发光。探查确认的是路面到该接收面的间接段。两段反弹中的具体灯样本和方差还未逐一标注。

把 ReSTIR GI 的路径候选追踪与储样池重采样分为两次派发。SDK 的同一双区储样池先把候选写入当前区，排序后每个像素只访问自己的当前记录和上帧记录。此前的单次派发为对照。两者都纳入零贡献的当帧候选。首次分拆编译后，DXIL 反射报位置历史写入被消除。将该位置写入前一派发后两阶段均能运行。

| DX12 | 候选和重采样 GPU ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 单次派发 | 4.748 | 17.382 | 57.53 | 18.990 | 5697.1 |
| 两次派发 | 3.120 + 0.797 | 16.486 | 60.66 | 17.339 | 5697.5 |

Vulkan 的单次派发为 18.985 ms、52.67 FPS、P95 19.753 ms、峰值 6066.7 MiB，ReSTIR GI 阶段 6.858 ms。两次派发为 17.876 ms、55.94 FPS、P95 18.690 ms、峰值 6070.2 MiB，候选 4.896 ms、重采样 0.797 ms。两后端都在同一已修正估计量下比较。之前漏计零样本的 Vulkan 基线来自早一轮，GPU 均值 16.145 ms。

两次派发直接使用 SDK 打包格式，因此当帧候选也有 LogLuv 和法线压缩。DX12 和 Vulkan 末帧的 RGB8 平均绝对通道差分别为 0.158 和 0.164，P99 均为 1。截图在 `artifact/render-graph/restir-split-{dx12,vulkan}-compare.png`。地板修复与派发调整分别保留数据，便于判断归因。Tileink 在 ReSTIR GI 启用重用时使用两次派发。用户将历史设为零时使用单次派发。

新增 `sparse_diffuse_bounce_motion` 作为开阔地面对小面积彩色反弹的快照，生成一次 Blender 5.3.1 Cycles 8192 SPP OIDN 固定参考。零样本修复后，DX12 与 Vulkan 的该场景、`room` 和 `bounce` 均完成 1080p 出图。新场景右侧地板仍可见弱斑。旧静止能量测试对两端硬件分别仍测得 0.94941396 和 0.94353765，阈值为 0.97，数值与这轮之前相同，测试保留未通过。

使用两次派发后重新生成三个场景的双后端 PNG。相对单次派发，平均 RGB8 通道差不超过 0.023，最大值为 4。旧静止能量测试得到 0.9490718 和 0.94319665，仍低于原标准。参见 `artifact/render-graph/floor-split-energy-{dx12,vulkan}.log`。

对 ORCA + SHaRC 与 NRC 单独试了在材质求值时共用同一次三角形顶点读取，将命中位置和几何法线的重建延迟到同一阶段。未改变光线、推荐 PDF 或缓存条件。DX12 的 ORCA 重建从 2.979 降为 2.812 ms，整帧从 16.145 降为 16.099 ms，P95 从 17.044 到 17.101 ms。NRC 追踪从 1.855 降为 1.727 ms，整帧从 15.424 降为 15.346 ms，P95 从 16.365 到 16.111 ms。两组末帧 RGB8 P99 差均为 1。

Vulkan 的 ORCA 重建从 4.139 降为 3.657 ms，整帧从 16.815 降为 16.532 ms，P95 从 17.401 降为 17.262 ms，峰值显存从 6005.9 降为 5997.9 MiB。NRC 追踪从 2.453 降为 2.292 ms，整帧从 15.547 降为 15.356 ms，P95 从 16.173 降为 15.841 ms，峰值显存从 6415.9 到 6421.5 MiB。ORCA 的局部最大差异位于机器人蓝光旁，画面在两端都收窄了那一点蓝绿亮色。该点与整图一起检查。已在这两种模式的硬件着色器中复用三角形顶点求值。还未达到 120 FPS。

另在 NRC 对照中仅诊断性略去 `hy_extend` 续追的光照。DX12 光学续追由 4.314 降为 3.142 ms，整帧由 15.424 降为 13.830 ms。末帧 RGB8 平均绝对通道差为 1.10，P99 为 23，确实损失了次级光路。这项对照定位了约 1.17 ms 的光学额外续追工作，留在实验程序中。

Bistro 前轮对照使用相同的三个相机姿态与曝光。全路径使用实际 RayGen 与 RR，混合使用 ReSTIR GI、两路 NRD 和 DLAA。全路径也出现前挡泥板和轮毂的彩色反光。混合的光斑边缘较宽，细节有差异。此处未用渲染外观判断哪一版的反光范围正确。逐帧裁图为 `artifact/render-graph/wheel-hybrid-path.png`。

另一处路缘粉斑出现在相位 82–87。固定曝光下，在 DX12 的六个连续姿态里，裁区的显示 `min(R,B)-G` 峰值为混合光追 107–110、全路径 15–26，RGB 为 8 位。这处亮点在三种 GI 的 DX12 末帧以及 ReSTIR GI 的 Vulkan 末帧出现。对相位 84，以像素 (1616,900) 为中心的 4 × 4 原始 GI RGB 均值约 `[0.014, 0.007, 0.005]`，合入直射后的漫反射输入约 `[1.176, 0.010, 1.127]`，原始镜面反射均值各通道低于 0.001。峰值像素 (1615,900) 的直射储样池键为 92863，灯面采样距接收面约 2.525，能见度 1，归一化权重约 86821.17。该像素色值仅在一个读回帧出现如此强的输入，重复六帧的输出含时域累积。逐帧对照为 `artifact/render-graph/curb-pink-hybrid-path.png`。

按当前接收点重算空间样本评分，以及同时重算空间与时间样本评分的候选均未移除粉点。同轮 DX12 整帧基线 17.341 ms，仅改空间 17.476 ms，同时改空间与时间 17.869 ms。裁区六帧的显示峰值最高分别为 110、115 和 107，原始漫反射输入对应色差峰值分别为 4.617、7.171 和 5.313。候选保留光源位置、最终可见性和采样次数。没有保留这些变体，也未扩展到 Vulkan。对照存于 `artifact/render-graph/curb-direct-targets.png`。这个结果把排查重点指向直接光的初始光源提议及其方差。

Vulkan 固定 16 帧和相同两次派发的对照里，保留零样本历史记录的裁区红减绿原始 GI 峰值为 1.872，RELAX 为 0.01965。只在发布历史时丢弃没有端点的零辐射记录，峰值升至 3.077 和 0.02136。两组均为预热 60 帧、测量 46 帧，整帧 18.087 和 17.702 ms。由于亮点未改善，未并入这个试验。修复后的分派方案已比之前融合版的 Vulkan 原始峰值 31.35 更低。记录在 `artifact/render-graph/vulkan-restir-{split-floor,live-history}`。

局部与全局混合初始提议替换一项候选后，同批 DX12 裁区的显示色差峰值仍为 110，峰值原始漫反射输入仍为 4.617，整帧 17.341 → 17.328 ms。初始候选、实际灯光概率和最终可见性在同一个运行里检查。该结果未达到画质要求，没有采用，也未做 Vulkan 性能复测。

直接光端点读回把 key 92863 对应到 Bistro 资产对象 ID 6290 的第 1577 个三角形。近场距离 2.525，带发光贴图 344。原有网格灯功率估计在四个重心点读取此纹理，四个位置均为黑色。将 BC7 首级解码至线性 RGB，通过 131,072 个均匀面积低差异样本独立估计，三角形平均纹理亮度约 0.02274，样本最高亮度约 0.7249。这个复核只测发光纹理和三角形 UV，不包含几何投影和实际可见性。现有光源表因而把它排到最低概率附近，最终真值着色命中发亮贴图时乘上很大的储样池权重。见 `artifact/render-graph/dx12-curb-mesh-endpoint`。

尝试在既有四点估计中传入各子三角形的 UV 导数，让贴图过滤器按覆盖范围选择 mip。改动只在灯表构建时运行。DX12 预热 60 帧、衡量 71 帧、另读回 25 帧。原始峰值 5.658 和显示峰值 104 都未下降，整帧 17.326 → 17.338 ms，P95 17.946 → 18.063 ms。保留原始与带导数回放。只传导数未解决这一材质，对应 `artifact/render-graph/dx12-mesh-power-{point,filtered}`。

四点均为黑时，改用 64 点 Hammersley 面积积分估计贴图发光功率。Tileink 自行实现，此积分只在创建或更新光源表时执行。选样仍按同一光源表的实际概率校正，原发光贴图、最终可见性和每帧射线预算不变。DX12 和 Vulkan 都直接读回原灯表的功率缩放为 0，候选同为 0.028833566。相机与前述一致，匹配的 25 帧读回结果如下。列中粉色峰值为裁区的 `min(R,B)-G`。这些数字仅对应选中区域与一段移动。

| 后端 | 原始漫反射峰值 | 显示峰值 RGB8 | 整帧均值 ms | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 5.658 → 1.030 | 104 → 16 | 17.326 → 17.305 | 17.946 → 18.143 | 5688.1 → 5695.2 |
| Vulkan | 5.642 → 2.091 | 104 → 18 | 16.401 → 16.206 | 17.395 → 16.702 | 6066.4 → 6066.0 |

DX12 和 Vulkan 的新灯表都提高了该灯的选择概率，降低了明亮样本的逆概率权重。光源表重建时间没有独立计时。64 点是有限分辨率估计，极窄的贴图结构仍可能未被选到。由于该问题出在共享直接光，候选应用于混合光追各 GI 模式的灯表生成。级联求解与全路径选灯沿用原流程。固定场景与画面在 `tests/transport_quality/sparse_textured_mesh_light_motion`，裁图与逐帧结果在 `artifact/render-graph/curb-mesh-power-*.png` 和 `{dx12,vulkan}-mesh-power-{point,quadrature}`。

正式代码以 Release 在 DX12 和 Vulkan 各运行 `sparse_textured_mesh_light_motion`、`textured_mesh_light`、`sparse_diffuse_bounce_motion`，均通过出图。新场景一次性烘焙 Blender 5.3.1 Cycles 8192 SPP OIDN 参考。检查三组 1080p 图。新增场景的平均绝对 RGB8 通道差为 DX12 0.1791、Vulkan 0.1801，P99 均为 2。旧双色网格灯场景的暗线和照明细节仍有参考差异，漫反射移动场景仍有低亮度色斑。未为这些差异改变测试的出图契约。对照 `artifact/render-graph/sparse-mesh-snapshots-compare.png` 从左到右为 DX12、Vulkan、Cycles。两端 Release Clippy 已通过，保留既有警告。

补做前轮光学分层。六个相同相机姿态与曝光的前轮裁区里，取逐像素六帧中位值，8 位显示色差 `min(R,G)-B` 大于 10 的像素数为混合 162、全路径 17，最大分别 30 和 29.5。混合的浅黄区域明显更宽。挡泥板的高光在 REBLUR 输入已经有像素亮点，输出更连续、轮毂细节有损失。分层裁图 `wheel-signal-layers.png` 从左到右为 REBLUR 输入、输出、混合成片和全路径成片。前两栏是反调制后的信号经同一可视化增益显示，不能直接与后两栏比较亮度。两种成片的采样与重建不同，目前只能确认现象和对应高光通道，未对 REBLUR 单独归因。NVIDIA NRD 4.18.0 对反射引导的建议是使用实际镜面波瓣的首跳命中距离，排除相机到主表面的距离。该约定用于区分反射输入和重建，当前分层读回没有测到引导有误。 [NVIDIA NRD 4.18.0](https://raw.githubusercontent.com/NVIDIA-RTX/NRD/v4.18.0/README.md)

ORCA + SHaRC 和官方 NRC 各在 DX12、Vulkan 运行同一 Release 快照测试，选择 `sparse_diffuse_bounce_motion` 与 `textured_mesh_light`，四次均生成 1080p 输出。测试同时检查实际运行模式。PNG 对比、Release 测试及 Clippy 日志在 `artifact/render-graph/cache-hit-snapshots.png` 与 `floor-cache-*.log`。保留未通过的既有 ReSTIR GI 光能检查。

### 像素 GI 模式下的光学选灯工作

用当前工作树基于 `5f6dc3767` 的光学链路，在官方 NRC 模式下测三种等价工作削减。实验副本显式启用已经采用的缓存命中材质复用和贴图灯积分。RTX 4090／621.47，Bistro Outside 窗口原生 1080p，移动相位 179，1 SPP，六个光学事件、191,446 个 OMM 三角形、NRD 与 DLAA。DX12 加载 Agility 620，工具链指定普通 DXC 1.8.2502.8。这段轨迹没有主方向灯。每组 60 帧预热后计时 84 帧，另读取三张同姿态 PNG。原始结果保存在 `artifact/render-graph/{dx12,vulkan}-optical-light-*`，图像读回不进入计时。

对照中光学首段为 1.590 ms，续追 4.300 ms，NRC 追踪及 SDK 更新和查询为 1.735、1.025 ms，直接光 1.694 ms，完整 GPU 帧 15.260 ms。即使假设两个光学追踪阶段成本为零，简单相减仍约 9.370 ms。这个预算差用于核对量级，实际删阶段会改变下游输入与执行成本。8.333 ms 门槛还要求解决光学以外的工作。

分两级查局部灯的整数 CDF。先在范围的覆盖页中找到页，再查页内前缀，沿用同一票号、原边界和实际概率。CPU 比对 127,958 次查询，覆盖部分尾页、零票项和多页子区间，灯号一致。DX12 基线先跑时整帧 15.260 → 15.347 ms，P95 15.955 → 16.133 ms，显存 5851.0 → 5853.0 MiB，续追 4.300 → 4.359 ms。调换顺序后整帧 15.362 → 15.451 ms，P95 16.561 → 16.418 ms，显存 5860.7 → 5844.7 MiB，续追 4.403 → 4.375 ms。两轮整帧均增加约 0.09 ms。三帧 RGB8 平均通道差 0.146–0.203，P99 均为 1。未见前轮结构变化。该候选未进入渲染器，按 DX12 筛选规则未运行 Vulkan。

延迟读取发光贴图的候选只改三角形发光体的面积抽样后备路径。原代码求覆盖率与贴图后才计算投影密度，目标在无效的密度上仍付贴图读取。候选先按原算式确认非零有限的密度，再求发光。对有效样本沿用同一位置、密度、贴图、遮挡预算和灯表。主要假设是对无效连接省掉材质成本，实际是否增加寄存器或分支成本由短测判断。

| 延迟读发光贴图 | 首段 GPU ms | 续追 GPU ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先跑 | 1.609 → 1.577 | 4.348 → 4.368 | 15.320 → 15.319 | 65.28 → 65.28 | 16.217 → 16.541 | 5855.3 → 5855.3 |
| DX12 候选先跑 | 1.587 → 1.581 | 4.363 → 4.377 | 15.356 → 15.362 | 65.12 → 65.10 | 16.272 → 16.934 | 5859.4 → 5855.2 |
| Vulkan 基线先跑 | 1.491 → 1.492 | 3.996 → 3.936 | 15.282 → 15.191 | 65.43 → 65.83 | 15.940 → 15.740 | 6422.9 → 6417.4 |
| Vulkan 候选先跑 | 1.492 → 1.491 | 4.086 → 4.030 | 15.458 → 15.390 | 64.69 → 64.98 | 16.030 → 15.973 | 6423.7 → 6420.2 |

两次 Vulkan 各省下约 0.06 ms 续追，DX12 两轮 P95 分别增加 0.324 与 0.662 ms。DX12 初轮四个最慢候选帧的光学阶段合计相对各自基线帧多 2.02–2.30 ms。对应三帧的 RGB8 平均通道差小于 0.2，P99 为 1。候选一度接入正式着色器，再因 DX12 尾部回退撤销，仅保留隔离版本。没有跑正式回归图。

局部范围位掩码候选在现有光源表末尾追加 9 个四元组。以最宽轴分成 32 段，保守记录每段可能覆盖的局部灯组，实际着色依旧计算原球域权重。位序保持原组序，因此正权重组的随机数位置保持。CPU 在不同尺寸、坐标偏移和半径边界核对 6,674,612 个点与灯组配对，未出现丢失的正权重组。该试验只给光学局部选灯加粗筛，独立直接光、级联和全路径照旧。

| 局部范围位掩码 | 首段 GPU ms | 续追 GPU ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 1.587 → 1.619 | 4.343 → 4.259 | 15.331 → 15.282 | 65.23 → 65.44 | 16.049 → 15.913 | 5845.7 → 5856.1 |
| Vulkan | 1.492 → 1.504 | 4.068 → 3.960 | 15.360 → 15.326 | 65.10 → 65.25 | 15.726 → 15.827 | 6408.0 → 6424.1 |

末端三帧 RGB8 平均通道差为 0.123–0.139，P99 为 1。续追阶段获得 0.08–0.11 ms，最终平均帧时收益低于 0.05 ms，Vulkan 的 P95 略高。这一规模的收益暂不承担额外索引和更新的维护成本。首次 Vulkan 启动时构建尚未产出窗口程序，未进行 GPU 测量，完成构建后才取得表中结果。

### ReSTIR GI 静止光能拆分

沿用原有 47 × 31 的两平面测试，记录反射面位置稳定后的第一帧重用（帧号 3，从 0 编号）。保留已修正的零贡献候选和 SDK 两次派发。使用 NVIDIA RTXDI 3.2.0 的基本重采样选项，分别禁用历史、只启用时间重用、同时启用一个空间邻居。DX12 Agility 620，诊断读回直接使用线性信号，未计时。通过的诊断命令只报告统计，原正式测试断言未改。 [NVIDIA RTXDI GI Shader API](https://raw.githubusercontent.com/NVIDIA-RTX/RTXDI/v3.2.0/Doc/ShaderAPI-RestirGI.md) · [Ouyang 等，2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [Lin 等，2022](https://research.nvidia.com/labs/rtr/publication/lin2022generalized/)

| 设置 | 软件均值／零值像素 | 硬件均值／零值像素 |
| --- | ---: | ---: |
| 当帧样本 | 0.99893／0 | 0.99893／0 |
| 只重用时间邻居 | 0.99893／0 | 0.94889／73 |
| 时间重用及一个空间邻居 | 0.99893／0 | 0.94907／76 |

硬件时间重用造成少量像素变为零，未被清零的区域峰值仍约 0.999。说明空间邻居不是出现失光的前提。原始日志在 `artifact/render-graph/restir-energy-spatial-temporal-dx12.log`，正式光能检查保持未通过。

在只用时间邻居时，沿同一个可见性查询记录命中来源。硬件第 3、4 号帧的 73、87 次阻挡全部命中目的反射平面。出发面为零次，软件路径也为零次。第 3 号帧中，返回的阻挡距离相对理论连接长度的差为约 1.90 × 10⁻⁶ 至 2.31 × 10⁻⁵。此场景只有出发面和目的面，因此能够把这批零值确认为末端自交。正式测试仍原样失败。诊断日志见 `artifact/render-graph/restir-visibility-provenance-dx12.log`。

Dirk Gerrit van Antwerpen（NVIDIA，2023）与 Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）说明连接射线应考虑端点重建和变换误差，误差不只取决于世界位置和距离。参阅第三版的误差包围盒作为背景。后续候选需要使用目的三角形误差界，单独验证近端真实遮挡仍能挡住，且保持 SDK 中用于位置和 Jacobian 的语义。此步只定位了根因。 [NVIDIA DXR 自交](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/) · [PBRT 第四版](https://pbr-book.org/4ed/Shapes/Managing_Rounding_Error) · [PBRT 第三版](https://pbr-book.org/3ed-2018/Shapes/Managing_Rounding_Error)

#### 终点自交修复

尝试过按世界坐标、连接距离和入射角缩短可见性线段。DX12 仍有漏检的末端自交，且范围扩大后会漏掉距离反射面很近的遮挡。候选改为在 RTXDI 3.2 储样池既有的应用字段和未使用字里记录第一跳命中的实例与三角形，保持 32 字节布局、同一候选和归一化。Tileink 在 SDK 读取与决定样本的入口记下获选地址，之后只验证该样本的可见性。查询保留实际连接长度，复用已有端点自交规则。索引超过 24 位可编码范围时仍保留当帧贡献，不发布其正贡献到历史。第一次 HLSL 编译将未使用字误用作整数，后改为位重解释。此处独立实现 Tileink 端的几何标识和查询，RTXDI 算法继续调用原 SDK。 [NVIDIA RTXDI GI Shader API](https://raw.githubusercontent.com/NVIDIA-RTX/RTXDI/v3.2.0/Doc/ShaderAPI-RestirGI.md)

DX12 的 47 × 31 诊断中，只重用时间样本时，蓝通道线性均值从 0.94889 回到 0.99893，清零像素从 73 降到 0。加一个空间邻居时，第 3、4 帧均值为 1.00017、0.99776，均无清零像素。针对 1457 条固定连接，加在目的地之前 50 μm、同实例不同三角形的遮挡全部命中，挪到目的地之后 50 μm 时均可见。硬件和软件求交一致。这一实验专查连接路径，真实遮挡的判定未按场景或材质添加例外。原始日志见实验目录 `restir-visibility-pointer-dx12.log`、`restir-visibility-close-blockers-dx12.log`。

第一次 Bistro 短测将关闭变量赋值为 `0`，但该实验开关只检查变量是否存在。至少 Vulkan 那组实际两次均启用候选，原先的对照不能用于结论。重新运行时彻底删除环境变量，使用带 `off` 和 `on` 后缀的目录。初次 Vulkan 启动缺少 RTXDI Include 路径，未测到帧。近距离遮挡诊断初次 Vulkan 执行漏掉诊断编号而读到常规光照，补上编号后通过，与 DX12 一致。

正式发布模式中，DX12 和 Vulkan 均通过 `hybrid_restir_gi_keeps_indirect_energy_and_forgets_deleted_surfaces`，它覆盖静止能量、色度与移除反射面。新增 `large_triangle_gi_reuse`，用 Blender 5.3.1、OptiX、8192 SPP 和 OIDN 烘焙一次 1920 × 1080 Cycles 固定参考。两端重跑该场景、`sparse_diffuse_bounce_motion` 和 `room`，检查实际 PNG。与本轮之前的图相比，`room` 两端像素一致，移动漫反射场景两端 RGB8 平均绝对通道变化均约 0.0006，P99 为 0。新增场景对 Cycles 的 RGB8 平均绝对通道差为 DX12 3.733、Vulkan 3.742，两个混合输出在暗墙上仍有低频噪斑。检测自交的断言以隔离测试为准，没有把 Cycles 的图像误差设为门槛。

RTX 4090／621.47，DX12 Agility 620、普通 DXC 1.8.2502、硬件求交与 OMM。Bistro 原生 1080p 窗口回放，固定曝光、移动相位 179、60 帧预热和 84 帧计时。输出经两路 NRD 与 DLAA。基线与候选均保留分两次派发、零值候选计数和带贴图网格灯采样修复。阶段与整帧均为 GPU 计时。

| 后端 | 整帧均值 ms | GPU FPS | P95 ms | 峰值 MiB | 候选阶段 ms | 重采样 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 16.399 → 16.437 | 60.98 → 60.84 | 17.490 → 17.095 | 5688.8 → 5699.8 | 3.101 → 3.100 | 0.765 → 0.868 |
| Vulkan | 17.597 → 18.248 | 56.83 → 54.80 | 18.071 → 18.748 | 6066.3 → 6067.7 | 4.865 → 4.975 | 0.697 → 1.220 |

两端的末三帧 RGB8 平均绝对通道差均约 0.046，P99 为 1。检查了前轮和路缘。终点修复未改变前轮可见高光形状。DX12 整帧近乎持平，Vulkan 的重采样是这次修复增加开销的主要阶段。仍未达到 120 FPS。快照对照 `restir-endpoint-regressions.png`，前轮前后截图 `{dx12,vulkan}-restir-endpoint-wheel-before-after.png`，原始窗口记录 `{dx12,vulkan}-restir-endpoint-{off,on}`。

#### Vulkan 连接线专用可见性查询

以 `5f6dc3767` 上已通过终点自交回归的工作树为基线。沿用上节场景、轨迹、RTX 4090、实际 DX12 Agility 620、普通 DXC 1.8.2502、1920 × 1080、硬件求交、OMM、两路 NRD 与 DLAA。每组预热 60 帧、测 84 帧 GPU 时间，完成 144 次呈现后单独读回三帧。

Vulkan 诊断保留 SDK 选择、归一化及历史写入，只把输出换成原始获选记录，让编译器移除最终可见性查询。有无终点身份的重采样阶段分别为 0.694 和 0.755 ms。带实际可见性的上节对照则为 1.220 和 0.697 ms。身份记录本身在诊断中没有造成同样的开销增长。诊断输出会改变下游输入，只读该阶段用于定位，整帧数字不参与优劣判断。

试验一在 SDK 读取储样池时保留终点的位字段，省去获选后回读。试验二为可见性写专用二值查询，将强制非不透明和首个确认命中终止设为编译期标志。先按实例与三角形编号判断是否匹配端点。其余同实例候选才需读取距离、运行原有共边排除，其他实例按原 Alpha 遮罩判定，不计算端点距离。保持整条连接长度、原始二次可见性掩码、近端真实遮挡及 OMM 设置。微软与 Khronos 的规范区分确认命中与识别候选；NVIDIA 的自交分析说明共边和浮点误差仍需保留。Tileink 独立实现，沿用原 RTXDI 3.2 SDK。 [Khronos Vulkan 规范](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html#_ray_closest_hit_determination) · [Microsoft DXR 功能规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags) · [Dirk Gerrit van Antwerpen，2023](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/) · [NVIDIA RTXDI GI Shader API](https://raw.githubusercontent.com/NVIDIA-RTX/RTXDI/v3.2.0/Doc/ShaderAPI-RestirGI.md)

| 后端与变体 | 整帧均值 ms | GPU FPS | P95 ms | 峰值 MiB | 候选 ms | 重采样 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 基线 | 16.538 | 60.47 | 17.300 | 5697.9 | 3.113 | 0.883 |
| DX12 随记录保留身份 | 16.511 | 60.57 | 17.321 | 5701.5 | 3.121 | 0.852 |
| DX12 专用遮挡 | 16.573 | 60.34 | 17.474 | 5697.4 | 3.107 | 0.888 |
| DX12 两者组合 | 16.701 | 59.88 | 17.979 | 5700.0 | 3.138 | 0.872 |
| Vulkan 基线 | 18.172 | 55.03 | 18.924 | 6054.3 | 4.893 | 1.180 |
| Vulkan 随记录保留身份 | 18.203 | 54.94 | 18.796 | 6067.5 | 4.858 | 1.184 |
| Vulkan 专用遮挡 | 17.699 | 56.50 | 18.080 | 6066.4 | 4.759 | 0.795 |
| Vulkan 倒序基线 | 18.301 | 54.64 | 18.873 | 6074.3 | 5.028 | 1.238 |
| Vulkan 倒序专用遮挡 | 17.698 | 56.50 | 18.220 | 6059.3 | 4.857 | 0.803 |
| DX12 倒序基线 | 16.584 | 60.30 | 17.931 | 5686.4 | 3.094 | 0.875 |
| DX12 倒序专用遮挡 | 16.568 | 60.36 | 18.020 | 5699.0 | 3.112 | 0.856 |

试验二初次构建后运行时编译失败，原因是引用了共享查询文件末尾已经取消定义的标志。改为声明本查询的固定标志后两端均完成短测。试验一没有可复现的整帧收益。组合版 DX12 P95 上升 0.679 ms，按 DX12 先筛规则未测 Vulkan。专用查询仅在 Vulkan 的硬件 ReSTIR GI 重采样阶段启用。两轮整帧省 0.473／0.603 ms，重采样省 0.385／0.435 ms。DX12 P95 两轮都有回退，其正式路径保留原查询。在 Vulkan 首批移动末三帧，专用查询相对基线的 RGB8 平均绝对通道差为 0.037–0.038，P99 为 1，前轮轮廓和路缘局部已目视复查。结果目录为 `{dx12,vulkan}-restir-gi-endpoint-{trial,repeat}-*` 与 `vulkan-restir-gi-endpoint-noquery-*`。

正式 Vulkan Release 光能和移除表面的检查通过。在专用查询的隔离着色器中，硬件与软件各运行 1457 条连接，目的面前 50 μm 的同实例不同三角形全部挡住，无遮挡及目的面后 50 μm 的情况全部可见。正式路径重跑 `large_triangle_gi_reuse`、`sparse_diffuse_bounce_motion`、`room`、`omm_leaf_shadow`，最后一个同时运行启用 32 个 OMM 三角形和普通 Alpha 回退。五张 1080p PNG 与本轮基线逐字节相同，和同一 Cycles 8192 SPP 固定参考的差异保持。对照图 `restir-endpoint-predicate-regressions.png` 从左到右为修改前、修改后和 Cycles。叶片两行依次是 OMM 和普通 Alpha。原始回归日志为 `restir-endpoint-predicate-production-{regression,snapshots}.log` 和 `restir-endpoint-predicate-vulkan-blocker.log`。

### ReSTIR GI 候选阶段的执行方式

从 `5f6dc3767` 上已有两次派发、终点修复、Vulkan 专用可见性和贴图灯功率修复的工作树开始。沿用 RTX 4090／621.47、普通 DXC 1.8.2502、DX12 实际 Agility 620、Bistro 原生 1080p、硬件求交、191,446 个 OMM 三角形、两路 NRD 和 DLAA、移动相位 179。每组预热 60 帧、计时 84 帧、计时后捕获三个相同姿态。默认 RTXDI GI 仍为两段、八帧历史、一个空间候选。采用同一个窗口回放程序逐项控制派发，原始目录为 `{dx12,vulkan}-restir-trace-shape-{trial,repeat}-*`。

比较普通 Compute、固定两段仍循环、固定两段展开和 RayGen 候选派发。前三种只控制循环代码生成。RayGen 仍沿用同一个 HLSL 函数的内联求交、光源概率、RNG、SDK 储样池及现有写入依赖，既不搬动历史重采样也不启用 SER。单段诊断保留原 Compute 执行，只减少候选估计中的一次漫反射，以衡量能量变化和对应阶段用量。研究参考 Laine、Karras、Aila（2013）的寄存器与分支分析、Louis Bavoil（NVIDIA，2025）的循环与光追活跃状态案例、Pharr、Jakob、Humphreys（PBRT 4e，2023）的路径估计说明。Tileink 独立改变执行与计时，外接 RTXDI API 保持。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [PBRT 4e §13.4](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)

| 后端与方式 | 候选 ms | 重采样 ms | 整帧均值 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 基线 | 3.130 | 0.918 | 16.703 | 59.87 | 17.893 | 5698.7 |
| DX12 固定两段循环 | 3.067 | 0.886 | 16.521 | 60.53 | 17.214 | 5697.5 |
| DX12 展开两段 | 3.747 | 0.843 | 17.196 | 58.15 | 18.090 | 5697.6 |
| DX12 RayGen | 3.204 | 0.880 | 16.644 | 60.08 | 17.888 | 5704.6 |
| DX12 单段诊断 | 1.654 | 0.821 | 15.120 | 66.14 | 16.068 | 5708.3 |
| Vulkan 基线 | 4.772 | 0.797 | 17.803 | 56.17 | 18.374 | 6058.4 |
| Vulkan 固定两段循环 | 4.809 | 0.791 | 17.821 | 56.11 | 18.432 | 6066.4 |
| Vulkan RayGen | 3.094 | 0.843 | 16.022 | 62.42 | 16.922 | 6196.3 |
| Vulkan 单段诊断 | 2.621 | 0.771 | 15.478 | 64.61 | 16.109 | 6067.9 |
| Vulkan 倒序基线 | 5.097 | 0.820 | 17.893 | 55.89 | 18.357 | 6054.2 |
| Vulkan 倒序 RayGen | 3.058 | 0.821 | 15.876 | 62.99 | 16.513 | 6196.1 |

DX12 展开版候选多 0.62 ms，未跑 Vulkan。固定两段循环两端没有一致收益。单段诊断的末三帧 RGB8 有符号通道均值均比原来低约 1.09，绝对差 P99 为 6，店内和路面间接光可见变暗，保持两段。DX12 RayGen 候选阶段慢 0.074 ms，整帧基本持平。Vulkan 的 RayGen 两轮各省 1.78／2.02 ms，设备显存峰值分别多 137.9／141.9 MiB，未验证增加的具体分配归属。4.77–5.10 ms 是原候选整段耗时，不能把它全部解释为求交。首轮 Vulkan 的 RayGen 末三帧 RGB8 平均绝对通道差 0.094–0.096，P99 为 1，整图、窗户、前轮、路缘已目视检查。候选和单段诊断前后图分别为 `vulkan-restir-trace-shape-trial-3-comparison.png` 和 `vulkan-restir-trace-shape-trial-4-comparison.png`。

正式路径在 Vulkan 支持本地 RayGen 且启用 ReSTIR GI 历史时采用已有的 RayBufferUpdate 发射。无 RayGen 能力、软件求交和禁用历史均走原 Compute。当前独立派发只写候选记录和位置，重采样的资源依赖沿用原顺序。Release 能力单元测试与光能和消失几何回归通过。Vulkan 的大三角形、运动漫反射、房间及裁切叶片四场景产生五张 1080p 对照，包括 OMM 和普通 Alpha。相对 Compute，RGB8 平均绝对通道差为 0.0006–0.0020，P99 为 0，最大通道差 4。对同一 Cycles 8192 SPP 参考的平均差变化不超过 0.000011。对照图 `vulkan-restir-raygen-snapshots.png` 从左到右为 Compute、RayGen、Cycles，两端效果中的既有低频间接光误差和噪斑仍能看到。

静止机位补测也使用同一配置和 60／84 帧。Vulkan 整帧 17.343 → 16.024 ms，57.66 → 62.41 GPU FPS，P95 18.024 → 16.398 ms，峰值显存 6058.3 → 6205.7 MiB。候选 4.492 → 3.099 ms。静止末三帧 RGB8 平均绝对通道差 0.100–0.103，P99 为 1 或更低。原始记录为 `vulkan-restir-trace-shape-static-*`。倒序移动回放 RGB8 平均绝对通道差 0.092–0.094，P99 为 1，六帧中变化最大的 24 × 24 块平均通道差最高 1.606，位于摩托挡泥板。目视比对保留轮廓及高光。

#### 块内保持样本的方向分组

以相同 DX12 回放测试在每个 8 × 8 工作组内按原始方位角把像素划到两个桶。每个 wave 为两个桶分别预留一段，共享数组从两端分配，不改变每像素 RNG、方向、采样预算和写回位置。CPU 以 16、32、64 lane 及多种裁边尺寸检查 3,600 组像素置换。参考 Daniel Meister、Jakub Bokšanský、Michael Guthe、Jiří Bittner（2025）的射线排序开销，以及 Kirill Garanzha、Charles Loop（2010）的并行分组与紧凑写入。本文仅独立实现块内置换，未改变 BVH 遍历和传播算法。 [Meister 等](https://arxiv.org/abs/2506.11273) · [Garanzha 与 Loop](https://doi.org/10.1111/j.1467-8659.2009.01598.x)

DX12 候选 3.136 → 3.380 ms，整帧 16.597 → 16.884 ms，对应 60.25 → 59.23 GPU FPS，P95 17.897 → 17.851 ms，峰值显存 5693.2 → 5689.5 MiB。截取三帧 RGB8 平均绝对通道差均为 0.023，P99 为 1。仅按方位角分组无法抵消同步、分配和访问重排的合计成本。保持隔离，未测 Vulkan。数据 `dx12-restir-trace-shape-order-*`。此试验和 RayGen 方式各自单独运行。

### 光学续追按任务分组与分支前缀

以 `5f6dc3767` 上接入终点可见性和 Vulkan 候选 RayGen 的 ReSTIR GI 为对照。RTX 4090／621.47，原生 1080p，固定 Bistro 轨迹相位 179，硬件求交与 OMM，六个光学事件，原两路 NRD、DLAA、相机与曝光。每轮预热 60 帧、测 84 帧，计时后读回三个姿态。DX12 核对 Agility 620 和 DXC 1.8.2502。先前的 44 字节首交缓存主要覆盖约 5.4% 的续追任务，没有重跑同类缓存。

按现有光学队列的任务标记分两次派发。主玻璃和其余任务各有专用着色器，复用同一输出并负责互斥区域，光路与随机数保持。同一队列会扫描两次，分项时间含扫描和派发。另验证前缀候选，利用子反射到达所选分叉时必定清空父路径照明这一事实，跳过重放时随后会丢掉的表面直接照明。候选只省选灯和接灯阴影，保留几何、材质、介质状态、轮盘、导向及发光。池光路复用时推进原有方向光两个随机维度和池采样四个维度。未启用池、带色散、程序光路或介质体积照明仍执行原逻辑。与旧试验跳过整段表面着色相比，本轮只省实际直接照明，原因是希望保持其余引导状态也逐项一致。

参考 Laine、Karras、Aila（2013）的波前分类代价，Louis Bavoil（NVIDIA，2025）的光追状态与分支，以及 Pharr、Jakob、Humphreys（PBRT 4e，2023）的光路估计。Alexey Panteleev（NVIDIA，2020）的 PSR 与分离反射透射说明用于核对哪些引导不能随被丢弃的照明一起省略。本轮只独立调整 Tileink 队列执行和前缀，继续使用既有光学和引导算法。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [PBRT 4e §13.4](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)

| 后端与方案 | 首段 ms | 续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 基线 | 1.623 | 4.448 | 16.730 | 59.77 | 18.026 | 5703.1 |
| DX12 按任务分组 | 1.640 | 4.930 | 17.195 | 58.16 | 18.145 | 5691.5 |
| DX12 前缀省照明 | 1.592 | 4.213 | 16.421 | 60.90 | 17.050 | 5682.5 |
| DX12 倒序基线 | 1.609 | 4.374 | 16.635 | 60.11 | 17.536 | 5685.5 |
| DX12 倒序前缀省照明 | 1.603 | 4.303 | 16.468 | 60.72 | 17.255 | 5697.5 |
| DX12 关闭末端扩展诊断 | 1.210 | 3.201 | 15.069 | 66.36 | 15.941 | 5696.7 |
| Vulkan 基线 | 1.501 | 4.076 | 15.929 | 62.78 | 16.515 | 6203.5 |
| Vulkan 前缀省照明 | 1.511 | 3.960 | 15.933 | 62.76 | 16.606 | 6204.2 |
| Vulkan 倒序基线 | 1.482 | 4.054 | 16.029 | 62.39 | 16.660 | 6206.3 |
| Vulkan 倒序前缀省照明 | 1.492 | 3.920 | 15.808 | 63.26 | 16.319 | 6204.2 |
| Vulkan 关闭末端扩展诊断 | 1.174 | 2.972 | 14.558 | 68.69 | 15.303 | 6190.9 |

分组版 DX12 主玻璃派发 4.137 ms，其余派发 0.793 ms，合计比原来多 0.482 ms，按筛选规则跳过 Vulkan。前缀在 DX12 两轮续追各省 0.235／0.071 ms，整帧各省 0.309／0.167 ms。Vulkan 续追各省 0.116／0.134 ms，整帧一轮相近，倒序少 0.221 ms。只接受共享光学路径的前缀版。停用末端 `hy_extend` 两端整帧各少 1.66／1.37 ms，两个光学阶段都受影响。这是新负载下的定位消融，不用于成品选项或比较同画质。店面玻璃、车身和部分间接亮度变暗，DX12 三帧绝对通道差 P99 为 23。原始回放 `{dx12,vulkan}-optical-classes-restir-*`，车轮与整图裁图 `{dx12,vulkan}-optical-classes-*-{compare,wheel}.png`。

前轮复查沿用两轮移动回放。前轮、挡泥板和路缘裁区 `[780,1300) × [500,890)` 在每端六帧中的前后 RGB8 平均绝对通道差为 DX12 0.023–0.027、Vulkan 0.025–0.037，所有帧 P99 均为 1。最新前后图未见挡泥板亮线变宽。挡泥板和轮毂高光的信号分层见本页前轮记录，历史对照用同机位全路径。当前未取得这些移动帧的同机位 Cycles 参考。

正式 DX12 与 Vulkan release 的内部全反射检查均通过。用相同的 ReSTIR GI、NRD 与 DLAA，重跑 `glass_replay_hdr`、`vitrine_liquid_glass`、`water_entry_wall`。三个 DX12 1080p 快照与改动前来自同一场景定义的 DX12 快照逐像素一致。三例的新版 DX12 与 Vulkan RGB8 平均绝对通道差分别为 0.0350、0.0164、0.0102，P99 最高为 1。`glass_replay_hdr` 的 Cycles 5.3.1 参考用 RTX 4090 OptiX 一次渲染 8192 SPP，使用 OpenImageDenoise。对照仍能看到三例原有颗粒。拼图 `artifact/render-graph/optical-glass-replay-regressions.png` 依次为旧 DX12、新 DX12、新 Vulkan、Cycles。

### ORCA 重建和 NRC 追踪的 RayGen 派发

以 `5f6dc3767` 加此前采用的次级材质读取复用与贴图灯功率修复为基础。本对照只在隔离回放里把 ORCA 重建或 NRC 追踪从 Compute 换成 RayGen，继续内联求交。没有启用 SER，采样、最远反弹、光源可见性、种子、SDK 训练与解析保持一致。原生 1080p Bistro Outside、RTX 4090／621.47、同一相位 179、191,446 个 OMM 三角形、NRD 与 DLAA、普通 DXC 1.8.2502.8，DX12 实际加载 Agility 620。两档各预热 60 帧、计时 84 帧，计时后取三张移动帧。原始文件为 `artifact/render-graph/{dx12,vulkan}-cache-trace-raygen-*`。

复核 Laine、Karras、Aila（2013）的 GPU 路径调度与 Louis Bavoil（NVIDIA，2025）的光追存活状态。NVIDIA RTXGI 的 NRC 接入指南与 NVIDIA SHaRC 的集成指南用于核对查询、训练／合并的边界。Tileink 独立调整追踪派发，保留原 SDK 和缓存更新入口。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [RTXGI NRC 指南](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md) · [SHaRC 集成指南](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)

| 模式 | 追踪或重建 GPU ms | 全帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 ORCA + SHaRC | 3.043 → 2.824 | 16.199 → 16.021 | 61.73 → 62.42 | 17.186 → 16.651 | 5636.5 → 5636.4 |
| DX12 NRC | 1.853 → 2.027 | 15.500 → 15.520 | 64.52 → 64.43 | 16.699 → 16.182 | 5862.2 → 5859.2 |
| Vulkan ORCA + SHaRC | 3.562 → 2.724 | 16.190 → 15.353 | 61.77 → 65.13 | 16.772 → 15.864 | 6004.2 → 6148.1 |
| Vulkan NRC | 2.474 → 1.897 | 15.655 → 15.031 | 63.88 → 66.53 | 16.292 → 15.926 | 6420.2 → 6412.1 |
| DX12 ORCA + SHaRC 倒序 | 3.004 → 2.818 | 16.227 → 16.104 | 61.63 → 62.09 | 17.174 → 17.821 | 5637.6 → 5638.9 |
| Vulkan ORCA + SHaRC 倒序 | 3.763 → 2.736 | 16.483 → 15.549 | 60.67 → 64.31 | 17.207 → 16.320 | 5997.9 → 6140.8 |
| Vulkan NRC 倒序 | 2.416 → 1.912 | 15.676 → 15.136 | 63.79 → 66.07 | 16.471 → 15.979 | 6413.5 → 6420.2 |

两端两种模式均确认实际启用，各完成 144 帧呈现。Vulkan ORCA 两轮整帧省 0.837／0.934 ms，NRC 省 0.624／0.540 ms，P95 均有改善。Vulkan ORCA 设备显存峰值增加 142.9–143.9 MiB，分配来源尚未定位。NRC 的峰值变化在 −8.1 至 +6.7 MiB。DX12 ORCA 重建两次均提速，但 P95 一轮下降 0.535 ms、一轮上升 0.647 ms。倒序最慢五帧里，候选相比其阶段均值多出的 1.514 ms 来自光学续追，ORCA 重建多 0.174 ms。没有 GPU 硬件计数器能进一步归因。在支持 RayGen 的 Vulkan 硬件路径采用两项，DX12 继续用 Compute。

读取双方计时后的三个姿态，Vulkan ORCA 六对图全图 RGB8 平均绝对通道差 0.036–0.038，NRC 为 0.169–0.174，P99 均为 1。DX12 ORCA 与 NRC 同口径最大分别 0.024、0.215，P99 均为 1。对照移动帧中的车轮、菜单、彩色路面与板缝。截图与阶段记录同目录。这些是独立窗口对照的实测帧率，未与其他优化叠加计算。

接入后，release 派发选择单测覆盖支持 RayGen 的 Vulkan、能力缺失、Compute 后端与非追踪阶段。Vulkan ORCA 间接能量和删除几何回归、两种模式分别在 `textured_mesh_light` 与 `vitrine_liquid_glass` 的 1080p 快照均通过。相对本机接入前 `textured_mesh_light` 快照，ORCA 逐像素一致，NRC RGB8 平均绝对通道差 0.0025、P99 为 0。展柜有可见的透射颗粒，两种 GI 的快照中均能看到。快照合成图 `artifact/render-graph/cache-raygen-production-regressions.png` 依次为 ORCA、NRC、Cycles。`cargo fmt --check`、`git diff --check` 和 `cargo clippy --release` 均完成，clippy 有现有风格与架构警告。

### 薄片续追专用路径和同派发回退

根据[玻璃分支诊断](#玻璃分支回放的照明开销)，Bistro 单帧的主玻璃任务中约 99% 来自薄片，后续仍可能遇到封闭体。在 `5f6dc3767` 上接入 ReSTIR GI 终点修复和已接受的前缀工作削减后，用同一个 DX12 窗口回放筛选。RTX 4090／621.47、Agility 620、普通 DXC 1.8.2502、原生 1080p 移动相位 179，硬件与 191,446 个 OMM 三角形、两路 NRD 和 DLAA，60 帧预热后计时 84 帧。六个光学事件，无新阴影样本或新完整路径。

候选编译一份同源薄片续追供第一条透射分支使用。相机没有介质且界面为薄片时进入，材质、射线、随机数、灯光和输出保持。在命中封闭体或定向界面时放弃临时状态，以同一初始随机序列重放原分支。回退的重查包含在总帧时间内，未独立计数。同一个 RayGen 同时包含薄片和原路径。与早先只精简薄片边界求值的工作区别是将状态特化覆盖整个符合条件的透射分支。Pharr、Jakob、Humphreys（PBRT 4e，2023）的薄片模型用于核对无需入介质栈的前提。Makarov（NVIDIA，2023）的材质和屏幕数据讨论用于审查准确求值选项，本轮继续正常查询。Laine、Karras、Aila（2013）和 Bavoil（NVIDIA，2025）用于评估重放与两份代码的执行代价。Tileink 独立写入守卫与回退，无引用代码。 [PBRT 4e 薄片模型](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

DX12 续追 4.227 → 5.258 ms，完整帧 16.438 → 17.461 ms，60.84 → 57.27 GPU FPS，P95 17.135 → 18.045 ms，峰值显存 5689.2 → 5695.2 MiB。两档都呈现 144 帧。三个移动姿态 RGB8 平均绝对通道差 0.0232–0.0233，P99 为 1，前轮裁图未见新增结构变化。此路径的代价已进入续追阶段。未测到着色器占用与指令缓存指标，不能从这些数据区分同一内核里两份代码和回退重查各自的成本。候选留在隔离实验副本，DX12 明确退步，跳过 Vulkan。记录为 `artifact/render-graph/dx12-optics-thin-fast-*`。

三种模式的 Vulkan 倒序候选目前仍比 8.33 ms 门槛多 6.80–7.47 ms。在各自独立的回放里，光学续追为 3.920／4.066／4.126 ms（ReSTIR GI／ORCA + SHaRC／NRC），首段另为 1.492／1.496／1.497 ms，直射光另为 1.595／1.665／1.653 ms。最新计时仍以共享光学续追为首要热点。仅优化单个阶段不足以通过发布目标。下一次续追试验需要独立量清回退重查与同一内核中活跃状态的代价。

### 薄片续追的独立回退队列

基线为 `5f6dc3767` 上包含前缀去重、ReSTIR GI 终点修复与新版灯表的隔离回放。沿用 Bistro Outside 原生 1080p 窗口、轨迹 179、RTX 4090／621.47、DX12 Agility 620、普通 DXC 1.8.2502、191,446 个 OMM 三角形、六个光学事件及 NRD、DLAA。每档预热 60 帧、采样 84 帧，三张同姿态截图在计时后获取。延续上节的薄片特化，改为独立 RayGen 派发原路径，按 wave 前缀压缩失败任务。使用与两个阶段现有读写一致的缓冲依赖。额外容量为一个计数加每像素一个 32 位任务字，原生 1080p 为 7.91 MiB。

薄片入口要求相机不在介质里，首个界面为薄片，且该像素不使用可写共享照度。发现封闭或定向界面时送入回退队列，放弃未提交的本地结果。只有完成的任务才写出镜面、透射和引导。回退阶段使用原采样和种子重放同一个任务。直接进入回退的路径只分类一次。半途发现复杂界面的路径多一次前缀重查，尚未分别计数。薄片与实体玻璃的最小对照 `thin_then_solid` 保留在实验副本，专门检查同一图里两类路径的交接。DX12 与 Vulkan 的 release 对照各自生成逐像素一致的前后 1080p PNG。

Pharr、Jakob、Humphreys（2023）的 PBRT 4e 供核对薄介质假设和逐阶段工作队列。Laine、Karras、Aila（2013）用于分派、寄存器状态和队列开销的判断。Bavoil（NVIDIA，2025）的实际引擎案例说明状态过长时会影响 RayGen 效率。Tileink 独立编写分类、GPU 压缩和回退，继续使用现有光路及着色。 [PBRT 4e 薄介质](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) · [PBRT 4e 工作队列](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Implementation_Foundations) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

| 后端及顺序 | 续追合计 GPU ms | 全帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 原版先跑 | 4.307 → 4.209 | 16.515 → 16.457 | 60.55 → 60.77 | 17.433 → 17.248 | 5698.9 → 5697.3 |
| DX12 倒序 | 4.350 → 4.256 | 16.516 → 16.457 | 60.55 → 60.76 | 18.183 → 18.236 | 5704.5 → 5707.5 |
| Vulkan 原版先跑 | 3.962 → 3.923 | 15.830 → 15.784 | 63.17 → 63.36 | 16.454 → 16.571 | 6201.9 → 6212.2 |
| Vulkan 倒序 | 3.929 → 3.957 | 15.868 → 15.851 | 63.02 → 63.09 | 16.602 → 16.512 | 6204.4 → 6215.8 |

DX12 候选两轮的薄片阶段分别为 0.526／0.528 ms，回退阶段为 3.683／3.728 ms。初筛帧时差 0.058 ms，按持平进入 Vulkan。Vulkan 候选两轮的薄片为 0.606／0.603 ms，回退为 3.317／3.354 ms。回退约占候选续追时间的 84%–88%，这个比例不是回退任务数或射线数。平均帧时变化很小，四组对照的 P95 未一致改善，这一形态留在隔离副本。两端共十二张移动帧的 RGB8 平均绝对通道差 0.0241–0.0376，P99 均为 1。记录 `artifact/render-graph/*-optics-compact-fallback-*`。

### 回退保留已完成的反射

沿用上节同一基线、配置和计时窗口，第二个候选允许带共享照度的锐利薄片加入。若反射已完成、透射才遇到封闭界面，使用现有两张 RGBA32F 光学纹理暂存反射、引导及透射分支进入时的种子。种子拆成两个 16 位整数存入 FP32，CPU 对 65,536 种分量做了全量往返检查。回退任务多一个字表示从哪条分支恢复，原生 1080p 的队列附加容量为 15.82 MiB。回退中透射用原光路完整估计。反射分支的共享照度提交只执行一次。显示命中来源的诊断视图走原入口。首个分支未完成时仍按原任务回退。此试验继承上节列明的 PBRT、Laine 等和 Bavoil 的调度依据，由 Tileink 独立实现部分状态交接。DX12 `thin_then_solid_sharp` 在确认 ReSTIR GI 已启用后生成逐像素一致的原生 1080p 前后图。

DX12 Bistro 的薄片及回退派发为 1.711 与 3.172 ms，合计 4.883 ms，基线续追为 4.267 ms。整帧 16.470 → 17.077 ms，60.72 → 58.56 GPU FPS，P95 17.274 → 17.914 ms，峰值显存 5704.0 → 5717.1 MiB。三张移动帧的 RGB8 平均绝对通道差为 0.0230–0.0231，P99 为 1。DX12 明确退步，候选留在隔离副本，跳过 Vulkan。记录 `artifact/render-graph/dx12-optics-retained-reflection-*`。

### 光学续追的查询、解码和末端估计计数

基线是 `5f6dc3767` 加已采用的光学前缀去重、ReSTIR GI 终点与带纹理灯表修复。在 RTX 4090／621.47、DX12 Agility 620、普通 DXC 1.8.2502 上使用 Bistro Outside 1080p 窗口、硬件求交、191,446 个 OMM 三角形、六个光学事件、两路 NRD 与 DLAA。按相同相机函数取两段移动，原点参数为 179 和 82。每段预热 60 帧、再跑 24 帧，结束后单独读回最后一帧的计数。记录最近命中入口、材质解码、选灯估计和可见性查询。以下表中是续追阶段，原始日志也保存首段数据。查询入口计数不能换算为硬件遍历节点，嵌入介质的额外估计单列，其内部射线未并入下表的最近命中数。

| 每帧续追事件 | 原点 179 | 原点 82 |
| --- | ---: | ---: |
| 入队任务 | 251,275 | 249,712 |
| 光学主体最近命中 | 477,064 | 477,233 |
| 其中重放前缀的最近命中 | 20,808 | 22,429 |
| 光学主体解码 | 445,755 | 446,940 |
| 可查屏幕反射／实际重用 | 175,955／6,095 | 175,685／5,408 |
| 末端扩展 | 90,606 | 88,057 |
| 其中第一跳确定为漫反射的传输扩展 | 71,655 | 70,312 |
| 扩展最近命中／解码 | 183,323／175,419 | 177,392／169,396 |
| 扩展最后只读发光的命中 | 7,365 | 7,047 |
| 扩展选灯／总选灯 | 168,054／601,104 | 162,349／594,838 |
| 采样可见性总调用 | 410,728 | 405,477 |
| 嵌入介质额外估计 | 5,897 | 6,026 |

独立时间对照关闭计数，只诊断性去掉 `hy_extend` 内的选灯和可见性，保留下一跳方向序列、求交、发光和天空，推进与现有池一致的随机维度。原点 179 预热 60 帧、计时 84 帧并呈现 144 帧。DX12 光学首段 1.625 → 1.440 ms，续追 4.224 → 3.916 ms，整帧 16.459 → 15.924 ms，P95 17.318 → 17.465 ms，峰值显存 5694.9 → 5690.9 MiB。三个姿态 RGB8 平均绝对通道差约 0.505，P99 为 12，3.59% 的像素至少一个通道差超过 4。已知损失入射光，此项只用于定位，不能视作保画质提速。相比先前去掉整个扩展的消融，这轮仍保留末端的求交和材质。两轮的差值仍包含编译后的指令和控制流变化，不能据此量出独立硬件指令耗时。

Pharr、Jakob、Humphreys（2023）的 PBRT 4e 路径估计章节用于区分 BSDF 续段、显式选灯和能量。Makarov（NVIDIA，2023）用于核对次级材料和屏幕重用的适用边界，Bavoil（NVIDIA，2025）用于区分保留的着色器状态与实际射线工作。Tileink 独立实现计数与消融。原始文件 `artifact/render-graph/dx12-optics-breakdown-*`。 [PBRT 4e](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

#### 末端扩展的确定波瓣选择

同一 `5f6dc3767` 集成回放中，第一版仅简化已确定为漫反射的扩展首跳。保持原余弦样点和权重，直接推进原来用于波瓣选择的随机状态。第二版也简化选择概率已为 1 的纯镜面分支。其余 BSDF 状态、选灯、可见性、求交和随机序列沿用原版。参考上节的 PBRT 路径估计与 Bavoil 的存活状态分析，由 Tileink 独立实现。本轮关闭计数，采用原点 179、原生 1080p、60 帧预热、84 帧计时、144 帧呈现和以上相同设备及画质设置。

| DX12 变体 | 首段 ms | 续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 基线 | 1.607 | 4.257 | 16.471 | 60.71 | 17.325 | 5694.9 |
| 漫反射首跳 | 1.644 | 4.322 | 16.643 | 60.08 | 17.624 | 5688.7 |
| 兼含纯镜面 | 1.641 | 4.399 | 16.650 | 60.06 | 18.026 | 5696.6 |

六对移动图的 RGB8 平均绝对通道差为 0.0233–0.0235，P99 均为 1。两版续追、整帧和 P95 都增加，保留原路径，按 DX12 初筛规则跳过 Vulkan。没有逐着色器寄存器或停顿计数，帧时数据无法判断是哪一种指令或执行状态抵消了省下的算术。记录 `artifact/render-graph/dx12-optics-fixed-lobes-*`。

### 灯光样本池的纹理布局

光学首段与续追每帧合计超过 110 万次调用选灯，几何储样池与体积阶段也读取同一份池。早期 b12 试验比较了分组读取及是否缓存天空方向，发现了随机数位复用问题。本轮把原来的四个全平面改为按样本行或列交错写入，使普通选灯记录和同一索引的天空方向、辐射度在纹理坐标上相邻。法线条件抽样仍可指向另一个逻辑样本。三个布局包含相同的 262,144 个 RGBA32F 元素，逻辑尺寸 256×256，纹理均为 4 MiB。CPU 枚举确认三种映射都覆盖全部有效地址且无重叠。保留候选、随机序列、真实 PDF、阴影和可见性。 [早期灯池试验](bistro-hybrid-lanes.md)

NVIDIA CUDA 团队的《CUDA C++ Best Practices Guide 13.5》用于比较邻近地址与全局内存事务。Microsoft 的《D3D12_TEXTURE_LAYOUT》说明物理布置由驱动选择。这里只改变 Tileink 的逻辑寻址，不把 CUDA 的线性布局外推到 DX12 或 Vulkan 的平铺纹理。三种布局是独立实现。 [NVIDIA CUDA 13.5](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/#coalesced-access-to-global-memory) · [Microsoft D3D12_TEXTURE_LAYOUT](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_texture_layout)

沿用上一节的集成基线、Bistro Outside 原生 1080p 移动原点 179、RTX 4090／621.47、ReSTIR GI、OMM、六个光学事件、NRD 和 DLAA。预热 60 帧，记录 84 帧，每轮呈现 144 帧。DX12 使用 Agility 620 和普通 DXC 1.8.2502。峰值是设备报告显存。

| 变体 | 首段 ms | 续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 原分面 | 1.602 | 4.234 | 16.382 | 61.04 | 17.184 | 5689.8 |
| DX12 行交错 | 1.621 | 4.205 | 16.389 | 61.02 | 16.979 | 5696.4 |
| DX12 列交错 | 1.608 | 4.240 | 16.464 | 60.74 | 17.517 | 5684.6 |
| Vulkan 原分面 | 1.495 | 3.981 | 15.886 | 62.95 | 16.680 | 6212.3 |
| Vulkan 行交错 | 1.504 | 3.915 | 15.817 | 63.22 | 16.411 | 6204.4 |
| Vulkan 列交错 | 1.520 | 3.918 | 15.891 | 62.93 | 16.488 | 6207.2 |

两端十二对移动帧的 RGB8 平均绝对通道差为 0.0234–0.0253，P99 都为 1。两个布局在 DX12 的整帧差均小于 0.1 ms，按持平进入 Vulkan。Vulkan 续追减少 0.063–0.066 ms，池生成和直射略增加。两端四档的整帧变化绝对值均小于 0.1 ms，保留原池，只有改为不同类型的缓冲或获得逐阶段访存瓶颈证据才值得重试。记录 `artifact/render-graph/*-optics-proposal-layout-*`。

### 三角形灯采样的面积回退

续追用到现有 D86 球面三角形采样。背向的单面三角形总是进入原来的面积采样。候选提前判断这一条件，跳过长度与立体角计算。分母有限且处在正常数量级时，只有明显低于现有角度阈值的三角形跳过反正切。余下样本继续通过原阈值、同一立体角求法和面积回退。检查 2,590,720 组 FP32 分母和比率，其中 1,187,840 组可以提前进面积回退，均未改变原测试会接受的样本。该 CPU 检查验证取值区间，不替代 GPU 出图。

依据 D86，James Arvo（1995）给出球面三角形的分层采样，A. van Oosterom 与 J. Strackee（1983）给出平面三角形的立体角关系，Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）给出不稳定立体角的面积回退。独立实现两个跳过条件，保留样本和概率。 [Arvo](https://doi.org/10.1145/218380.218500) · [van Oosterom 和 Strackee](https://pubmed.ncbi.nlm.nih.gov/6832789/) · [PBRT 4e](https://www.pbr-book.org/4ed/Shapes/Triangle_Meshes)

同配置 DX12 窗口移动回放，首段 1.619 → 1.708 ms，续追 4.242 → 4.427 ms，整帧 16.423 → 16.759 ms，60.89 → 59.67 GPU FPS，P95 17.060 → 17.487 ms，峰值显存 5699.5 → 5689.8 MiB。两档都呈现 144 帧。三张移动帧 RGB8 平均绝对通道差 0.0233–0.0234，P99 为 1。两个改动阶段和整帧都回退，保留原实现，跳过 Vulkan。记录 `artifact/render-graph/dx12-optics-angular-fallback-*`。

### ReSTIR GI 候选与直接光的派发顺序

候选追踪与直接光都读取几何阶段的输出。候选写自己的样本位置和储样池，直接光写直接照明，二者到漫反射信号合并时才汇合。对照将候选追踪和重采样排在直接光之后。试验将候选追踪设为独立图节点，注册在直接光之前，保持重采样、随后 NRD 和合成的原依赖。该候选沿用同一 GPU 队列、原始资源屏障、采样与历史。结果适用于单队列调度。

参考 Vladimir Bondarev 和 Sriharsha Niverty（NVIDIA，2021）对阶段互补与整帧测量的说明、Khronos Vulkan Guide 的计算读写依赖示例、Microsoft 的资源 UAV 屏障定义。Tileink 复用已有 RenderGraph 的拓扑顺序，独立声明候选结果及使用关系。首轮实验宿主构建因使用了未在该模块导入的资源类型名而中止，改用现有 `Res` 别名后重跑。 [NVIDIA Async Compute and Overlap](https://developer.nvidia.com/blog/advanced-api-performance-async-compute-and-overlap) · [Khronos Vulkan Guide](https://github.com/KhronosGroup/Vulkan-Guide/blob/main/chapters/synchronization_examples.adoc) · [Microsoft D3D12 UAV barrier](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_resource_uav_barrier)

同配置 DX12 60 帧预热、84 帧测量，两档各呈现 144 帧。直射 1.753 → 1.754 ms，GI 候选 3.113 → 3.123 ms，GI 重采样 0.885 → 0.868 ms，整帧 16.444 → 16.490 ms，60.81 → 60.64 GPU FPS，P95 17.249 → 17.715 ms，峰值显存 5698.0 → 5703.2 MiB。三张移动帧 RGB8 平均绝对通道差为 0.0233–0.0234，P99 为 1。由于阶段时间戳可能影响驱动何时开始独立工作，另做倒序整帧复测，关闭阶段计时，保留完整 GPU 帧时。

DX12 关闭阶段计时后，基线到候选为 16.415 → 16.360 ms，60.92 → 61.12 GPU FPS，P95 17.808 → 17.157 ms，峰值显存 5698.7 → 5689.5 MiB。均值的变化处于 0.1 ms 内，P95 的方向随运行顺序与计时方式变化。机位、曝光与间接配置一致。三张移动帧 RGB8 平均绝对通道差为 0.0242–0.0244，P99 为 1。按整帧接近进入 Vulkan。

| Vulkan 原生 1080p 移动，基线 → 提前派发 | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| 基线先跑 | 15.603 → 15.494 | 64.09 → 64.54 | 16.146 → 16.141 | 6204.4 → 6202.5 |
| 候选先跑 | 15.660 → 15.435 | 63.86 → 64.79 | 16.199 → 16.154 | 6207.4 → 6204.4 |

Vulkan 两轮均关闭阶段计时，63.86–64.09 GPU FPS 的基线提高到 64.54–64.79。六张移动帧的 RGB8 平均绝对通道差为 0.0237–0.0251，P99 为 1，目视核对车轮、窗户和路缘。候选限于启用 ReSTIR GI 历史且实际使用 Vulkan RayGen 的组合。记录 `artifact/render-graph/*-optics-early-candidate-*`。

候选源码的 release 图测试覆盖 2048 种开关组合，验证候选早于直射、重采样晚于候选，以及其他模式裁掉候选节点。Vulkan 重跑 `sparse_diffuse_bounce_motion`、`large_triangle_gi_reuse`、`textured_mesh_light` 三张 1080p 快照，与旧输出和各自 Cycles 8192 SPP 降噪参考核对。前两张逐像素相同，贴图网格灯平均 RGB8 绝对通道差 0.00301、P99 为 0，对同一 Cycles 图的平均差 1.65590 → 1.65595。快照拼图 `artifact/render-graph/early-candidate-production-snapshots.png` 从左到右为旧 Vulkan、提前派发、Cycles。Rust fmt 检查与 release Clippy 通过，Clippy 保留 22 个已有警告。

额外的 Vulkan release 光能用例 `hybrid_restir_gi_keeps_indirect_energy_and_forgets_deleted_surfaces` 使用本机 RTXDI，须显式运行标为 `ignored` 的测试。47×31 小场景由一个定向光和一个仅对次级射线可见的反射面组成，测试首帧以及反射面移动和删除后的能量。用同一二进制和相同缓存开关做 A/B，唯一变数是调度开关。旧顺序完整通过。提前派发在硬件首帧读到平均蓝通道为 0，断言范围为 0.97–1.001，并复现了首次失败；软件路径通过。现有结果确立调度会导致回归，具体缺失的依赖还需定位。保留原调度，三张测试 PNG 恢复为逐字节核对的旧输出。原始记录 `early-candidate-production-energy-{baseline,candidate}.log`。

为同二进制 A/B 准备的独立宿主首编失败在 DXC 的临时路径。缩短 Cargo 目标目录后，宿主还需沿用已有回放的 Win32 结果类型引用，修正后构建成功。光能回归淘汰了候选，性能结论限于上表的隔离阶段回放。失败日志与对照保存在 `artifact/render-graph/early-candidate-production-*`。

#### 提前派发的候选缓冲可见性

继续使用同一份 47×31 用例和 Vulkan 硬件路径。重采样着色器将接收面深度、从当前候选缓冲读到的样本数 M、候选蓝通道和正式输出的蓝通道写到原 GI 信号纹理。计数在同一 GPU 批次结束后读回。原有光能断言另在关闭诊断信号的完整着色路径执行。加入全同步屏障的对照只用于二分定位。

| 首帧的正值像素数 | 重采样接收面 | 候选 M | 候选蓝通道 | 正式输出蓝通道 |
| --- | ---: | ---: | ---: | ---: |
| 原顺序 | 1457 | 1457 | 1457 | 1457 |
| 提前派发 | 1457 | 0 | 0 | 0 |
| 提前派发，每个派发前全同步 | 1457 | 1457 | 1457 | 1457 |

关闭诊断信号再跑，原顺序和全同步版通过原光能断言，提前派发原样复现硬件首帧归零。失败已缩小到候选数据的生成或可见性，重采样阶段仍读得到完整接收面。尝试 LunarG SyncVal 时，当前机器在 Vulkan 实例创建阶段返回 `ERROR_LAYER_NOT_PRESENT`。随后采用独立屏障对照。日志 `artifact/render-graph/early-candidate-probe-*` 与 `early-candidate-validation-*`。 [Khronos Vulkan 同步规范](https://docs.vulkan.org/spec/latest/chapters/synchronization.html) · [Khronos Vulkan 同步示例](https://docs.vulkan.org/guide/latest/synchronization_examples.html) · [LunarG SyncVal](https://vulkan.lunarg.com/doc/view/latest/windows/synchronization_usage.html)

下一轮读回把第四个通道换成候选追踪输出的位置深度。错误顺序下，硬件前两帧的候选位置和储样池均为零；重采样自身仍读到 1457 个有效接收面。记录确认 Vulkan 将候选识别为 RayGen，同一批次的 GPU 屏障掩码已有 Compute 和 RayGen。直射阶段与候选共读几何和灯表，各写独立输出。只在候选前加屏障无效。在夹于候选与直射之间的派发索引 2 插入常规着色器屏障，原光能断言通过。在环境或重采样前补常规着色器屏障仍失败，升级同一位置的执行范围与读写范围后通过。原排序之外的依赖仍在定位，索引对照会同时命中其他批次的相同序号，后续按具名阶段复验。记录 `early-candidate-narrow-*`。

具名阶段对照限定在这一批命令。直射前的 RayGen→Compute 纯执行屏障、对应着色器内存屏障以及 Compute→Compute 着色器内存屏障均通过。环境前的 RayGen→Compute 屏障失败。重采样前的 RayGen→Compute 执行屏障、全局着色器内存屏障、限定为位置图与储样池缓冲的资源屏障都失败，同一位置的全命令与全读写范围屏障通过。这组结果说明故障受实际执行顺序或同步范围影响。证据尚不能分辨遗漏的间接依赖与驱动行为。记录 `early-candidate-targeted-*.log`。

删除反射面后，原顺序和全同步版读到 1457 个零能量样本，重采样输出全零。提前且无间隔同步时，1457 个像素仍读到有能量的旧候选。初始两帧空白和删除后的残留与两份储样池交替时读到旧内容一致。同步对照用于查边界，不能仅凭亮度读回判定数据在哪一级缓存中滞留。

同一隔离构建的 1080p Bistro Outside Vulkan 窗口短测，ReSTIR GI、RTX 4090／621.47、硬件 OMM、六个光学事件、NRD 和 DLAA。原点 179、预热 60、计时 84、每档呈现 144 帧，关闭阶段计时和信号诊断。

| 调度 | GPU 帧时 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| 原顺序 | 15.752 | 63.48 | 16.538 | 6204.4 |
| 候选提前，直射前仅等 RayGen 执行 | 15.730 | 63.57 | 16.466 | 6193.0 |
| 候选提前，重采样前全同步 | 15.563 | 64.25 | 16.322 | 6215.2 |

两档都已通过前述小场景的光能断言。六张对应的 Bistro 移动图 RGB8 平均绝对通道差为 0.0235–0.0238，P99 为 1。延后全同步仍有 0.189 ms 的单轮收益，保留为诊断对照。重新排阶段时优先验证让候选与读取它的重采样相邻的方案，该方案可沿用已有写后读依赖。记录 `vulkan-optics-early-sync-{direct-exec,resolve-wide}-*`。

将原本相邻的候选追踪和重采样作为一组，移到几何与直射之间。图节点沿用原 GI 节点，消费相同的接收面、历史和灯光提议。渲染器继续用已有的写后读屏障，同一隔离构建的 Vulkan release 光能用例通过。Bistro 同口径整帧 15.723 → 15.696 ms，63.60 → 63.71 GPU FPS，P95 16.380 → 16.495 ms，峰值显存 6192.3 → 6207.4 MiB。三张移动帧的 RGB8 平均绝对通道差为 0.0240–0.0241，P99 为 1。均值收益 0.027 ms，P95 回退，保留正式源码的原调度。两种加屏障的方案停留在诊断副本。记录 `early-candidate-pair-first-energy.log` 和 `vulkan-optics-early-sync-pair-first-*`。

### 光学阴影查询确认全遮挡后直接返回

前述续追计数在两个姿态下每帧约有 41 万次可见性查询入口。已有普通硬件查询用 `FORCE_NON_OPAQUE` 保留出发面、发光端点及分数覆盖检查，用 `ACCEPT_FIRST_HIT_AND_END_SEARCH` 在提交完全遮挡后结束遍历。早期探针的原生不透明加重查试验开销较大，这次沿用同一遍历标志与候选流。

隔离构建的第一个候选在普通覆盖率累计为零时直接从查询函数返回，省去提交、下一次 `Proceed` 和读取提交状态。第二个候选还在读取三角形索引和重心坐标之前检查候选实例。只有材质表证明全不透明、候选实例与两端都不同、且未启用薄片透过率的候选才直接返回。沿用原光线和距离区间、灯光排除标志、端点自交规则以及裁切纹理覆盖率。用于找最近遮挡距离的阴影和 SIGMA 输入不使用该分支。两种候选只为独立光学阶段编译，未改变灯的实际概率和阴影射线预算。

Microsoft DXR 规范允许着色器结束查询并丢弃 RayQuery 状态。Khronos《Ray Traversal》说明二值查询在确认首个遮挡后如何终止。NVIDIA 的 Juha Sjoholm（2022）建议在不需要最近交点的查询中提前停止。Microsoft DirectX Shader Compiler 文档用于核对 `Abort` 在 SPIR-V 中的含义。候选直接从着色器函数返回。Tileink 独立编写两个变体，保留原几何和采样。 [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-abort) · [Khronos Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html#_ray_closest_hit_determination) · [NVIDIA RT 指南](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [DXC SPIR-V 文档](https://github.com/microsoft/DirectXShaderCompiler/blob/main/docs/SPIR-V.rst)

对照为 `5f6dc3767` 加前述光学前缀、网格灯功率积分和 ReSTIR GI 终点修复。RTX 4090／621.47，Bistro Outside 原生 1080p，移动原点 179，硬件求交、191,446 个 OMM 三角形、六个光学事件、ReSTIR GI、两路 NRD 和 DLAA。窗口预热 60 帧、计时 84 帧，再取三张姿态。DX12 确认加载 Agility 620，光学编译使用指定 DXC 1.8.2502.8。Vulkan 沿用已采纳的 GI 候选 RayGen 和连接线查询。

首轮实验无效。两个实验宏被追加在 `QUERY` 源码之后，查询函数在预处理时均未启用候选。首轮 `artifact/render-graph/{dx12,vulkan}-optics-visibility-trial-*` 只反映基线重复运行的差异。DX12 三次整帧 16.538／16.452／16.458 ms，Vulkan 三次 15.878／15.872／15.864 ms。撤销从首轮数据对候选性能和画质作出的结论。修正后把宏写到 `QUERY` 之前，隔离回放分别记录实际生成的模式。

只移动宏位置的 DX12 复跑进一步发现 Bistro 两个光学着色器的裁切特化实际为 `IndexedBlock`。这条路径已有遇到二值遮挡就返回的逻辑。第一个候选只覆盖通用浮点透过率分支，第二个候选最初也排除了二值裁切，故 `dx12-optics-visibility-placed-*` 的 16.578／16.449／16.430 ms 只算基线重复运行。第一版遮挡计数同样排除了这个分支，计数区为零不代表真实查询量为零。修正的 DX12 试验把实例预检和独立计数分别接进二值裁切，不再对 Bistro 单测本来就存在的直接返回。

| 后端与变体 | 光学首段 ms | 光学续追 ms | 整帧 ms | GPU FPS | P95 ms | 设备显存峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 原版 | 1.605 | 4.312 | 16.517 | 60.54 | 18.009 | 5710.6 |
| DX12 二值裁切实例预检 | 1.646 | 4.349 | 16.651 | 60.06 | 17.405 | 5707.6 |
| Vulkan 原版 | 1.511 | 3.926 | 15.890 | 62.93 | 16.356 | 6196.1 |
| Vulkan 二值裁切实例预检 | 1.506 | 3.901 | 15.790 | 63.33 | 16.406 | 6208.4 |

实际启用的 DX12 变体整帧均值回退不足 1%，P95 改善，按近似持平继续测 Vulkan。Vulkan 平均省 0.100 ms，续追省 0.025 ms，P95 增加 0.050 ms。两端都先跑候选、再跑原版，每档呈现 144 帧。两端合计六对移动图的 RGB8 平均绝对通道差为 0.0237–0.0249，P99 为 1。目视复查车轮、窗户和路缘，未见高光或边界有新增差异。两端及均值与 P95 的方向不一致，候选未进入生产着色器。只测了 Bistro 移动时的 ReSTIR GI 组合。记录 `{dx12,vulkan}-optics-visibility-binary-*`。

另查 Eric A. Haines 与 Donald P. Greenberg（1986）的《The Light Buffer》，以及 Andrew Pearce 与 David Jevans（1991）的《Exploiting Shadow Coherence in Ray Tracing》。两者的遮挡缓存保存几何引用，每条新射线仍要重新验证交点。这类方法有机会省掉完整遍历，但本轮仅对遍历里的候选处理计时。当前计数没有能证明相邻次级射线共享实心遮挡物的分布。用这类缓存前应先量共享率和验证成本。 [Haines 的论文记录](https://erich.realtimerendering.com/) · [Pearce 与 Jevans](https://graphicsinterface.org/wp-content/uploads/gi1991-15.pdf)

#### 次级阴影遮挡物的复用率

在隔离回放中，只保存同一次着色器调用内最后确认的完全不透明三角形。每条新查询尝试用自己的上一处遮挡物重做相交，再查同波前八个 lane 范围内第一个有记录的其他活动 lane。两种尝试用当前光线本身。实例掩码相同才尝试，排除起点和终点实例、裁切贴图和部分覆盖。三角形边界和射线区间边界留出浮点余量。这只是诊断的保守筛选。每条原始硬件查询照常运行，最终结果不使用预测。统计中只把原查询也得到全遮挡的预测视作潜在命中。统计限于光学首段和光学续追，前侧探针没参与。

采用 Pearce 与 Jevans（1991）对镜面和透明后射线相干性下降的分析作为检验动机，借鉴 Haines 与 Greenberg 保存遮挡引用的思路。Microsoft HLSL《WaveActiveBallot》和《WaveReadLaneAt》用于核对活动 lane 语义。三角形复核沿用项目里已有的光线平面与重心求交。对照 Tomas Möller、Ben Trumbore（1997）的重心求解和 Sven Woop、Carsten Benthin、Ingo Wald（2013）的边界稳健性讨论，诊断排除边缘而不导入论文代码。 [Pearce 与 Jevans](https://graphicsinterface.org/wp-content/uploads/gi1991-15.pdf) · [Haines 与 Greenberg](https://erich.realtimerendering.com/LightBuffer.pdf) · [Microsoft WaveActiveBallot](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/waveballot) · [Microsoft WaveReadLaneAt](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat) · [Möller 与 Trumbore](https://doi.org/10.1080/10867651.1997.10487468) · [Woop 等](https://jcgt.org/published/0002/01/05/)

沿用上一节软硬件与画质设置，只在 DX12 做计数。移动起点参数 179、82 各预热 60 帧、回放 24 帧，在各自末帧读回。全遮挡一栏可含裁切片，只有材质表无裁切且确认全遮挡才保存其三角形。其他线程一栏仅统计本线程候选未命中的新增有效预测。计数版带额外三角形求值、波前交换及原子累加，其帧时不用于性能结果。

| 移动原点与阶段 | 可测线段 | 全遮挡 | 记录不透明三角形 | 本线程复用 | 其他线程新增 | 合计比例 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 179 首段 | 418985 | 386434 | 354938 | 137 | 78 | 0.051% |
| 179 续追 | 410854 | 388511 | 338152 | 3754 | 2346 | 1.485% |
| 82 首段 | 420578 | 388417 | 356386 | 133 | 77 | 0.050% |
| 82 续追 | 405627 | 384182 | 334419 | 3669 | 2413 | 1.499% |

四项均未发现把硬件可见线段预测成全遮挡的样本。这只验证这两帧和当前保守筛选。结合两个阶段，每帧潜在跳过 6292–6315 条，覆盖可测线段约 0.76%。尚无对更大缓存或其他分组方式的覆盖率证据。现有两种局部复用的命中量低，不将查询状态和三角形复核加入生产路径。原始记录 `dx12-optics-blocker-counts-binary-{179,82}`。

续追约 94.6%–94.7% 的线段确认全遮挡。提前在材质响应前查可见性有机会省着色，也可能新增原来因零 BSDF 而跳过的阴影。Pharr、Jakob、Humphreys（2023）在 PBRT 第四版建议先验证非零 BSDF。项目的全路径 2 SPP 旧试验曾移动查询顺序，在两端没有稳定收益。混合光学还会在可见性之前用响应重采样面灯。若重试，需限定无需重采样且能用廉价条件保留射线数量的路径。本轮没有运行该变体。 [PBRT 4e §13.4](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [2 SPP 旧试验](bistro-multi-spp.md)

### 光学选灯在完全遮挡时跳过完整材质响应

上节约 95% 的全遮挡只代表所测次级线段。全路径 2 SPP 的旧试验曾把首段阴影搬到完整材质响应之前，两端没有稳定提速。这里检验的是不同着色器和工作负载。只在已选光源方向位于几何与着色法线同侧、具有正入射能量与漫反射通道、且既有球形面灯谓词确认不会重采样时，尝试先查可见性。跳过完整响应只发生在原有可见性结果为零时。可见样本继续求同样的镜面与漫射响应，累计光照前仍用原判定确认正贡献。跨薄片着色、球形面灯响应重采样、局部灯组和太阳光保留原顺序。没有改变选灯和几何采样、实际概率、随机数或重建预算。

Pharr、Jakob、Humphreys（PBRT 4e，2023）指出零入射、零 BSDF 样本不应发阴影线段。该约定用于设计实验中的射线计数。Juha Sjoholm（NVIDIA，2022）的指南用于权衡阴影调用前后的活跃状态与分支成本。Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz（2020）的 ReSTIR 论文仅作选样与可见性分离的背景。这里沿用 Tileink 现有球形面灯分布与重采样，全程没有改 ReSTIR。 [PBRT 4e §13.4](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [NVIDIA RT 指南](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Bitterli 等](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)

对照沿用上一节整帧设置。Bistro Outside 1080p，移动原点 179，RTX 4090／621.47，硬件求交、191,446 个 OMM 三角形，ReSTIR GI、两路 NRD 与 DLAA。基线 `5f6dc3767` 加已采用的光学前缀、带贴图灯表和 ReSTIR GI 终点修复。DX12 核对 Agility 620，光学阶段使用 DXC 1.8.2502.8。测量版预热 60 帧、计时 84 帧和读回三个姿态。另一个构建始终求完整响应并统计零响应仍查了可见性的数量，预热 60 帧后只统计 24 帧回放的末帧。计数版不用于性能判断。

首轮运行时编译没有通过。HLSL 2021 的短路 `&&` 要求标量，逐通道入射与反照率检查应使用逐分量 `and`。修正后以 `validated` 命名重跑。无帧的 `dx12-optics-vis-ahead-trial-counts` 不进入统计。 [Microsoft DirectX 开发团队，Announcing HLSL 2021](https://devblogs.microsoft.com/directx/announcing-hlsl-2021/)

| DX12 独立计数末帧 | 原可见性入口 | 提前查遮挡 | 可省完整响应 | 额外阴影线段 |
| --- | ---: | ---: | ---: | ---: |
| 光学首段 | 416971 | 377065 | 347776 | 0 |
| 光学续追 | 410728 | 339891 | 321387 | 0 |

两段合计有 669163 次正响应的样本在可见性为零时可以略过响应计算。计数版在这些样本上仍实际计算原响应，因而能核对原查询会不会执行。计数版的可见性入口总数与先前同姿态计数完全相同。这证明该帧没有新增阴影线段，不能外推为所有材质和机位均无额外查询。计数记录为 `dx12-optics-vis-ahead-validated-counts`。

第一版用两个可见性调用点。DX12 原版与候选分别为 16.328、17.006 ms，61.24、58.80 GPU FPS，P95 为 16.942、17.765 ms。首段 1.615 → 1.767 ms，续追 4.146 → 4.600 ms，设备显存峰值 5694.8 → 5699.7 MiB。三对同机位 RGB8 平均绝对通道差 0.0230–0.0232，P99 为 1，目视复核车轮和路缘。变体明确退步，按 DX12 优先规则跳过 Vulkan。进一步测试把早查和晚查都导向同一个阴影查询，保留同一分支资格，早查候选只在通过遮挡后计算响应。

共用查询版倒序先跑候选，DX12 原版与候选分别为 16.387、16.858 ms，61.02、59.32 GPU FPS，P95 为 17.064、17.503 ms。首段 1.612 → 1.711 ms，续追 4.171 → 4.476 ms，峰值显存 5696.6 → 5695.5 MiB。四档各呈现 144 帧。共用查询的三个姿态 RGB8 平均差 0.0233–0.0235，P99 为 1，车轮、挡泥板和路缘未见新增伪影。续追仍慢 0.305 ms，整帧慢 0.471 ms。跳过 Vulkan，两个候选均留在隔离副本。

按回放进程生成缓存的时间窗口定位两份光学 DXIL，提取真实 DXBC 容器并用同版 DXC 反汇编。原版两个库长 251744／267352 字节，静态 `TraceRayInline` 调用点各 11 个、`Proceed` 各 22 个。双调用版长 272984／289884 字节，调用点增至 14 和 28。共用查询版长 260644／276336 字节，两个调用点数均恢复为 11 和 22。静态 IR 只能证明重复展开存在，以及去掉重复展开后仍然退步。没有驱动机器码和硬件计数器数据，尚不能把剩余开销分到寄存器、线程分歧或调度。 [Microsoft DXIL 规范](https://github.com/microsoft/DirectXShaderCompiler/blob/main/docs/DXIL.rst) · [Microsoft DXR 功能规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html)

记录 `dx12-optics-vis-ahead-validated-*`、`dx12-optics-vis-ahead-shared-call-*` 和 `vis-ahead-dxil`。没有改生产版本的阴影或光学着色。

### ReSTIR GI 新候选交错生成

Ouyang、Liu、Kettunen、Pharr、Pantaleoni（2021）的 ReSTIR GI 在屏幕空间复用间接路径，论文展示的是每像素每帧一个新样本。NVIDIA RTXDI 3.2 的 GI 参数与储样池索引支持棋盘格。Tileink 当前的候选和合成都是全分辨率。本实验独立调整新候选生成时机，保留全分辨率储样池和 GI 合成。继续调用外置 NVIDIA SDK 的时空重采样，未复制 SDK 源码，也未开启 SDK 的紧凑棋盘格索引。 [ReSTIR GI 2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI 3.2 代码与指引](https://github.com/NVIDIA-RTX/RTXDI/tree/v3.2.0) · [RTXDI GI Shader API](https://raw.githubusercontent.com/NVIDIA-RTX/RTXDI/main/Doc/ShaderAPI-RestirGI.md)

首次运行、无历史、历史失效、当前与重投影接收面的材质或几何不匹配、历史记录没有正贡献或已到寿命上限时照常生成新候选。其他像素只在交错的相位省掉该次新样本。暂缓候选用空储样池和哨兵年龄传递，进入 SDK 之前清掉哨兵，`M` 仍为零。原本抽到零辐射的有效新样本走原来的计数逻辑。若当帧时空重采样无有效辐射或输出端可见性失败，再用当前像素原随机序列补追。无新增跨帧资源，保持原随机维度、候选反弹预算和重建档。分辨率不变，但部分像素隔帧依赖历史，可能增加运动误差。此变体需要画面和移动测试裁决。

沿用前述 Bistro Outside 移动回放，1080p、RTX 4090／621.47，硬件求交、191446 个 OMM 三角形、六个光学事件、ReSTIR GI、两路 NRD、DLAA。移动原点 179，预热 60 帧、计时 84 帧、读回三个时间点。DX12 使用 Agility 620 与普通 DXC 1.8.2502.8。基线 `5f6dc3767` 加已采用的 GI 端点、带贴图灯表与光学前缀优化。

DX12 第一组候选追踪 3.155 → 2.916 ms，重采样与补追 0.895 → 1.126 ms，合计只省 0.008 ms。整帧 16.596 → 16.452 ms，60.25 → 60.78 GPU FPS，P95 17.288 → 17.134 ms，峰值显存 5697.6 → 5686.5 MiB。单组整帧变化近似持平，继续查 Vulkan。三对图的 RGB8 平均差 0.5959–0.5968，P99 为 4。照常追踪的光路本身未变，来自历史与新候选的混合不同。

另试在完整 8×8 组内，把两种棋盘相位排到两半 lane。边缘不完整的组保留原坐标。每个像素仍用实际坐标生成随机数、读取接收面并写回自己的储样池，分组与原交错版使用同一采样条件。Laine、Karras、Aila（2013）以及 NVIDIA CUDA Best Practices 对波前分歧的讨论用于设计这个独立置换。参考资料仅推导分组动机，是否对应实际波前以运行时开销衡量。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [CUDA Best Practices，Control Flow](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/index.html#control-flow)

隔离计数版把合成 GI 暂时替换成暂缓、补追和有效接收面三通道，真实储样池照常更新。独立读回原点 179 的第 83 帧，得到有效接收像素 1818933 个，暂缓 400614 个，补追 12580 个，净少 388034 个候选（21.33%）。这是候选数，不能直接换算成硬件相交次数。计数版不做画质与帧时判断。CPU 检查 800 组宽、高和相位组合，覆盖奇数尺寸及不完整小块，每个像素映射恰好一次，完整小块的两半相位分组正确。记录 `dx12-optics-gi-interleave-grouped-counts`。

8×8 分组版倒序测试，DX12 候选 3.100 → 3.193 ms，重采样与补追 0.897 → 1.139 ms，整帧 16.464 → 16.898 ms，60.74 → 59.18 GPU FPS，P95 17.170 → 17.719 ms，峰值 5696.8 → 5686.6 MiB。与同样交错的未分组版本相比，三对图的全图 RGB8 平均差 0.0255–0.0258，P99 为 1。与全候选基线相比平均差 0.5959–0.5968，P99 为 4。DX12 回退后跳过 Vulkan 分组版。两种排列只改变同一帧的调度，画面统计与同采样的一致性相符。记录 `dx12-optics-gi-interleave-grouped-{0,2}`。

Vulkan 保留既有候选 RayGen，未分组交错版的候选阶段 3.048 → 2.777 ms，重采样及补追 0.848 → 1.087 ms，二者合计只省 0.032 ms。整帧 15.871 → 15.768 ms，63.01 → 63.42 GPU FPS，P95 16.441 → 16.417 ms，峰值显存 6205.9 → 6201.4 MiB。两端性能回放均呈现 144 帧。Vulkan 的三对图 RGB8 平均差 0.6020–0.6027，P99 为 4。目视比较相同的脚踏、车轮、橱窗及路缘，窗内和路面有轻微亮度变化。DX12 三张整图候选相对基线的有符号 RGB8 通道均值为 +0.2675 至 +0.2689。未采用两种交错候选。整帧收益和目标阶段差值都很小，画面仍受减少新样本影响。记录 `{dx12,vulkan}-optics-gi-interleave-trial-*`。后续若拆分补追，需要单独验证让少量失败像素在稀疏队列中执行能否去掉重采样的成本，同时保持清除历史和当前可见性的约束。

DX12 的 47×31 两平面用例 `hybrid_restir_gi_keeps_indirect_energy_and_forgets_deleted_surfaces` 在全候选和未分组交错下分别单线程 Release 通过。场景覆盖初次见到接收面、间接光强度和删除反射面后的历史清除。此用例不代表 Bistro 运动画质完全一致。记录 `gi-interleave-energy-{baseline,interleave}.log`。

#### 将少量失败样本交给间接补追队列

以上次计数的 12580 次补追为动机，继续使用同一未分组交错规则。在隔离副本把补追从全分辨率重采样移出。候选阶段初始化队列和三维派发参数。重采样发现当前像素需要补追时，一次波前原子分配写入紧凑像素列表。独立计算阶段使用 GPU 生成的尺寸间接派发。完成后写回当前同一储样池和 GI 输出的对应像素。原随机种子、光路和最终可见性条件保留。与全候选基线的采样区别来自轮换候选，与前一轮内联补追的候选决策相同。

队列和派发参数用两个暂存缓冲。DX12 和 Vulkan 继续使用 Tileink 已有的间接计算派发和资源依赖。候选阶段是初始化者，重采样只写当前队列，补追只读取该队列。补追消费既有输出资源句柄，保留未入队像素。队列保留半屏上界，按 4096 个工作组一行派发并检查末组边界。CPU 检验了 2178 组尺寸和相位的容量，以及 1011 组任务数的派发覆盖，包含空队列、工作组边界和超过一行的派发。首次 Rust 构建因在常量资源表中读取实验开关失败，已改为在构建着色器布局时添加可选资源。

首次运行时编译因局部变量使用 HLSL 保留字 `linear` 失败。改名后 DXIL 校验又发现补追声明了编译器会移除的可写历史位置纹理。去掉补追不使用的上一帧 G-buffer 和历史位置绑定，只读当前接收面。两次启动均未得有效帧时，日志为 `dx12-optics-gi-refill-{trial,verified}-2`。正式测试以 `wired` 命名。参数原子更新只在新任务跨过工作组边界时进行，额外验证 58 组不同时序的预约和派发参数最大值更新。

参考 Samuli Laine、Tero Karras、Timo Aila（2013）的波前队列与跨阶段活跃状态。Microsoft DirectX 团队和 Khronos Vulkan 工作组的间接派发规范用于核对派发参数和缓冲使用约定。Microsoft HLSL 的波前前缀计数与原子最大值说明用于核对紧凑分配和维度更新。Tileink 独立接入已有后端调用与间接参数布局，未复用论文源代码。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Microsoft ExecuteIndirect](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-executeindirect) · [Khronos vkCmdDispatchIndirect](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdDispatchIndirect.html) · [HLSL WavePrefixCountBits](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/waveprefixcountbytes) · [HLSL InterlockedMax](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/sm5-object-rwbyteaddressbuffer-interlockedmax)

RTX 4090／621.47，Bistro Outside 原生 1080p，移动起点 179，历史、NRD、DLAA、硬件求交、OMM 和间接光反弹数沿用上一节。基线 `5f6dc3767` 加已有光学、网格灯和 ReSTIR GI 修复，120 FPS 不变。预热 60、计时 84 帧并另取三个姿态。DX12 Agility 620，DXC 1.8.2502.8。DX12 先测 GPU 队列，再测内联补追，最后测全部候选。Vulkan 对照反向次序并保留既有候选 RayGen。

| 后端和模式 | 候选 ms | 重采样 ms | 队列补追 ms | GI 合计 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 全候选 | 3.169 | 0.872 | 0 | 4.041 | 60.43 | 17.322 | 5696.6 |
| DX12 交错及内联补追 | 2.925 | 1.147 | 0 | 4.072 | 60.55 | 17.251 | 5696.6 |
| DX12 交错及间接补追 | 2.935 | 0.838 | 0.154 | 3.927 | 60.88 | 17.714 | 5708.3 |
| Vulkan 全候选 | 3.066 | 0.808 | 0 | 3.874 | 63.05 | 16.511 | 6203.5 |
| Vulkan 交错及内联补追 | 2.814 | 1.091 | 0 | 3.905 | 62.64 | 16.790 | 6201.4 |
| Vulkan 交错及间接补追 | 2.813 | 0.795 | 0.174 | 3.781 | 63.35 | 16.416 | 6223.0 |

DX12 交错队列相对内联的整帧均值 16.516 → 16.426 ms，GI 阶段合计少 0.145 ms。队列运行最慢的五帧在同一轨迹索引上比内联版的光学续追平均多 1.755 ms，重采样少 0.372 ms，单独补追平均 0.160 ms。这批整帧尾部变慢主要出现于光学续追的计时，但无法单凭一轮回放确认是后端调度波动，还是阶段改动影响了后续负载。DX12 均值近似持平，继续测 Vulkan。

三张 DX12 对位图中，内联与队列的 RGB8 平均差为 0.0234–0.0236，P99 为 1。每帧有 5–9 个像素的某通道差超过 32，最大差在机器人旁饱和蓝光边缘。重复运行内联版也在相同区域出现 5–6 个差超过 32 的像素。比较局部未看到新增结构，逐像素极值仍不稳定。记录 `dx12-gi-refill-outlier-detail.png`，三列分别为本轮内联、队列、上轮内联。

Vulkan 相对内联的整帧均值 15.964 → 15.786 ms，GI 合计少 0.124 ms。相比全候选的真实整帧收益仅 0.074 ms，DX12 同口径为 0.122 ms。Vulkan 三张对位画面内联与队列的 RGB8 平均差为 0.02429–0.02432，P99 为 1。复查两端车轮、路面和窗户，队列没有造成新的轮廓差异。和全候选相比，两端交错仍保留 P99 为 4 的颜色变化。拆分本身有阶段收益，相对生产候选策略的提升低于 1%，新增两个暂存缓冲，且 DX12 尾部不稳定。两个变体保留在隔离副本。对照图为 `{dx12,vulkan}-gi-refill-wire-comparison.png`，从左至右为全候选、内联、间接。所有回放的帧时和日志见 `{dx12,vulkan}-optics-gi-refill-wired-*`。

隔离副本的 DX12 Release 测试 `hybrid_restir_gi_keeps_indirect_energy_and_forgets_deleted_surfaces` 通过，使用 47 × 31 移动物体及删除反射面的场景，验证间接光能量和历史清除。`reference_trace` 的 Release Clippy 完成，仍有三个既有警告。隔离副本的全量格式检查仍报告既有格式差异。

前轮复查使用上述回放三组同姿态，裁取挡泥板、轮毂和邻近路面 `[966,1090) × [738,938)`。全候选与队列版的平均 RGB8 绝对通道差为 DX12 0.807–0.812、Vulkan 0.766–0.779，最大差 12／255。两端和前后的挡泥板黄高光、轮圈边缘绿光均可见，未见新亮点或轮廓变化。对照为 `artifact/render-graph/bistro-front-wheel-refill.png`。旧的同机位全路径对照中也有这些部位的彩色反光，混合的亮区更宽。当前只复核三个姿态，未用这些图判断完整运动轨迹上的闪烁，也没有这些姿态的 Cycles 真值。沿用 NVIDIA NRD 团队的 v4.18.0 集成说明核对分层读回含义，未因本次观察判定镜面引导有误或调整 SDK。 [NVIDIA NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md)

### 球面三角形灯在可见性之后读取发光

前述两段移动计数中，约 95% 的光学续追连接确认全遮挡。这里验证只在连接能贡献照明时读取灯面 UV、覆盖率和发光贴图。旧的[面积回退试验](#像素-gi-模式下的光学选灯工作)是在评价投影密度之后读贴图，这次验证的是遮挡后才求值，同时先限定在成功进入立体角采样的三角形，避免把两个改动叠加。

隔离回放沿用灯号、随机维度、位置、立体角 PDF 和灯面实例／三角形端点。先用不依赖灯纹理的接收面响应确认可能有贡献，再求正常透过率。通过可见性后，按原重心坐标及材质查询实际 RGB，保留原来的响应和采样权重乘法。首版面积回退、参与选择的 RIS 候选、球灯重采样和方向光仍用已有路径。贴图或覆盖率为零的发光样本可能原本不会追阴影，所以可见性查询次数单独核对。候选没有引入图像、跨帧历史或新的光路预算。

参考 Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）的 PBRT 4e《Area Lights》和《A Better Path Tracer》，核对灯面发光、散射与可见性的乘积及发光贴图语义。照明取样仍沿用 D86，候选只独立调整 Tileink 的读取顺序。Evgeny Makarov（NVIDIA，2023）用于核对二次命中的材质数据成本，Juha Sjoholm（NVIDIA，2022）与 Louis Bavoil（NVIDIA，2025）用于核对控制流、访存与光追状态的代价。查阅 Müller 等（2021）与 NVIDIA RTXGI、SHaRC 的资料后，复查前三种漫反射 GI 共享着色器里跳过高光求值的旧试验，已有 DX12 结果，因此这轮不重复。 [PBRT Area Lights](https://pbr-book.org/4ed/Light_Sources/Area_Lights) · [PBRT A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Müller 等](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [RTXGI](https://github.com/NVIDIA-RTX/RTXGI) · [SHaRC](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)

基线为 `5f6dc3767` 加已采用的光学前缀、网格灯功率和 ReSTIR GI 终点修复。RTX 4090／621.47，原生 1080p Bistro Outside、同一移动起点 179，原曝光、硬件求交、191,446 个 OMM 三角形、六个光学事件、ReSTIR GI 全新候选、两路 NRD、DLAA。每档 60 帧预热、84 帧计时和三个对位姿态，两端确认呈现 144 帧。DX12 实际加载 Agility 620，两段光学 DXIL 的编译信息均为 1.8.2502.8。Vulkan 沿用已有候选 RayGen。DX12 先跑原版，Vulkan 反序。

| 后端与候选 | 光学首段 ms | 续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 立体角 | 1.619 → 1.644 | 4.374 → 4.341 | 16.682 → 16.652 | 59.94 → 60.05 | 18.292 → 17.411 | 5686.9 → 5697.9 |
| Vulkan 立体角 | 1.495 → 1.525 | 3.971 → 3.939 | 15.860 → 15.913 | 63.05 → 62.84 | 16.305 → 16.449 | 6204.2 → 6211.2 |
| DX12 立体角加面积回退，共用查询 | 1.612 → 1.758 | 4.204 → 4.712 | 16.470 → 17.115 | 60.72 → 58.43 | 17.350 → 18.686 | 5696.5 → 5696.4 |

两端首段和续追合计分别少 0.008 和 0.002 ms。六对画面的 RGB8 平均绝对通道差为 0.0236–0.0243，P99 均为 1。目视对照了挡泥板、轮下地面与橱窗，现有前轮高光形状未变。原始运行、反汇编和裁图在 `artifact/render-graph/{dx12,vulkan}-optics-emission-after-vis-*` 与 `optics-emission-after-vis-dxil/`。从本轮缓存提取的 DXIL 里，两段着色器的静态 inline 求交调用点均从 11 增至 14，容器大小分别从 252,052、267,780 字节变为 290,816、307,364。静态调用点不是运行时射线计数。

DX12 单独用 60+24 帧取末帧计数。首段／续追实际进入这个分支 958／627 次，分别仅占所有选灯入口的 0.17%／0.10%。延后读取有贡献时执行发光求值 77／55 次，潜在少 881／572 次。启用候选的可见性入口分别为 655／416 次，对同一批输入按原发光后判零计算为 652／414 次。插桩路径故意额外求值原发光以验证这个差值，计时没有纳入性能表。原始计数为 `artifact/render-graph/dx12-optics-emission-after-vis-counts-179/log.txt`。

因此第二版共用同一处可见性调用，并覆盖既有面积回退，检验更大覆盖范围能否改变取舍。保留原面积样点、法线朝向、PDF、端点与发光，只把重心坐标和待求值标记保留到可见性之后。

DX12 共用查询版按候选先跑，两档各呈现 144 帧。缓存 DXIL 确认仍为 1.8.2502.8，静态 inline 求交调用点回到每段 11 个，容器仍为 289,804、306,564 字节。即便共用查询，光学首段和续追分别增加 0.146 和 0.508 ms，整帧增加 0.645 ms。按 DX12 结果跳过这一版的 Vulkan。三对移动姿态的 RGB8 平均绝对通道差为 0.0234，P99 为 1。检查了前轮、路缘和橱窗，对照图为 `artifact/render-graph/dx12-optics-emission-after-vis-shared-comparison.png`。代码和诊断留在隔离副本。

共用查询版按相同机位另取一个插桩末帧。首段／续追符合延后条件的面积与立体角样本分别为 118,614／119,942，最终仍需发光求值 10,371／7,761 次，合计少 220,424 次灯面求值。已知参与对比的是实际调用，不代表每次都读取了贴图，纯色或无裁切灯面可以较早结束。新增可见性入口 7,666／7,263，合计 14,929 次，相对原两段所有可见性入口增加约 1.8%。这是函数调用数，其中可能提前返回或经过多个界面，不能当作额外完整光路数或硬件遍历次数。额外查询已计入测得的总帧时间，未测到硬件活跃状态或分支计数，不能断言全由新增查询造成。两版都保留原生产路径。原始插桩为 `artifact/render-graph/dx12-optics-emission-after-vis-counts-shared-179/log.txt`。隔离回放的 DX12 Release Clippy 完成，有三个已有警告。全量格式检查报告旧实验文件的格式差异。未上线渲染改动，验证范围是 Bistro 同轨迹、ReSTIR GI 与三个对位画面。

### NRC 查询光线与训练光线分别派发

现有 NRC 每个 8×8 像素格从固定哈希中选一个训练坐标。缓存预热后，符合条件的普通像素在首个间接漫射命中停止并记录查询，训练像素和仍需完整估计的普通像素继续求光照。旧的 RayGen 对照只更换入口，混排训练与查询的状态没有拆开。本实验在隔离回放中测试稀疏训练调度，保持官方桥的训练和预测步骤。

缓存达到 16 个已完成的训练帧后，全分辨率查询派发跳过原有训练坐标。额外派发按 `ceil(width / 8) × ceil(height / 8)` 执行，每格在同一个坐标用原种子走完整路径。它与查询写入同一张光照和记录纹理的互斥区域，两者完成后才提交 SDK。普通不符合缓存条件时仍在查询派发跑原追踪回退。预热继续使用原混排入口。完整 8×8 格的余数可用整数位掩码，边缘格仍用原除余。CPU 核验 896,625 个训练坐标，涵盖 533 种尺寸、跨训练边界的帧号、尾格和 32 位帧号环绕，原版与两个派发的训练坐标一致。

参考 Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller（2021）的 NRC 在线训练及短查询路径，NVIDIA RTXGI 的《NRC Guide》用于核对稀疏训练、全分辨率查询、输出记录和顺序。Samuli Laine、Tero Karras、Timo Aila（2013）的波前调度用于分析在同一 wave 混合不同长度工作时的成本。Tileink 独立拆分自己的追踪代码，使用已有的 SDK 运行库、采样资格、训练目标、轮次和反弹预算。 [Müller 等](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [NVIDIA RTXGI NRC Guide](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)

第一次 DX12 窗口测量中，查询派发省约 0.076 ms，独立训练派发增加 0.168 ms。整帧增加 0.202 ms，P95 增加 0.524 ms。两个编译出的计算着色器各约 71.9 KB，与原版同量级。非训练像素的未命中缓存回退仍保留长路径代码。这个结果不足以衡量每个阶段的真实 wave 利用率。独立派发有额外开销且 GPU 帧时上升，跳过这个版本的 Vulkan。

为区分额外派发开销与混排影响，第二个隔离候选在一次派发内重排。每个完整 64×64 像素区域由 64 个 8×8 组组成。第一个计算组处理 64 个原有训练像素，其余组只把被移走的训练位置替换为首组对应的非训练像素。区域不足 64×64 时用原映射。CPU 对 726 组尺寸与帧号组合、3,119,046 个像素指派检查了无重复、无遗漏、训练成员相同。两个候选都保留像素坐标作为随机种子。Louis Bavoil（NVIDIA，2020）的线程组重映射文章用于评估空间局部性，Microsoft HLSL 的 `numthreads` 约定用于确定计算组边界。64 组互换是 Tileink 独立实现。RayGen 波前与计算组的调度不等价，任何 Vulkan 帧时另行测量。 [Bavoil](https://developer.nvidia.com/blog/optimizing-compute-shaders-for-l2-locality-using-thread-group-id-swizzling/) · [Microsoft HLSL](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/sm5-attributes-numthreads)

RTX 4090／621.47，`5f6dc3767` 加已有 NRC 合并材质命中读取和发光灯表修复。Bistro Outside 原生 1080p，移动起点 179，同曝光、六个光学事件、硬件求交、191,446 个 OMM 三角形、实际 NRC 2 次反弹、两路 NRD 和 DLAA。每档预热 60 帧、计时 84 帧，另取三个对位画面。DX12 加载 Agility 620，缓存 DXIL 核验 NRC 入口为 DXC 1.8.2502.8 和 8×8 计算组。首版原版先跑，组内重排版候选先跑。NRC 两种方案均调用本机官方运行库，日志确认 `nrc: true`。

| 后端与方案 | NRC 追踪合计 ms | SDK 更新及查询 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 独立训练派发 | 1.744 → 1.836 | 0.989 → 1.011 | 15.238 → 15.440 | 65.63 → 64.77 | 15.973 → 16.498 | 5844.5 → 5855.0 |
| DX12 组内重排 | 1.731 → 1.755 | 1.013 → 1.005 | 15.348 → 15.303 | 65.16 → 65.35 | 16.306 → 16.399 | 5854.3 → 5853.3 |
| Vulkan 组内重排 | 1.862 → 1.861 | 0.979 → 0.999 | 15.059 → 15.107 | 66.41 → 66.19 | 16.094 → 15.647 | 6411.5 → 6420.2 |

DX12 的独立派发与组内重排分别捕获三个移动姿态。前者相对各自基线的 RGB8 平均绝对通道差约 0.222–0.226，P99 为 2，所取帧整体略亮约 0.18 级。后者平均绝对差约 0.152，P99 为 1，与两次原版独立回放的 0.158–0.160 相近。对照了橱窗、挡泥板和路缘。原始与裁图为 `artifact/render-graph/dx12-nrc-split-training-{trial,grouped}-*`。DX12 组内重排的整帧均值差约 0.045 ms，追踪变慢约 0.024 ms，整帧近似持平，继续检查 Vulkan。

Vulkan 先跑原版，从两次实测的缓存 SPIR-V 核对 NRC 追踪入口均为 `RayGenerationKHR`。整帧均值增加 0.048 ms，P95 减少 0.447 ms，直接改动的 NRC 追踪阶段差 0.001 ms。三个姿态的 RGB8 平均绝对通道差 0.102–0.103，P99 为 1，在橱窗、车轮和路缘未见新增结构差异。六组运行都完成 144 次窗口呈现。两种方案均留在隔离副本。稳定收益的证据不足，三个采样姿态不覆盖所有运动帧。Vulkan 原始运行及裁图为 `artifact/render-graph/vulkan-nrc-split-training-grouped-*`。Release Clippy 完成，保留三个已知实验警告。隔离副本的格式检查仍报告既有差异。 [Khronos SPIR-V 执行模型枚举](https://raw.githubusercontent.com/KhronosGroup/SPIRV-Headers/main/include/spirv/unified1/spirv.hpp)

同一 DX12 组内重排基线的 NRC 追踪、SDK、输出整理合计 2.794 ms，其中 SDK 为 1.013 ms。全帧均值 15.348 ms 中，光学续追为 4.320 ms，直接光为 1.718 ms。仅从均值扣掉整套 NRC 仍约 12.554 ms。这个预算差是静态相减，不能预测关闭 NRC 后的 GPU 帧时。120 FPS 仍需缩小其他阶段的工作量。

### 合成直接输出外部抗锯齿输入

原管线先合成全分辨率 RGBA32F 线性 HDR，再用独立着色器读回 HDR 与接收面，写出外部重建使用的 FP16 HDR、深度和运动矢量。实验在 Beauty 视图且外部重建会话实际可用时，复用同一合成和引导函数直接写三个现有输入。外部会话仍由同一 SDK 调用一次，结果仍通过原线性输出阶段。保留天空运动、设备深度、相机抖动、虚拟镜像选择及半精度截断。TSR、关闭抗锯齿、程序材质、诊断视图及分层读回沿用原路径。

源 RGBA32F 的一次写和一次读在 1920×1080 名义上各为 31.64 MiB，总计 63.28 MiB。这个数是资源访问大小，不能当成显存总线流量。本轮保留原来的临时纹理分配以便复用现有回退，差异来自少一次派发和这张纹理的读写。阶段计时另标出引导打包、外部 SDK 和结果整理。

NVIDIA Streamline 团队的《DLSS Programming Guide》（main）用于核对输入输出与资源有效期，Jiho Choi（NVIDIA，2021）的《Advanced API Performance: Barriers》用于衡量仅保留必要的资源依赖，Khronos Vulkan Guide 的《Synchronization Examples》用于核对写完后读的阶段与访问语义。合并由 Tileink 独立实现，保持现有后端同步机制。首轮启动在 HLSL 引导提取函数把保留字 `linear` 当作参数名，未产出可用帧。改名后保留错误日志，再跑同配置。 [Streamline DLSS](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS.md) · [Choi](https://developer.nvidia.com/blog/advanced-api-performance-barriers/) · [Khronos Vulkan Guide](https://docs.vulkan.org/guide/latest/synchronization_examples.html)

在 `5f6dc3767` 加已采用的光学、网格灯和 ReSTIR GI 终点修复上做窗口测量。RTX 4090／621.47，Bistro Outside 原生 1080p，移动起点 179、同曝光，硬件求交、191,446 个 OMM 三角形、六个光学事件和既有 ReSTIR GI、两路 NRD 与 DLAA。每档预热 60 帧、计时 84 帧、实际呈现 144 帧，计时后读取三个同姿态 PNG。DX12 先跑原版，加载 Agility 620，从帧中生成的引导 DXIL 核对编译器 1.8.2502.8。Vulkan 倒序，沿用候选 RayGen。

| 后端 | 合成和引导 ms | DLAA SDK ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 0.626 → 0.516 | 0.428 → 0.453 | 16.536 → 16.351 | 60.48 → 61.16 | 17.484 → 17.093 | 5696.4 → 5694.6 |
| Vulkan | 0.671 → 0.544 | 0.438 → 0.435 | 15.981 → 15.760 | 62.58 → 63.45 | 16.848 → 16.277 | 6196.3 → 6196.3 |

DX12 与 Vulkan 的合并阶段各省约 0.110／0.127 ms，整帧分别省 0.184／0.221 ms，单轮的其余差值不能归给合并。两端六对图的整图 RGB8 平均绝对通道差 0.0235–0.0239、P99 为 1，前轮、路缘、橱窗没有可见结构变化。原始帧及裁图区为 `artifact/render-graph/{dx12,vulkan}-compose-guides-restir-corrected-*`。这不是 120 FPS 验收，静止、其他 GI 的时长及 Lumenfold 本轮没有测。融合逻辑与 GI 实现无关，实际窗口计时仅验证 ReSTIR GI。

再单独比较前轮 `[966,1090) × [738,938)`。三对姿态的 RGB8 平均绝对通道差为 DX12 0.0164–0.0168、Vulkan 0.0159–0.0163，两端最大差 3／255。挡泥板和轮圈高光的形状在对照中一致。既有同机位全路径对照仍显示混合版的挡泥板黄色亮区较宽，轮毂细节较软。合并前后保留了这项差异。完整运动中是否闪烁及反光范围的参考真值仍待确认。

合并实现已接入重建分支。Release 着色器测试覆盖两种 G-Buffer 布局、有无镜面降噪和有无虚像引导，每项生成 DXIL 与 SPIR-V。隔离回放分四次跑 `mirror_object_end`、`double_shell`，两端均实用 NRD 和 DLAA，原生 1080p 的优化前后 PNG 像素逐一相等。DX12 缓存反汇编确认原引导打包与融合入口均使用了虚像运动矢量。对照图 `artifact/render-graph/compose-guides-fixtures-both.png` 每行依次为基线、合并版和已有 Cycles 图。格式检查和 Release Clippy 通过，Clippy 仍有现有分支的 21 项警告。

### 光学续追只常驻栈顶折射率

上一轮开启合成与外部重建输入融合的 Bistro 窗口，DX12 光学续追为 4.241 ms，依然是最大的单项，随后是 ReSTIR GI 候选 3.137 ms。此前的薄片特化及失败重放、独立回退队列和首命中复用都没有在这条热路径上产生稳定的大收益。本次从实际介质状态入手。原续追的八组实例号和折射率在命中、采样光源和可见性查询之间保留。场景无色散、无程序材质时，非顶层介质的 IOR 可由实例查原材质行。

隔离候选让最近实例固定在零号槽，保留全部八个 32 位实例号和一个 FP32 当前 IOR。相机初始栈按原优先级反向铺到新布局。进入时压入实例和 IOR，离开栈顶时读取外层介质，离开埋在内部的体积时维持当前介质。相对 IOR 的界面法则与真实包围介质各自保留。任意光线数量、阴影查询和光路预算沿用原版。候选仅用于硬件光学续追，原入口负责色散、程序材质和软件求交。实例和 IOR 数组逻辑存活数据由 64 字节降为 36 字节，额外界面变量单独计算，编译器的实际寄存器及溢出待测。CPU 对拍 1,296,000 次边界和栈转移，覆盖重复实例、满栈、埋层退出、表面未穿过及相机内外，并单独验证相对 IOR 退出时包围介质保持正确。代码、对拍和计时留在 `artifact/render-graph`。

Louis Bavoil（NVIDIA，2025）关于减少跨光线活跃状态的报告与 Juha Sjoholm（NVIDIA，2022）的 RTX 最佳实践用于选取状态压缩方向。Pharr、Jakob、Humphreys 的《Physically Based Rendering》第四版（2023）《Media》用于核对界面内外介质归属。Laine、Karras、Aila（2013）的波前路径追踪用于回顾先前已验证的派发拆分及其存活状态权衡。Daniel Wright、Krzysztof Narkowicz（Epic Games，2022）的 Lumen 技术介绍提供了将命中着色移入缓存的替代架构，用作设计对照。Tileink 基于本仓库已有全路径 #318 的实例栈布局独立适配，另外常驻当前 IOR 以保留薄片和空栈的廉价访问。 [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [PBRT 4e Media](https://www.pbr-book.org/4ed/Volume_Scattering/Media) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Wright、Narkowicz](https://www.unrealengine.com/tech-blog/unreal-engine-5-goes-all-in-on-dynamic-global-illumination-with-lumen) · [Tileink #318](bistro-rtxpt.md)

窗口回放基于 `5f6dc3767` 加同一组已采用的光学、网格灯和 ReSTIR GI 修正及合成融合。Bistro Outside，RTX 4090／621.47，原生 1080p，轨迹起点 179，同曝光、191,446 个 OMM 三角形、六个光学事件、ReSTIR GI、两路 NRD 和 DLAA。每档预热 60 帧、计时 84 帧，连贯呈现 144 帧，计时后取三个对位姿态。DX12 实际加载 Agility 620。从这两档运行生成的 DXIL 确认续追由 DXC 1.8.2502.8 编译。续追容器 267,780 → 265,888 字节，两者各有 11 个静态 inline 求交调用点。IR 中 `[8 x float]` 局部数组声明从 7 个变为 0，`[8 x i32]` 从 6 个变为 2。该统计是编译后的中间表示，未取得机器寄存器、溢出或实际射线数量。

| 后端和顺序 | 续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先 | 4.261 → 4.198 | 16.420 → 16.307 | 60.90 → 61.32 | 17.426 → 17.318 | 5698.7 → 5682.6 |
| DX12 候选先 | 4.278 → 4.143 | 16.382 → 16.153 | 61.04 → 61.91 | 17.239 → 16.814 | 5695.8 → 5684.2 |
| Vulkan 候选先 | 3.903 → 3.827 | 15.632 → 15.599 | 63.97 → 64.11 | 16.322 → 16.186 | 6190.6 → 6190.2 |

三轮的续追均减少 0.063–0.134 ms，帧时收益随其余阶段波动。两端九对画面的 RGB8 平均绝对通道差 0.0230–0.0240，P99 均为 1。对照检查前轮、玻璃窗和地面，仍可看到已有的反光，未见新增可见结构差异。这轮没有测试完整运动中的时序闪烁。逐帧与计时记录在 `artifact/render-graph/{dx12,vulkan}-compact-optical-media-restir-*`，首轮 DXIL 在 `compact-optical-media-dxil/`。整帧还需约 7.3–7.8 ms 才能达到 120 FPS，本轮只运行替代 GI 里的 ReSTIR GI。

实现接入重建分支的硬件光学续追特化。正式 Release 单测确认普通玻璃启用紧凑布局，色散和软件求交各走原布局，所选模式均编译为 DXIL 与 SPIR-V。首次单测配置没有创建材质着色所需的网格绑定，在 HLSL 编译前失败。修正测试布局后通过。格式检查、工作树差异检查与 DX12 Release Clippy 通过，Clippy 仍有该分支已有的 21 项警告。生产与回放的介质着色器源文件哈希相同。

DX12 和 Vulkan 各自运行优化前后的 Release `double_shell` 与 `water_entry_submerged`，检查嵌套玻璃和相机穿进含水介质。两端每组两个原生 1080p PNG 均逐像素相同，对固定 Cycles 图的误差一致。实际运行使用硬件求交、NRD、DLAA。对照图 `artifact/render-graph/compact-media-fixtures-both.png` 前两行是 DX12，后两行是 Vulkan，每行从左至右为基线、候选和已有的 Cycles 参考。

### ReSTIR GI 按吞吐量概率续追第二段

完整候选至少需要第一个接收面的方向采样、求交与直接光。既有一段诊断在 DX12 省约 1.48 ms 候选时间，店内和地面 RGB8 可见变暗。本次在隔离回放中保留第一段。准备第二段时，令存活概率等于当前 RGB 吞吐量最大分量限制在 0.5 至 1，独立抽一次。存活时照旧生成下一段方向与光样本，第二段的吞吐量乘以概率的倒数。终止时保留已经估计的第一段照明、实际候选 PDF、位置和储样池样本计数。只有一个额外概率决策，后续反弹预算仍由原设置决定。保留相同的第一段、候选入口、灯池、直接光、时空重采样、历史和两路 NRD。补偿倍数上限为 2，用于限制直接路径样本在进入储样池前的增幅。

独立抽样保留了给定路径前缀的后缀期望。时空储样池、有损打包和显示重建后的结果需要实测。尤其要检查随时间变化的方差、暖色路缘和低照度。Pharr、Jakob、Humphreys（PBRT 4e，2023）《Improving Efficiency》和《A Better Path Tracer》用于核对期望及吞吐量轮盘。Ouyang、Liu、Kettunen、Pharr、Pantaleoni（2021）及 NVIDIA RTXDI《ReSTIR GI》用于核对候选和重采样的分工。NVIDIA RTXGI《NrcGuide》用于区分 NRC 训练后缀的连续性要求。Rath、Grittmann、Herholz、Weier、Slusallek（2022）的 EARS 用作方差和成本的背景参考。本次采用 Tileink 独立实现的一次有界轮盘，现有 ReSTIR GI 继续使用外部 RTXDI API。 [PBRT 概率补偿](https://www.pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [PBRT 路径追踪](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [ReSTIR GI 论文](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [NRC 指南](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md) · [Rath 等](https://gfx.cs.uni-sb.de/publications/rath-sig2022.html)

基线 `5f6dc3767` 加已采用的 GI 端点、网格灯功率、光学前缀、合成融合和介质布局优化。Bistro Outside 窗口原生 1920×1080，RTX 4090／621.47，轨迹起点 179，固定曝光 4.238182，191,446 个 OMM 三角形，六个光学事件、两段间接光、两路 NRD 和 DLAA。每档预热 60 帧，计时 84 帧，实际呈现 144 帧，计时后另读回 16 个对位姿态。DX12 两轮交换顺序，实际加载 Agility 620。候选和基线的真实 DXIL 均为 DXC 1.8.2502.8。Vulkan 倒序使用相同的已采纳 RayGen 候选与终点查询。

| 后端和顺序 | ReSTIR GI 候选 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 基线先 | 3.113 → 2.760 | 16.282 → 15.924 | 61.42 → 62.80 | 16.979 → 16.874 | 5690.2 → 5676.0 |
| DX12 候选先 | 3.135 → 2.759 | 16.288 → 15.996 | 61.40 → 62.52 | 16.980 → 17.234 | 5685.1 → 5679.6 |
| Vulkan 候选先 | 3.059 → 2.679 | 15.602 → 15.215 | 64.09 → 65.73 | 16.354 → 16.126 | 6184.1 → 6192.0 |

DX12 倒序中，候选阶段自身 P95 由 3.488 降至 3.127 ms。取候选的五个最慢完整帧，与基线各自同序号的帧对照，GI 候选平均减少 0.493 ms，光学续追平均增加 2.140 ms。该统计针对按候选帧时选出的尾部样本，用于定位出现额外时间的阶段。当前数据不能证明轮盘造成了光学变慢。

三轮共 48 对移动画面，RGB8 平均绝对通道差 0.439–0.442，P99 为 3。路缘裁区 `[1515,1739) × [846,982)` 内没有通道差超过 16 的像素。对同一裁区，含相机运动的逐帧绝对差均值分别为 DX12 7.324 → 7.355、Vulkan 7.314 → 7.364。两端并列检查前轮、窗户和路缘，未发现新增孤立高亮。该裁区与 16 帧只覆盖轨迹的一部分。原始读回和分析在 `artifact/render-graph/{dx12,vulkan}-gi-continuation-roulette-restir-*`。

两轮 DX12 的平均时间均减少，整帧 P95 的方向不同。暂把 `RestirGi::continuation_roulette` 作为预览参数，默认关闭。静止档、其他场景的运动尾部、ORCA + SHaRC、NRC 和最终 120 FPS 仍需单独验收。切换参数重新建立历史。合并和分离的候选入口都有该特化，单段和关闭时不编译该轮盘分支。

Release 的 `bounce` 和 `sparse_diffuse_bounce_motion` 在两端分别完成 1080p 此参数开关对照。相对固定 Cycles 参考的 RGB8 平均绝对误差，DX12 的 `bounce` 为 2.707 → 2.685，稀疏灯反弹为 0.541 → 0.544。Vulkan 分别为 2.708 → 2.688 和 0.539 → 0.542。稀疏灯场景中已有地面亮点仍可见。拼图 `artifact/render-graph/gi-roulette-fixtures-both.png` 每行从左到右为基线、轮盘和固定参考，前两行 DX12、后两行 Vulkan。首次快照运行前，隔离工作树缺少仓库已有的稀疏灯运动场景。同步同一场景定义后重跑通过。正式代码的 Release 单测通过，验证特化只用于候选入口及改动参数时重置历史。格式和差异检查通过，Release Clippy 保留分支既有 21 项警告。

### 直接光的最近遮挡用原生不透明提交

最新 Bistro DX12 移动回放中，三个间接光模式共用的直接光约 1.6–1.75 ms。该阶段为主灯和带漫射降噪的局部灯同时计算可见性与最近遮挡距离。此前试验针对前侧探针的二值阴影向硬件提交首个遮挡，约 26% 的重查伴随明显回退。这次检验另一个阶段与语义。最接近的实心遮挡决定距离，即使更近处还有部分透明层，完整区间的透过率也为零。

隔离候选让 RayQuery 原生提交不透明三角形。非不透明候选仍检查实际覆盖率。只有全遮挡才提交，分数覆盖进入原透过率乘积。结束后用原谓词检查最近提交，包括发光端点、自交、排除对象、区间和贴图覆盖。原谓词若不接受此提交，则从同一端点重走完整旧查询，因为硬件可能已裁掉后续候选。部分透明导致数值下溢也用原查询。候选仅作用于硬件直接光的最近距离查询，沿用原阴影样本、光线区间和降噪输入。Bistro 常规窗口配置没有主方向灯，主要测到局部灯路径。

Microsoft《DirectX Raytracing Functional Spec》和 Khronos Vulkan 工作组的《Ray Traversal》用于核对原生与显式提交的最近命中语义。NVIDIA NRD 团队的 4.18.0 集成说明用于核对阴影与漫射 hit distance 的实际用途。Alex Dunn（NVIDIA，2019）、Juha Sjoholm（NVIDIA，2022）的 RTX 最佳实践及 Intel Arc 实时光追指南用于比较分离着色与查询、保留状态和重查成本。Tileink 独立实现候选与回退，无外部代码。 [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-commitnonopaquetrianglehit) · [Khronos Vulkan](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html#_ray_closest_hit_determination) · [NVIDIA NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/tree/v4.18.0) · [Dunn](https://developer.nvidia.com/blog/rtx-best-practices/) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Intel Arc 指南](https://cdrdv2-public.intel.com/741983/intel-rtrt-applications-developer-guide-c-v2.pdf)

基线 `5f6dc3767` 加当前已验证的光学介质压缩和输出合并，ReSTIR GI 轮盘关闭。RTX 4090／621.47，Bistro Outside 原生 1080p，移动起点 179，曝光 4.238182，硬件求交、191,446 个 OMM 三角形、六个光学事件、两路 NRD 与 DLAA。各次回放预热 60 帧、计时 84 帧、取三张对位图。首次未触发特化标记，因为构造着色器源码时在样本池阶段内部判断了直接光阶段。16.339 和 16.409 ms 都属于基线，不用于评估候选。修正后，核对 Agility 实际加载 620、专用标记和缓存 DXIL 的 DXC 1.8.2502.8。随机顺序的 100,000 组 CPU 合成遍历核对了距离与可见性，其中 63,249 组触发完整重查。这个比例不能当作 Bistro 的实际重查率。

| DX12 版本 | 直接光 ms | GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 原查询 | 1.758 | 16.254 | 61.52 | 17.065 | 5683.1 |
| 原生最近遮挡及完整回退 | 2.009 | 16.509 | 60.57 | 17.094 | 5683.7 |

直接光慢了 0.251 ms，整帧慢了 0.255 ms。按 DX12 优先的要求停止这一候选，未测 Vulkan。前轮、路缘与橱窗未见可见结构差异，三张整体 RGB8 平均绝对通道差均约 0.023、P99 为 1。源码和回放保存在隔离副本，生产实现沿用旧查询。日志与裁图 `artifact/render-graph/dx12-native-shadow-distance-restir-validated-*`。

### 前挡泥板黄色反光的分层复核

复用 `dx12-wheel-layers` 与 `dx12-wheel-path` 的六个同曝光、同相机姿态，裁区为前挡泥板 `[918,962) × [747,780)`。每一帧里，成片筛选 `min(R,G)-B > 10` 的像素数，混合光追为 45–73、全路径为 20–48，配对差为 14–29 个像素。读回的 REBLUR 反调制信号从 YCoCg 解回 RGB 后，用 `min(R,G)-B > 0.1` 观察同一裁区。过滤前为 17–25 像素、过滤后为 36–39 像素，六帧都出现峰值降低、影响范围扩大。这是显示与信号空间中的两个观察量，阈值只用于诊断，不参与渲染或快照验收。

结果确认专项 REBLUR 阶段会扩展已有黄高光的范围。光学信号在过滤前已包含黄高光，且全路径成片也可见。镜面追迹、REBLUR 之后的支撑滤波和最终 DLAA 仍可能共同解释两种成片的差距。全路径对照是 1 SPP RayGen 加 RR，各自的重建算法不同。没有该姿态组的固定高采样参考，因此暂不能量化相对真实反光的误差或判定输入引导的字段有错。逐帧对照为 `artifact/render-graph/wheel-hybrid-path.png`，分层为 `wheel-signal-layers.png`。信号解码和反射过滤的判断依据 NVIDIA NRD 团队的 4.18.0 说明及实际帧图读回位置。 [NVIDIA NRD 4.18.0](https://raw.githubusercontent.com/NVIDIA-RTX/NRD/v4.18.0/README.md)

### 场景没有主方向灯时的着色器特化

主灯未分配时，帧常量把主灯辐亮度三个分量设为零。候选将主灯是否存在纳入程序缓存键，让 HLSL 在直接光、光学和三条替代 GI 的相关入口省去主灯代码。保留普通灯表中的方向光、网格灯、天空和随机量计算规则。场景有指定主灯时使用原常量缓冲路径。试验使用 ReSTIR GI，与原生最近遮挡候选分别运行。

Khronos Vulkan Samples 团队与 Vulkan Guide 用于核对让着色器编译器看到常量和运行时 uniform 的差别；Arm Vulkan 指南与 Vulkan 1.4.351 规范用于比较专用变体及其管理成本。本次在 Tileink 独立实现双后端 HLSL 源码变体。 [Khronos 样例](https://github.com/KhronosGroup/Vulkan-Samples/blob/main/samples/performance/specialization_constants/README.adoc) · [Vulkan Guide](https://docs.vulkan.org/guide/latest/mapping_data_to_shaders.html) · [Arm Vulkan 指南](https://github.com/ARM-software/vulkan_best_practice_for_mobile_developers/blob/master/docs/faq.md) · [Vulkan 1.4 规范](https://registry.khronos.org/vulkan/specs/latest-ratified/pdf/vkspec.pdf)

DX12 先运行基线。两档均加载 Agility 620，缓存 DXIL 均为 DXC 1.8.2502.8。直接光、GI 候选、光学首段和光学续追静态求交点分别从 5 → 4、4 → 3、11 → 8、11 → 8，容器均缩小约 9%–10%。这些调用点计数只反映着色器结构。实际整帧 16.181 → 16.180 ms，61.80 → 61.81 FPS，P95 16.923 → 16.857 ms，峰值显存 5690.4 → 5671.6 MiB。直接光 1.756 → 1.740 ms，GI 候选 3.119 → 3.043 ms，光学续追 4.154 → 4.244 ms，整帧几乎持平，因而按相反次序复测 Vulkan。DX12 三张对位图的平均 RGB8 绝对通道差为 0.0230–0.0232，P99 为 1。原始读回为 `artifact/render-graph/dx12-no-key-directional-restir-trial-*`，DXIL 在 `no-key-directional-dxil/`。

Vulkan 整帧 15.667 → 15.681 ms，63.83 → 63.77 FPS，P95 16.537 → 16.506 ms，峰值显存 6200.1 → 6182.3 MiB。直接光 1.631 → 1.622 ms，GI 候选 3.055 → 3.084 ms，光学续追 3.845 → 3.834 ms。两端各档实际呈现 144 帧。Vulkan 三张对位图的平均 RGB8 绝对通道差为 0.0242–0.0245，P99 为 1。检查六张对位图里的前轮、路缘与橱窗，未见新增结构变化。两端整帧均值差极小，保留实验报告与隔离代码。仅运行过有运动的 ReSTIR GI，无主灯条件下启用，有主灯场景和其余 GI 未测试此候选。Vulkan 原始读回为 `artifact/render-graph/vulkan-no-key-directional-restir-reverse-*`。

### ReSTIR GI 新候选分离首跳求交

最近的 DX12 Bistro 新候选约 3.1 ms。既有交错候选减少了 21.33% 的实际新候选，补追与历史检查抵消了阶段收益。此前前侧探针曾验证单独派发首跳和紧凑交接。这次试验覆盖 ReSTIR GI，目标是缩短首次遍历阶段的活跃状态，保留每像素原始光路、最后一跳预算和重采样。

在隔离回放中，首跳派发按原接收面资格、余弦方向、硬件最近命中和裁切规则写 32 字节的完整精度方向、距离、实例、三角形与重心坐标。暂存复用当帧尚未填充的 RTXDI 储样池槽位。着色派发只读自己的暂存，再以正式候选覆盖。上一帧储样池、零贡献提议计数和 SDK 的重采样沿用原流程。沿用同一帧的既有资源同步，不分配新的跨帧缓冲。常规配置中，生成和重放均使用 Compute；Vulkan RayGen 对照复用原有入口能力。

Samuli Laine、Tero Karras、Timo Aila（2013）以及 Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）的 GPU 波前章节用于核对遍历与着色拆分及中间记录的带宽。Louis Bavoil（NVIDIA，2025）提供活跃状态与执行效率的背景。本候选不加 SER，直接使用现有 Tileink 射线和材质定义。NVIDIA RTXDI 的 ReSTIR GI Shader API 用于核对候选与时空储样阶段之间的接口，Tileink 独立实现暂存并保留外部 SDK 接口。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [PBRT 实现基础](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Implementation_Foundations) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [RTXDI ReSTIR GI Shader API](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/ShaderAPI-RestirGI.md)

本轮背景阅读还包括 AMD GPUOpen FidelityFX 1.3 的可变速率反射、NVIDIA NRD 4.18.0 的棋盘格契约，及 Lin、Kettunen、Wyman（2026）的 ReSTIR PT Enhanced、Lin 等（2022）的 GRIS、Bitterli 等（2020）的 ReSTIR DI 与 Hedstrom 等（2026）的随机配对 MIS。本地光学已有按粗糙度的可变速率。上述资料用于核对减少采样和引入不同历史复用的影响，本对照保持现有采样预算。 [AMD 反射降噪](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/denoiser/) · [AMD 反射分类](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/classifier/) · [AMD Hybrid Reflections](https://gpuopen.com/manuals/fidelityfx_sdk/samples/hybrid-reflections/) · [NRD 4.18.0](https://raw.githubusercontent.com/NVIDIA-RTX/NRD/v4.18.0/README.md) · [ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/) · [GRIS](https://research.nvidia.com/labs/rtr/publication/lin2022generalized/) · [ReSTIR DI](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [Stochastic Pairwise MIS](https://research.nvidia.com/labs/rtr/publication/hedstrom2026stochastic/hedstrom2026stochastic.pdf#page=4)

使用 `5f6dc3767` 加当前集成回放的紧凑介质、合成与网格灯修复，关闭 ReSTIR GI 续追轮盘。RTX 4090／621.47，固定 Bistro Outside 1080p 移动原点 179，硬件求交、191,446 个 OMM 三角形、六个光学事件、NRD、DLAA 和相同曝光。各档预热 60 帧、计时 84 帧并实际呈现 144 帧，另读回三帧。DX12 两档核实 Agility 620 和 DXC 1.8.2502.8。初轮候选先跑。

| DX12 初轮 | 首跳 ms | 候选着色 ms | 首跳与着色合计 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 原候选 | — | 3.410 | 3.410 | 16.713 | 59.83 | 18.452 | 5682.5 |
| 分离首跳 | 0.759 | 2.537 | 3.296 | 16.491 | 60.64 | 17.744 | 5684.3 |

真实着色器缓存显示首跳、候选着色的静态 inline 求交调用点分别为 1 和 3，对照的合并派发是 4。拆分后两份 DXIL 大小为 12,788 和 67,212 字节，原版 72,904 字节。计数仅用于确认编译后的拆分。三张移动图的整图 RGB8 平均绝对通道差 0.0241–0.0243，P99 为 1。检查了前轮、路缘与橱窗。全帧的 0.222 ms 变化中，拆分直接涉及的阶段改变为 0.114 ms。初轮基线的候选阶段高于上一轮的约 3.1 ms，需倒序复测。数据为 `artifact/render-graph/dx12-gi-first-hit-restir-trial-*`，反汇编为 `gi-first-hit-dxil/`。

原顺序复测与 Vulkan 复核都先运行基线。Vulkan 两个版本均沿用候选 RayGen，拆分版增加首跳 RayGen。峰值显存为设备报告的使用量。拆分未显式分配缓冲，Vulkan 上增加的约 106 MiB 尚未定位到具体驱动分配。RGB8 平均绝对通道差为 DX12 0.0243–0.0245、Vulkan 0.0265–0.0268，P99 均为 1。Vulkan 三张图差值最大的区域都在机器人旁蓝白灯面边缘，单通道最大差 120／255，逐张有 5–12 个像素差超过 16。整图与前轮、路缘、橱窗裁图未见新的可见结构，少量像素的峰值差异仍存在。对照位于 `artifact/render-graph/{dx12-gi-first-hit-restir-repeat,vulkan-gi-first-hit-restir-trial}-comparison.png`，极值局部为 `gi-first-hit-outliers.png`。

| 复测，原候选 → 分离首跳 | 首跳与着色合计 ms | 重采样 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 3.413 → 3.283 | 0.876 → 0.857 | 16.660 → 16.461 | 60.02 → 60.75 | 18.154 → 17.252 | 5678.2 → 5686.1 |
| Vulkan | 3.145 → 3.144 | 0.812 → 0.827 | 15.742 → 15.742 | 63.52 → 63.52 | 16.375 → 16.288 | 6196.2 → 6301.7 |

DX12 前两轮的对照 DXIL 为 72,904 字节，上一轮同设置基线为 72,844 字节。首跳试验在对照侧也提取了接收面及方向的公用函数，不能把这两轮的 0.20–0.22 ms 当成相对原实现的收益。为核对此项，将旧着色逻辑完整放回关闭分离的编译分支，再单独测 DX12。

恢复后的 72,844 字节 DXIL 与之前的旧基线二进制逐字节相同。基线先跑，旧合并候选 3.133 ms，拆分的首跳 0.764 ms 加着色 2.566 ms，共 3.330 ms。整帧 16.355 → 16.656 ms，61.14 → 60.04 GPU FPS，P95 17.341 → 17.977 ms，峰值显存 5684.1 → 5684.5 MiB。三帧整图 RGB8 绝对通道差 0.0229–0.0231，P99 为 1。两档都呈现 144 帧。恢复原基线后有阶段和整帧回退，结束该候选，未把恢复版扩展至 Vulkan。第一次 Vulkan 复核原样保留并单列。对照与日志 `artifact/render-graph/dx12-gi-first-hit-restir-unchanged-baseline-*`。源代码保留在隔离实验副本，正式路径沿用原派发。

### 光学选灯对远处三角形采用面积采样

光学续追是当前两端最大的单项阶段。既有移动末帧计数约为 60 万次选灯和 41 万条可见性查询。之前的三角形灯面积回退试验只提前识别本来已属于原有面积路径的样本，DX12 回退。本轮改的是条件提议。沿用同一灯号分布和每次抽样的影线预算，按接收点到灯面的尺度选择更低成本的采样分布。实际抽到零贡献的次数会变，另计影线调用数。

以三角形重心到三个顶点的最大距离为包围半径 `R`。接收点到重心为 `d`，在 `R ≤ d/16` 时使用原均匀面积采样。平面灯的固定垂距为 `h`，面积到立体角的雅可比随命中距离的三次方变化。任意两点距离在 `[d−R,d+R]`，因此条件 PDF 的最大与最小之比不超过 `(17/15)^3 ≈ 1.456`。这个界只针对几何转换，贴图、遮挡或窄高光的采样方差仍需看图。由实际采到的点计算 `r³/(面积·h)` 的立体角密度，保留原遮挡、贴图与能量校正。距离近、数值无效或包围半径缺失时沿用原球面采样及其面积回退。将现有灯表三角形中心的空闲第四分量用于包围半径平方，无额外表。仅隔离回放的光学首段和续追编译此提议，直接光和三种间接光内部的选灯仍用原样。数学检查涵盖 100,000 个三角形和共 1,100,000 个顶点或面内位置，样本最大比值 1.4421，未超解析上界。

James Arvo（1995）的球面三角形采样及 A. van Oosterom、J. Strackee（1983）的立体角公式是原提议的背景。Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）的 PBRT 第四版用于核对面积 PDF 转换、发光贴图和可见性估计。Eric Veach（1997）用于核对抽样分布和估计权重。Tileink 独立实现选择条件，沿用项目已有的两个采样器。 [Arvo](https://cs.brown.edu/stc/resources/pub-a-g.html#ARVO95a) · [van Oosterom、Strackee](https://pubmed.ncbi.nlm.nih.gov/6832789/) · [PBRT 三角形](https://pbr-book.org/4ed/Shapes/Triangle_Meshes) · [PBRT 面灯](https://pbr-book.org/4ed/Light_Sources/Area_Lights) · [PBRT 路径积分](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Veach](https://graphics.stanford.edu/papers/veach_thesis/)

选方向时也核对了 Alex Dunn（NVIDIA，2019）和 Juha Sjoholm（2022）的 RTX 指南、Louis Bavoil（2025）的活跃状态分析、NVIDIA 的 SER 白皮书、Evgeny Makarov（2023）的屏幕命中数据重用、AMD FidelityFX SSSR 1.5 与 Epic Games UE 5.9 的屏幕光线回退。Tileink 现行硬件加灯池路径已先查 BVH，再按原三角形身份选用屏幕数据。本轮没有加入新的屏幕查询或重排。 [Dunn](https://developer.nvidia.com/blog/best-practices-using-nvidia-rtx-ray-tracing/) · [Sjoholm](https://developer.nvidia.com/blog/?p=50632) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [NVIDIA SER](https://developer.nvidia.com/sites/default/files/akamai/gameworks/ser-whitepaper.pdf) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [AMD SSSR](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/) · [Epic Lumen](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine)

计时沿用 `5f6dc3767` 的集成回放，启用已验证光学介质压缩、合成与带贴图灯表，不启用 ReSTIR GI 续追轮盘。Bistro Outside 原生 1080p，RTX 4090／621.47，相机移动原点 179，曝光 4.238182，硬件求交、191,446 个 OMM 三角形、六个光学事件、两路 NRD 与 DLAA。每档窗口预热 60 帧、计时 84 帧，实际呈现 144 帧。另取 16 个连续姿态，读回不计入性能。DX12 加载 Agility 620，缓存光学 DXIL 为 DXC 1.8.2502.8。两份对照光学 DXIL 分别与此前的 252,052 和 265,888 字节原版逐字节相同。面积早返回候选的容器分别为 280,664 和 295,764 字节。

DX12 候选先跑。首段 1.594 → 1.610 ms，续追 4.259 → 4.273 ms，整帧 16.361 → 16.309 ms，61.12 → 61.32 GPU FPS，P95 17.787 → 17.710 ms，峰值显存 5685.7 → 5682.3 MiB。光学合计多 0.031 ms，整帧变化小于 0.1 ms，按持平进入 Vulkan。16 个移动帧的前轮、路缘和橱窗裁区内，成片的对应像素没有单通道差超过 16。含相机移动的路缘逐帧绝对通道差平均为 7.3236 → 7.3235。整图前三张平均绝对通道差约 0.0393，P99 为 1，每张有 12–14 个像素至少一个通道差超过 16。首尾裁图未见这三处新增明显形状或彩斑。记录 `artifact/render-graph/dx12-optical-far-area-restir-trial-*`，反汇编 `optical-far-area-dxil/`。

另开 60 帧预热、24 帧移动的计数，两版首段和续追的影线调用分别都为 416,971 和 410,728。首段 130,212 次三角形灯抽样中 126,971 次符合新准则，续追为 120,520 次中的 118,721 次。这一版计数未区分旧分支本已选择面积的情况。GPU 时间不使用插桩结果，原始日志在 `dx12-optical-far-area-restir-counts-*`。早返回把面积路径编进两个分支，额外验证近处才执行球面求解、其余流入同一个面积后备的版本。

Vulkan 以基线先跑。首段 1.505 → 1.509 ms，续追 3.844 → 3.892 ms，整帧 15.691 → 15.797 ms，63.73 → 63.31 GPU FPS，P95 16.285 → 16.613 ms，峰值显存 6191.9 → 6193.4 MiB。两端早返回版均未给光学提供可复现收益。16 帧 Vulkan 前轮及路缘裁区没有单通道差超过 16 的像素，橱窗最多一个。整图前三张平均绝对通道差 0.0400–0.0406，P99 为 1。路缘逐帧绝对差平均为 7.3142 → 7.3146，含相机移动。首尾裁图未见新增明显形状。记录 `artifact/render-graph/vulkan-optical-far-area-restir-trial-*`。

对两端共 32 对画面检查整图最大差异，DX12／Vulkan 的单通道最大差分别为 153／181，位于机器人蓝白灯面及绿色灯附近的边缘像素。至少一通道差超过 16 的全图像素在所查最大差异帧分别有 16／14 个。颜色变化可在放大图中定位，不能以裁区外观或全图 P99 断言这些像素完全一致。对照 `artifact/render-graph/optical-far-area-outliers.png`，左列基线，右列候选。

#### 共用面积回退

保留相同的半径条件、实际采样点与概率，只给近灯分支执行球面求解，满足远灯条件与球面判定失败的都流入已有的同一个面积分支。DX12 以基线先跑，首段 1.596 → 1.600 ms，续追 4.236 → 4.093 ms，整帧 16.327 → 16.180 ms，61.25 → 61.81 GPU FPS，P95 17.488 → 16.995 ms，峰值显存 5681.6 → 5692.2 MiB。同样呈现 144 帧。前三幅整图平均绝对通道差 0.0393–0.0395，P99 为 1。连续 16 帧的前轮、路缘和橱窗裁区没有单通道差超过 16 的像素。相同路缘的绝对帧差 7.32340 → 7.32336。对位图和原始数据为 `artifact/render-graph/dx12-optical-far-area-restir-shared-*`。

两份对照 DXIL 与早返回版的对照逐字节相同。候选首段 252,544 字节，续追 266,408 字节，各比原版多约 0.2%。补充插桩同时计原版与候选的球面路径。测得首段 130,212 次三角形抽样中，球面分支由 1,690 次降为 1,362 次。续追 120,520 次中由 687 次降为 588 次。原版续追已有 99.43% 的三角形样本最终走面积路径，但之前仍会计算接受所需的角度测试。两档影线调用数仍逐段相同。计数只覆盖指定移动的末帧，运行记录 `dx12-optical-far-area-restir-shared-counts-*`。

基于原分支判据，复核了一个保持原选点的替代条件。灯面面积为 `A`，以重心为球心且包围全灯面的半径为 `R`，当 `d>R` 时有 `Ω ≤ A/(d−R)²`。可以把 `R+sqrt(A/0.00014)` 预存进同一灯表分量。超过它时，解析上界已低于原球面分支的总立体角下限 `0.00030`。用 100,000 个跨 11 个数量级的 CPU FP64 三角形及参考点核对，最大实际立体角为 0.0001353。另模拟 300,000 组单精度几何和坐标偏移，298,780 组通过距离判据，原代码计算的最大半角为 0.00006826，低于 0.00015 的原半角阈值。这次 Vulkan 复核仍用 `R≤d/16` 版本。基于面积的界只是几何验证，尚未用它改着色器或作 GPU 计时。

Vulkan 候选先跑，首段 1.512 → 1.481 ms，续追 3.945 → 3.844 ms，整帧 15.780 → 15.739 ms，63.37 → 63.53 GPU FPS，P95 16.685 → 16.531 ms，峰值显存 6184.2 → 6192.2 MiB。两端光学合计都减少约 0.13–0.14 ms，Vulkan 的整帧变化小于 0.1 ms。16 个接续姿态中，三处裁区均没有对应像素单通道差超过 16，路缘绝对帧差 7.31413 → 7.31417。首尾裁图未见新增大片斑。整图前三帧 RGB8 平均绝对通道差 0.0401–0.0407，P99 均为 1，各有 21–26 个像素至少一通道差超过 16。数据与图为 `artifact/render-graph/vulkan-optical-far-area-restir-shared-*`。远距离统一面积采样会改变少量已有球面样本，收益记录在实验副本。已核对原本只会回退面积的距离界，后续试验可用来消除这种采样变化。本轮只验证 Bistro 移动中的 ReSTIR GI 组合。

前轮再核对时，将裁区扩大到 `[840,1160) × [690,980)`，覆盖挡泥板、轮毂和轮下路面。在共用面积回退版与原版的 16 对移动帧中，最大单通道差为 DX12 5／255、Vulkan 6／255。放大图中两版均可见挡泥板黄高光和轮圈绿光。此对照说明新采样分支对该处影响很小。前挡泥板的高光范围和轮毂细节差异在旧的分层对照已有记录。该组未取得运动机位的高采样参考。

#### 用立体角上界提前识别原面积路径

此前的远灯条件会更换一小部分实际选点。本轮用同一灯表分量为每个三角形存 `(R+sqrt(A/0.00014))²`。当着色点的平方距离超过它，且元数据有效时，`Ω≤A/(d−R)²<0.00014 sr`，远小于原球面分支的 `0.00030 sr` 下限。只走原来的公共面积采样和原 PDF，保留原灯号、随机维度、可见性及样本预算。其余位置和数值异常走原检查。单独的诊断构建对每个符合上界的实际样本仍执行原球面判据，记录可能误分的次数。没有新增缓冲、跨帧历史或更多完整路径。

Tileink 独立推导并实现上界。James Arvo（1995）的球面三角形采样和 A. van Oosterom、J. Strackee（1983）的立体角公式用于核对原分支。Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）的《Physically Based Rendering》第四版给出稳定立体角区间和面积回退，用来核对原阈值与相同样点时的概率语义。 [Arvo](https://doi.org/10.1145/218380.218500) · [van Oosterom、Strackee](https://pubmed.ncbi.nlm.nih.gov/6832789/) · [PBRT Triangle Meshes](https://www.pbr-book.org/4ed/Shapes/Triangle_Meshes)

沿用本节的 `5f6dc3767` 集成实验副本及配置，RTX 4090／621.47，Bistro Outside 原生 1080p，移动起点 179，曝光 4.238182，ReSTIR GI，硬件求交，191,446 个 OMM 三角形，六个光学事件，双路 NRD 与 DLAA。每档 60 帧预热，84 帧计时，实际呈现 144 帧，并在计时外另取 16 个姿态。DX12 Agility 620 为实际加载版本。前两轮记录显式 DXC 工具链路径，两份基线的实际 DXIL 与上节逐字节一致。反射首段和续追依次为 252,052、265,888 字节，候选为 252,472、266,328 字节。缓存确认两个阶段均是 DXC 1.8.2502.8 编译。

| DX12 顺序 | 光学首段 ms | 光学续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 基线先跑，显式工具链 | 1.618 → 1.621 | 4.203 → 4.211 | 16.405 → 16.339 | 60.96 → 61.21 | 17.059 → 18.028 | 5685.7 → 5683.9 |
| 候选先跑，显式工具链 | 1.612 → 1.612 | 4.150 → 4.192 | 16.272 → 16.407 | 61.46 → 60.95 | 16.969 → 17.096 | 5674.0 → 5674.2 |
| 基线先跑，自动发现 | 1.616 → 1.592 | 4.257 → 4.121 | 16.402 → 16.230 | 60.97 → 61.62 | 17.050 → 16.802 | 5684.5 → 5675.8 |
| DX12 三轮合并 | 1.615 → 1.609 | 4.203 → 4.175 | 16.360 → 16.325 | 61.13 → 61.25 | 17.050 → 17.108 | 5685.7 → 5683.9 |
| Vulkan 候选先跑，自动发现 | 1.525 → 1.541 | 3.865 → 3.935 | 15.692 → 16.137 | 63.73 → 61.97 | 16.482 → 17.522 | 6184.1 → 6179.7 |

第三轮将同版本工具链放入实验包默认目录，清除两个 DXC 显式覆盖，重新构建。重新产生的两组光学首段与续追 DXIL 都与对应显式路径的二进制逐字节一致。自动发现的一轮有小幅收益，前两轮的变化方向不一致。

三轮各自前三张整图 RGB8 平均绝对通道差为 0.0231–0.0235，P99 均为 1。前轮、路缘和橱窗这三个裁区在 48 对移动帧中没有单通道差超过 16 的像素。前两轮 16 个同姿态的全图平均绝对差是 0.02322 和 0.02308，两个基线之间为 0.02413。扩大前轮裁区后，前两轮分别差至多 3 和 5 个色阶，两个基线之间至多 6。对齐放大图未见新增的前轮黄斑、路缘彩斑或窗反光轮廓变化。前轮既有的重建差异仍可见。Bistro 的这段运动缺少同机位高采样参考，因此这组对照只支持前后差异判断。

独立 DX12 插桩用自动发现，60 帧预热后走 24 帧，读取末帧。首段 130,212 次三角形样本中有 122,620 次可跳过判定，续追 120,520 次中有 115,804 次，分别为 94.17% 和 96.09%。对所有命中上界的样本执行原角度检查，未发现应进入球面分支的样本。两轮实际通过的球面样本均为首段 1,690、续追 687。计数构建的影线调用仍为 416,971 和 410,728。可跳过的续追次数约占 601,104 次全部续追选灯的 19.3%。这组读回确认局部工作可省，插桩运行的时间不参与正式对照。

Vulkan 对照两档也各实际呈现 144 帧，保持 ReSTIR GI 候选 RayGen。整帧变慢 0.445 ms，两个光学阶段合计变慢 0.086 ms。直接光和 ReSTIR GI 候选也在这一对照中变慢，不能把整帧差都归给本次光学分支。Vulkan 前三张全图 RGB8 平均绝对通道差 0.0245–0.0246，P99 为 1。16 对运动帧中，前轮、路缘、橱窗均未出现通道差超过 16 的像素，扩大前轮裁区后最大差为 6。Vulkan 整图最多 19 个像素单通道差超过 16，最大为 120，在机器人蓝白灯边缘。DX12 自动发现组整图最多 6 个像素超过 16，最大为 54，在拱廊边缘。对位和最大差图见 `artifact/render-graph/{dx12,vulkan}-optical-far-area-restir-solid-angle-bound-auto-motion.png` 及 `{dx12,vulkan}-optical-early-area-peak.png`。

三个 DX12 对照没有可重复的整帧收益，Vulkan 也未显示收益，本候选留在隔离副本。计时与读回在 `artifact/render-graph/*-solid-angle-bound-*`，编译产物在 `optical-far-area-dxil`。复测脚本 `run-native-shadow-distance.ps1` 选择 `-FarArea -AreaMode 3 -AutoDxc`，采计数另用 `-Count`。该组只测试 Bistro Outside 移动下的 ReSTIR GI；其他 GI、静止、室内外和 Lumenfold 未测。

### 玻璃后漫反射的第二段按吞吐量抽样

原生 1080p Bistro Outside 的既有末帧计数中，光学续追的 90,606 次末端扩展中，71,655 次是玻璃后接收面的漫反射扩展。关闭整个扩展及只关闭其中选灯的既有消融都确认了成本，也都丢失了真实照明。这次只在 `HY_TRANSMITTED_MATTE` 光路的第二段、且实际抽中漫反射波瓣时选择是否继续。保留首段以及到当前顶点为止已经积累的自发光和直接光。透射、镜面、光学首段与其他间接光代码不变。

取玻璃链权重、接收面反照率和扩展到当前出射方向的 RGB 吞吐量的乘积 `w`，以 `p = clamp(max(w.r,w.g,w.b), 0.5, 1)` 继续。用独立的既有哈希序列维度抽签，存活样本的未来贡献乘 `1/p`。假设随机选择与剩余贡献相互独立，给定当前顶点与采样方向的期望不变。单次权重至多两倍，但额外方差和 REBLUR 的非线性响应仍需实测。这条 `matte` 路径与共享照度写入的 `!local` 条件互斥。候选不添加光路、阴影、缓冲或历史。

方法参考 Eric Veach（1997）的概率终止与 Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）的《Physically Based Rendering》第四版。Alexander Rath、Pascal Grittmann、Sebastian Herholz、Philippe Weier、Philipp Slusallek（2022）的 EARS 用条件方差和费用训练概率。本试验只把它用于解释方差与成本的权衡，使用独立实现的固定权重规则。 [Veach 原文](https://graphics.stanford.edu/papers/veach_thesis/) · [PBRT 4e](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [EARS](https://gfx.cs.uni-sb.de/publications/rath-sig2022.html)

比较时也核对 Evgeny Makarov（NVIDIA，2023）、Juha Sjoholm（NVIDIA，2022）、Louis Bavoil（NVIDIA，2025）的命中着色和活跃状态指导，以及 Samuli Laine、Tero Karras、Timo Aila（2013）和 Khronos Vulkan 工作组的波前、重排说明。早期光学入口、循环内及命中后重排均已进行过对照。本轮保留既有派发与着色。Carsten Wächter、Nikolaus Binder（2019）和 Dirk Gerrit van Antwerpen（NVIDIA，2023）给出离开表面的数值偏移方法，供比较原生三角形提交的边界风险，本轮继续用原有起点与所有端点判定。 [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Khronos SER 样例](https://github.khronos.org/Vulkan-Site/samples/latest/samples/extensions/ray_tracing_invocation_reorder/README.html) · [Ray Tracing Gems，第 6 章](https://www.realtimerendering.com/raytracinggems/unofficial_RayTracingGems_v1.6.pdf#page=113) · [van Antwerpen](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/)

实验沿用 `5f6dc3767` 上的集成回放，基线包含光学介质栈压缩、外部重建合成和网格灯表修复。原生 1080p，RTX 4090／621.47，Bistro Outside 移动起点 179，固定曝光 4.238182，ReSTIR GI，硬件求交，191,446 个 OMM 三角形，六个光学事件，双路 NRD 与 DLAA。正式各档预热 60 帧、计时 84 帧、实际呈现 144 帧，计时之外另取 16 个对位姿态。DX12 实际加载 Agility 620，自动发现库中的 DXC 1.8.2502.8。原光学首段和续追 DXIL 与上节对照逐字节一致。DX12 的第二段候选将续追 DXIL 从 265,888 字节增加到 266,348 字节。

| 后端与候选 | 首段 ms | 续追 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 第二段，基线先 | 1.606 → 1.593 | 4.206 → 4.217 | 16.299 → 16.268 | 61.35 → 61.47 | 17.245 → 16.844 | 5666.3 → 5684.6 |
| Vulkan 第二段，候选先 | 1.503 → 1.500 | 3.813 → 3.823 | 15.634 → 15.665 | 63.96 → 63.84 | 16.121 → 16.336 | 6197.2 → 6192.4 |

在 60 帧预热再跑 24 帧的独立插桩中，DX12 末帧有 12,389 次命中该第二段条件，6,242 次停止。连同可省的后续尾端，扩展最近命中查询从 183,323 降到 176,479、材质解码从 175,419 到 168,579、扩展选灯从 168,054 到 161,816。光学续追的所有阴影查询从 410,728 降到 406,725，主体最近命中与材质解码仍为 477,064 与 445,755。控制计数使用同几何、相机和轨迹，见 `dx12-optical-far-area-restir-solid-angle-bound-verify-0`，仅作实际工作量对照。插桩计时不进入上表。

DX12 第二段候选的前三张 1080p 图，平均绝对 RGB8 通道差 0.0305–0.0307，P99 为 1。16 个对位移动姿态的橱窗、门口、车轮、路缘裁区都没有超过 16 个色阶的对应像素差。橱窗逐帧的绝对通道差均值 2.40594 → 2.40490，其中包括相机运动。源数据为 `artifact/render-graph/dx12-optical-matte-tail-restir-{first,verify}-*`。

Vulkan 同样各呈现 144 帧并读回 16 帧。前三张平均绝对 RGB8 通道差 0.0319–0.0321，P99 为 1。相同四个裁区均没有超过 16 个色阶的像素，橱窗逐帧的绝对通道差 2.40460 → 2.40429。检查两端的配对裁图，未见新增大片斑点。两端续追时间都基本持平，只省掉约 1% 的续追最近命中调用。未采用。数据为 `artifact/render-graph/vulkan-optical-matte-tail-restir-first-*`。

#### 在完整漫反射扩展之前抽样

第二段的条件命中率有限，因此把同一概率终止移到当地完整 `HY_TRANSMITTED_MATTE` 扩展之前。这里已完成玻璃光学链、首个接收面的可见性、发光和直接光。只在本地扩展、共享照度地址为零时，以玻璃链权重乘接收面反照率的 RGB 最大值确定同一范围内的继续概率。用原域的独立维度抽签，对整个局部扩展结果做 `1/p` 补偿。其它模式与基础着色使用原路径。

DX12 候选先跑并使用自动发现的工具链。同样各实际呈现 144 帧、配对导出 16 帧。光学首段 1.608 → 1.615 ms，续追 4.236 → 4.108 ms，整帧 16.283 → 16.179 ms（61.41 → 61.81 GPU FPS），P95 16.941 → 16.947 ms，显存峰值 5684.1 → 5675.8 MiB。独立末帧计数中命中 71,655 次，跳过 35,929 次。扩展最近命中 183,323 → 111,197，解码 175,419 → 105,833，选灯 168,054 → 100,459。续追总阴影查询从 410,728 降到 375,557，光学主体计数不变。含主体后，续追最近命中调用减少约 10.9%。这些只是函数入口计数，不等于实际硬件遍历工作。

DX12 前三张成片平均绝对 RGB8 通道差 0.1060–0.1064，P99 为 2。16 对图每张最多 346 个像素有至少一个通道差超过 16，极值 71 在楼上窗户区域。固定小橱窗裁区的有符号 RGB 差均值约 `[-0.36,-0.18,-0.11]`，这一组的最大逐帧差像素数量为 8，车轮和路缘为零。橱窗的绝对帧差 2.40583 → 2.40557，仅覆盖这一段移动。DX12 前后放大图在 `artifact/render-graph/dx12-optical-matte-tail-restir-extension-{motion,peak}.png`，计数与性能记录为 `*-matte-tail-restir-extension-*`。

Vulkan 基线先跑，光学首段 1.519 → 1.507 ms，续追 3.823 → 3.770 ms，整帧 15.618 → 15.559 ms（64.03 → 64.27 GPU FPS），P95 16.102 → 16.188 ms，峰值显存 6184.3 → 6199.0 MiB。前三张平均绝对 RGB8 通道差约 0.1075–0.1081，P99 为 2。橱窗有符号 RGB 差约 `[-0.36,-0.17,-0.10]`，车轮与路缘 16 对画面没有单通道差超过 16 的像素。两端橱窗亮度均有小幅变化，DX12 与 Vulkan 整帧均值只减少 0.10 与 0.06 ms。两种抽样试验都留在隔离副本，后续按用户要求转到直接光。

### 当前 Bistro 移动回放阶段分布

从上述两条关闭候选的回放读取全部已标记阶段，对每项分别取 84 帧算术平均。静态和移动的验收门槛都是 8.333 ms GPU 整帧。表中帧时是完整提交计时，阶段标记区间之和略低。场景本配置没有独立主方向灯阴影派发，间接光为 ReSTIR GI。

| GPU 阶段，ms | DX12 | Vulkan |
| --- | ---: | ---: |
| 光学续追 | 4.206 | 3.813 |
| ReSTIR GI 候选生成和着色 | 3.085 | 3.063 |
| 直接光 | 1.750 | 1.627 |
| 光学首段 | 1.606 | 1.503 |
| ReSTIR GI 重采样 | 0.902 | 0.835 |
| 漫射降噪 | 0.723 | 0.724 |
| 几何、G-buffer 与直接光储样 | 0.689 | 0.707 |
| 镜面降噪 | 0.632 | 0.612 |
| 合成与外部重建引导 | 0.522 | 0.549 |
| 相机硬件首交，原日志 `sampling 00` | 0.440 | 0.417 |
| DLAA | 0.434 | 0.436 |
| 环境与任务队列 | 0.287 | 0.294 |
| 漫射降噪输入打包 | 0.257 | 0.257 |
| 光学解析 | 0.255 | 0.237 |
| 基础光照 | 0.218 | 0.217 |
| 光源提议 | 0.053 | 0.047 |
| 重建输出 | 0.032 | 0.029 |
| `main` | 0.025 | 0.021 |
| `setup` | 0.004 | 0.004 |
| `finish` | 0.002 | 0.000 |
| 已标记阶段合计 | 16.122 | 15.391 |
| **GPU 整帧均值** | **16.299** | **15.634** |
| **GPU 整帧 P95** | **17.245** | **16.121** |
| **GPU FPS** | **61.35** | **63.96** |

反射透射首段、续追和解析合计 6.067／5.553 ms。ReSTIR GI 候选与重采样合计 3.987／3.898 ms。两组阶段合计约占整帧的 62%／60%。到 120 FPS 各侧还需省 7.966／7.301 ms。按其余阶段耗时固定做预算，光学和 GI 合计只能用约 2.09／2.15 ms，当前用约 10.05／9.45 ms。这是阶段预算计算，仅用来比较量级。

### 直接光的空间重采样与最终可见性

使用上述同一完整效果回放，独立检查两项直接光开销。诊断一保留自身的初始与时间储样，不加入空间邻居。诊断二保留最终选中的候选和材质计算，将该候选的可见性临时视为 1。两版仍运行自发光、专门的主灯或精确局部灯路径，仅用于定位开销和照明变化。两者的直接光时间差是整个着色器在相应改动下的差值。空间重采样的变动还会改变选中的光源及其最终遮挡，不能用来计算独立的单条遮挡查询耗时。

另外用实际帧对照一项保持原估计的候选。存在同帧样本池时，`hy_spatial` 已给同一 8×8 组使用相同的旋转角、半径及邻居数。候选让前 N 个 lane 各算一个原有螺旋偏移，其他线程从 128 字节组共享内存读取。每个像素继续用自己的中心、边界判定、几何、材质、储样池、随机数和最终可见性。最多 16 个偏移由设置校验保证，末组所有线程先准备偏移再检查像素边界。无样本池时沿用每像素旋转。不会多一份全局资源、额外派发或历史。

Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz（2020）的 ReSTIR 原论文、NVIDIA RTXDI 3.2 的 Integration 与 Shader API 区分重采样和最终着色。Tileink 独立实现实验和计算组内偏移复用。Microsoft 的 HLSL 同步说明和 Khronos 的 Vulkan subgroup 指南用于核对一致进入线程组屏障及评估寄存器广播，试验使用共享内存与组屏障。 [ReSTIR 论文](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [RTXDI 集成](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md) · [RTXDI Shader API](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/ShaderAPI.md) · [HLSL GroupMemoryBarrierWithGroupSync](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/groupmemorybarrierwithgroupsync) · [Khronos Subgroups](https://docs.vulkan.org/guide/latest/subgroups.html) · [Khronos Subgroup Tutorial](https://www.khronos.org/blog/vulkan-subgroup-tutorial)

DX12 同配置，60 帧预热与 84 帧有计时采样，144 帧实际呈现，Agility 620 与自动发现的 DXC 1.8.2502.8。二进制核对发现偏移共享试验实测的 Bistro 直接光使用独立空间旋转，专用入口没有 `HY_SAMPLES`。共享分支因此被预处理排除。两份实际直接光 DXIL 都是 129,384 字节，SHA-256 完全相同。这一行是基线重复。Vulkan 该两档的 SPIR-V 亦逐字节相同，均不计为优化。只跳过空间复用的 DXIL 为 127,292 字节，五处静态 RayQuery 一致。跳过连接可见性的 DXIL 为 116,892 字节，静态 RayQuery 从五处变三处。静态调用点不用于估算实际射线数。

| DX12 档位 | 直接光均值 ms | 整帧均值 ms | GPU FPS | 全帧 P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 原版 | 1.774 | 16.324 | 61.26 | 17.608 | 5684.2 |
| 共享条件未成立，等同原版 | 1.742 | 16.333 | 61.22 | 17.050 | 5684.3 |
| 只省略空间复用，诊断 | 1.577 | 16.211 | 61.69 | 17.067 | 5685.3 |
| 只省略最终可见性，诊断 | 1.028 | 15.612 | 64.05 | 16.622 | 5682.6 |

直接光时间对两次消融的变化分别约 0.20 ms 与 0.75 ms。后者标出了保留实际射线、裁切、接触和最接近阻断距离时应优先优化的路径。这两项消融不进入默认配置。当前结果为 `artifact/render-graph/dx12-direct-cost-restir-phases-*`，二进制查看为 `direct-stage-dxil/`。诊断图 `direct-cost-diagnosis-crops.png` 按原版、无效的偏移共享、无空间复用、无最终遮挡排列，最右列出现大面积缺少遮挡的过亮区域。

#### 直接光作为独立 RayGen 派发

已有光学和 GI RayGen 可使用原有硬件内联求交。直接光这一入口不依赖计算组共享数据，也没有与 `hy_init` 的屏障合并。候选只改变直接光的入口类型。立体角、实际样点、空间复用、裁切和阻断距离保持原实现。使用 Microsoft DXR 1.52、Khronos Ray Traversal 和已查阅的 NVIDIA 命中着色指南核对内联可见性语义。Tileink 使用既有 RayGen 资源接口独立接入，没有启用 SER。 [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery) · [Khronos Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html) · [NVIDIA Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/)

DX12 基线先跑，144 帧实际呈现，84 帧计时。同一自动工具链下缓存证实直接光从 `cs_6_5` 变为 `lib_6_5`，均有五处静态内联 RayQuery，容器由 129,384 字节变为 142,832 字节。直接光 1.773 → 1.760 ms，整帧 16.230 → 16.415 ms（61.61 → 60.92 GPU FPS），P95 17.000 → 18.057 ms，峰值显存 5682.7 → 5683.3 MiB。按逐帧扣除光学和 GI 的预算，其他阶段合计 6.249 → 6.244 ms。未改动的 GI 和光学也变慢，不能把整帧差额视作直接光 RayGen 的单项因果影响。三个姿态 RGB8 平均绝对通道差 0.0237–0.0238，P99 为 1，检查前轮、路缘与橱窗未见新增结构变化。目标阶段基本持平，整帧与 P95 回退，本候选留在隔离副本，按 DX12 初筛要求不跑 Vulkan。记录 `artifact/render-graph/dx12-direct-cost-restir-raygen-*`。

### 光学和 GI 之外的合计目标

按每帧完整 GPU 提交耗时，扣除同帧已标记的光学首段、续追、解析和间接 GI 段。保留提交与阶段区间之间未归因的 0.18／0.24 ms，避免只减少标签内的时间就算达标。对 84 帧结果再取均值和 P95。复测使用本节同一轨迹、原生 1080p、同样效果配置和不替换的光学与 GI 实现。

| 其他阶段，ms | DX12 | Vulkan |
| --- | ---: | ---: |
| 当前均值 | 6.245 | 6.182 |
| 当前 P95 | 6.794 | 6.600 |
| 均值减半门槛 | 3.122 | 3.091 |
| 直接光 | 1.750 | 1.627 |
| 两路降噪与漫射信号打包 | 1.613 | 1.592 |
| 硬件首交、几何和直接储样 | 1.129 | 1.123 |
| 剩余已标记阶段及提交时间 | 1.753 | 1.840 |

基线与未来合并候选可用 `artifact/render-graph/summarize-other-stage-budget.py <原版目录> <候选目录>` 计算。直接光先分清空间重采样和最终遮挡。相机首交、G-buffer、光源初始化之间核对重复读写，保留深度、运动、存储格式和几何可见性。降噪继续检查打包、依赖与资源写读。NVIDIA NRD 4.18.0 的 `REBLUR_PERFORMANCE_MODE` 是重新编译 SDK 的画质取舍，RELAX 的 A-Trous 迭代数也会改变重建。这类档位应单独测画质。核心 A/B 先保留现有配置。合并后在两端复测整帧、其他阶段合计、移动闪斑和现有小场景。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#performance-optimization) · [NRD Settings](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h) · [NRD 4.18.0 发布记录](https://github.com/NVIDIA-RTX/NRD/releases/tag/v4.18.0)

以本组均值静态相减，若光学和 GI 时间保持原值，其他阶段减半预计相当于整帧 13.18／12.54 ms，约 76／80 GPU FPS。实际联合调度需测定。120 FPS 仍按原计划检验完整默认档。这轮只完成预算测量及直接光初筛。

### 首交位置复用与不透明遮挡快路径

按同一预算把两处等价改动放到同一个候选。几何阶段把首交位置、视线方向和运动从 `hy_gbuffer` 直接传给储样初始化。直接光的内联查询遇到无裁切记录、也不与两个端点同实例的候选时，只读实例和距离就提交该遮挡物。仍继续查询更近的遮挡物，并保留同实例共边判定、光源排除、裁切覆盖和分数透射。核对 Burns 与 Hunt（2013）的可见性缓冲论文，检查保留首交记录供光学和 GI 共用的必要性。参考 Evgeny Makarov（NVIDIA，2023）简化常见命中路径的建议，以及 Microsoft DXR 和 Khronos Vulkan 对最近命中的定义。候选和已有记录接口均为 Tileink 实现。 [Burns、Hunt](https://jcgt.org/published/0002/02/04/) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery) · [Vulkan](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)

隔离构建以 `5f6dc3767` 和上节同一组已验证的实验实现为基线。RTX 4090／621.47，Bistro Outside 1920 × 1080，窗口移动回放起点 179，固定曝光 4.238182。硬件首交、191,446 个 OMM 三角形、六个光学事件、ReSTIR GI、两路 NRD 和 DLAA。60 帧预热、84 帧计时、144 帧实际呈现，计时后读回三个姿态。DX12 加载 Agility 620。首轮候选因宏出现在 `hy_gbuffer` 定义之后导致编译失败。修正声明顺序后用同一二进制倒序跑候选和基线。实际 DXIL 均为 DXC 1.8.2502.8。几何入口中的静态纹理读取指令由 76 处变为 74 处，直接光的 DXIL 由 129,384 字节变为 129,636 字节，仍有五处静态内联追踪。优化在两段均生效，静态指令数不代表每帧动态查询数。编译产物 `artifact/render-graph/receiver-shadow-dxil/`。

| 1080p 移动阶段 | 其他阶段合计 ms | 直接光 ms | 几何与储样 ms | 整帧 ms | GPU FPS | 整帧 P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 首轮基线 | 6.291 | 1.792 | 0.694 | 16.361 | 61.12 | 17.204 | — |
| DX12 复测基线 | 6.195 | 1.741 | 0.694 | 16.214 | 61.67 | 16.933 | 5681.5 |
| DX12 合并候选 | 6.250 | 1.760 | 0.694 | 16.365 | 61.10 | 17.995 | 5687.9 |
| Vulkan 基线 | 6.116 | 1.600 | 0.697 | 15.557 | 64.28 | 16.129 | 6187.3 |
| Vulkan 合并候选 | 6.138 | 1.618 | 0.689 | 15.619 | 64.02 | 16.441 | 6190.0 |

DX12 的两项目标阶段落在基线实测波动内，整帧 P95 本轮变高，未改动的光学续追均值也变高。按用户要求从基本持平的目标阶段进入 Vulkan。Vulkan 的几何与储样节省 0.008 ms，直接光增加 0.018 ms。两端的其他阶段都约 6.1–6.3 ms，距约 3.1 ms 的减半门槛还有约 3 ms。合并候选留在隔离副本，正式渲染器保持现有实现。本轮只测了 ReSTIR GI 的室外移动轨迹，未测其他间接模式、静止、帧间切换和小场景。

两端六对图的 RGB8 平均绝对通道差 0.0229–0.0242、P99 为 1。Vulkan 每张有 7–13 个像素的最大通道差超过 16，DX12 每张 0–1 个。目视检查前轮、路缘与窗户未发现新增结构差异。该检查只覆盖三个姿态。原始数据及裁图在 `artifact/render-graph/{dx12,vulkan}-direct-cost-restir-receiver-shadow-*`。

保画质的后续方向是检查信号生产与读取之间的派发、资源转换及可并行区间。NVIDIA NRD 4.18.0 明确把低分辨率降噪和 `REBLUR_PERFORMANCE_MODE` 列为画质取舍，本轮保留原参数。Jiho Choi（NVIDIA，2021）关于避免冗余屏障的指南、Vladimir Bondarev 和 Sriharsha Niverty（NVIDIA，2021）关于并行派发的指南用于检查另一条路径。旧的单队列提前派发已经试过，同帧独立队列重叠仍需验证资源寿命并通过首帧和删除后的光能测试。该方向的潜在重叠时间需要用整帧时间验证。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#performance-optimization) · [Choi](https://developer.nvidia.com/blog/advanced-api-performance-barriers/) · [Bondarev、Niverty](https://developer.nvidia.com/blog/advanced-api-performance-async-compute-and-overlap)

### 向全路径帧时靠拢的组合诊断

以重建分支 `2bef4a712` 的已采纳实现为基线，使用同一隔离回放构建。RTX 4090、驱动 621.47、DX12 Agility 620、自动选择 DXC 1.8.2502.8。Bistro Outside 原生 1920 × 1080，固定曝光和移动起点 179。每档预热 60 帧、测量 84 帧、窗口呈现 144 帧，另读回八个同姿态画面。混合档使用 ReSTIR GI、两路 NRD、DLAA。全路径使用 RayGen、1 SPP、六次总反弹、路径轮盘和 RR F。两种反弹计数覆盖不同光路。首轮脚本错误地用日志查找 RR 阶段名。应用已完成整帧和 PNG 读回，后验核对实际 GPU `reconstruct` 派发以及 `Rtxpt(F)` 配置。修正脚本后保留真实原始数据。

组合档同时把光学事件上限 6 调为 4，独立反射粗糙度上限 0.85 调为 0.4，直接光空间邻居 4 调为 2，同时打开有补偿的 ReSTIR GI 第二段轮盘和玻璃后漫射扩展轮盘。保留硬件求交、透射层设置、分辨率与重建器。没有增加历史。这个候选改变实际覆盖范围及部分样本数，属于成本对照。Epic Games《Lumen Performance Guide》中的 0.4 是独立射线阈值，其产品对较粗糙反射还有近似回退。Tileink 实验只使用现有阈值。Pharr、Jakob、Humphreys（2023）用于核对轮盘补偿和路径上限，NVIDIA RTXPT README 用于确认统一路径追踪也可组合使用轮盘和缓存。Tileink 使用自身的实现和设置。 [Epic Lumen 性能指南](https://dev.epicgames.com/documentation/unreal-engine/lumen-performance-guide-for-unreal-engine?lang=en-US) · [PBRT 概率补偿](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [PBRT 路径追踪](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [NVIDIA RTXPT](https://github.com/NVIDIA-RTX/RTXPT)

| DX12 | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| 混合基线 | 16.403 | 60.96 | 17.246 | 5673.9 |
| 混合组合候选 | 14.270 | 70.08 | 15.231 | 5689.5 |
| 全路径 | 12.177 | 82.12 | 12.918 | 5206.5 |

组合平均省 2.134 ms，仍比路线相同的全路径多 2.092 ms，P95 多 2.313 ms。光学首段、续追、解析合计 6.138 → 4.655 ms，GI 4.033 → 3.615 ms，直接光 1.757 → 1.701 ms，合成引导 0.516 → 0.334 ms。这些差值反映整组工作量，不能归因给某一个设置。八帧整图 RGB8 平均绝对差为 7.93，路缘裁区为 16.60。检查整图发现地面和车身反光明显变化，玻璃的局部响应也不同。淘汰该组合，不扩到 Vulkan。对照 `artifact/render-graph/dx12-parity-bundle-motion-overview.png`，从左至右为混合基线、组合、全路径和放大五倍的绝对差。

第二个候选在隔离副本恢复 0.85 的反射覆盖，按相同三角形、位置及法线复用当前帧漫射照度，沿用既有路径着色作为失配回退。Evgeny Makarov（NVIDIA，2023）关于屏幕命中后复用漫射数据的讨论用于检查出射方向无关的部分。用户改为逐项测试时主动终止进程，候选未产生画面或帧时，不用于归因或合并。 [NVIDIA Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/#screen-space-data-sampling)

### 单项对照，光学事件上限六次与四次

只修改已有的 `Reflections::max_optical_bounces`，从六次到四次。反射粗糙度、透射层数、直接光邻居、轮盘、间接方案、分辨率和重建保持。沿用本节 RTX 4090 与 Bistro Outside 固定移动轨迹。各档预热 60 帧、测量 84 帧、呈现 144 帧并单独取八个同姿态。报告记录实际生效的光学事件上限。DX12 使用 Agility 620 和自动选择的普通 DXC 1.8.2502.8。Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）的 PBRT 路径追踪章节区分固定反弹上限与轮盘。Epic Games 的 Unreal Engine 5.9 Lumen 文档指出省略递归反射可能导致镜面区域变黑。这里只改变 Tileink 既有设置。 [PBRT 路径追踪](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Epic Lumen 反弹设置](https://dev.epicgames.com/documentation/unreal-engine/lumen-global-illumination-and-reflections-in-unreal-engine)

| 后端 | 光学续追 ms | 整帧 GPU ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 4.166 → 3.498 | 16.321 → 15.599 | 61.27 → 64.11 | 17.271 → 16.670 | 5680.2 → 5696.0 |
| Vulkan | 3.915 → 3.164 | 16.089 → 14.888 | 62.15 → 67.17 | 16.739 → 15.550 | 6192.2 → 6192.3 |

光学续追分别省 0.668 和 0.750 ms。Vulkan 其他阶段也有波动，整帧的 1.201 ms 不能全部归给续追。整图 RGB8 平均绝对通道差都约 0.05、P99 均为 1。放大看两个后端都丢了柱顶玻璃件内原有的绿色反光。DX12 变化最大的 24 × 24 区域平均差为 7.17 个色阶。所以不采用四次作为默认优化，也不将这项收益计入等画质目标。具体被截断的第五或第六事件尚未独立隔离。已有小场景未重跑，因为该档已在 Bistro 出现可见回退。原始记录与逐帧对比 `artifact/render-graph/{dx12,vulkan}-parity-bundle-optical-events-only-*`。

### 单变量自动跑批

同一个 Release 窗口回放构建一次，然后在同一 GPU 上串行跑各档。每档包含固定 60 帧预热、84 帧计时、144 帧呈现和独立的八个对位截图。Bistro Outside 原生 1920 × 1080，移动原点 179，固定曝光、六个光学事件的 ReSTIR GI 混合对照，两路 NRD、DLAA 和硬件 OMM。首尾各跑混合基线，通过其差异观察随运行顺序的波动。另外使用原生 1 SPP、六个总反弹、RR F 的全路径档比较目标帧时。各实验从同一原始基线出发。此前四次光学上限的结果纳入同批作为可重现的画质退步对照。

- 直接光空间邻居 4 → 2，初始候选和所有阴影查询逻辑维持。
- RELAX A-Trous 5 → 4，输入和其他 NRD 参数维持。
- 独立反射粗糙度上限 0.85 → 0.4，定位此前组合的路面反光变化。
- 光学事件 6 → 4，保持其他预算。
- ReSTIR GI 第二段采用既有有补偿的轮盘。
- 玻璃后完整漫射后缀采用既有有补偿的轮盘。
- 光学命中面与当帧接收面匹配时复用漫射照度，要求同三角形及既有位置、深度、法线和材质检查，未通过则沿原光路着色。
- 最终合成中同像素多种光学用途读取同一份记录，保留原精度、分支与合成运算。

光源邻域预算参考 Benedikt Bitterli 等（2020）的 ReSTIR 论文。NRD 4.18.0 将 A-Trous 迭代默认值设为五次。Epic 的反射阈值用于选择成本对照，Tileink 实验沿用自己的阈值语义。Pharr、Jakob、Humphreys（2023）给出轮盘概率补偿。Evgeny Makarov（NVIDIA，2023）用于核对漫射屏幕样本的复用条件，CUDA C++ Best Practices Guide 13.5 的减少重复访存原则用于审查同地址读取。Tileink 独立实现数据复用，保留外部 RTXDI 和 NRD SDK 的接口。 [ReSTIR](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [NVIDIA NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h) · [Epic Lumen](https://dev.epicgames.com/documentation/unreal-engine/lumen-performance-guide-for-unreal-engine?lang=en-US) · [PBRT 概率补偿](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/#screen-space-data-sampling) · [CUDA Best Practices](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/#using-shared-memory-to-avoid-redundant-transfers)

DX12 两个混合基线的均值为 16.377／16.211 ms，P95 为 17.394／17.059 ms；Vulkan 为 15.747／15.538 ms，P95 为 16.970／16.167 ms。表内节省时间以同后端两个基线均值的平均为参照。DX12 确认加载 Agility 620，两项着色器候选从实际缓存核对 DXC 1.8.2502.8。八项全部通过 DX12 的回放和配置检查。删除可见反光的两项和 P95 回退的玻璃后轮盘留在 DX12 初筛，另五项进入 Vulkan。

| 候选 | DX12 整帧 ms / P95 / 峰值 MiB | DX12 节省 ms | Vulkan 整帧 ms / P95 / 峰值 MiB | Vulkan 节省 ms |
| --- | ---: | ---: | ---: | ---: |
| 全路径 RR F 对照 | 12.147 / 12.909 / 5212.6 | — | 11.673 / 12.597 / 5553.4 | — |
| 直接光空间邻居 4 → 2 | 16.186 / 17.113 / 5676.0 | 0.107 | 15.506 / 16.092 / 6192.5 | 0.137 |
| RELAX A-Trous 5 → 4 | 16.278 / 17.097 / 5685.3 | 0.015 | 15.567 / 16.211 / 6195.7 | 0.076 |
| 独立反射粗糙度上限 0.85 → 0.4 | 15.414 / 16.231 / 5684.0 | 0.880 | — | — |
| 光学事件 6 → 4 | 15.609 / 16.478 / 5684.0 | 0.685 | — | — |
| ReSTIR GI 第二段轮盘 | 16.002 / 17.083 / 5684.1 | 0.292 | 15.223 / 16.078 / 6184.2 | 0.419 |
| 玻璃后漫射扩展轮盘 | 16.276 / 17.972 / 5684.3 | 0.018 | — | — |
| 光学同接收面复用 | 16.225 / 16.927 / 5684.0 | 0.068 | 15.863 / 16.884 / 6191.6 | −0.221 |
| 合成复用同像素光学记录 | 16.288 / 17.021 / 5676.0 | 0.006 | 15.606 / 16.134 / 6192.2 | 0.036 |

ReSTIR GI 轮盘两端均快于各自较快的混合基线，候选生成约省 0.37／0.42 ms。DX12 整帧 P95 落在两次基线之间，Vulkan 的 P95 低于两个基线。八张对应图的 RGB8 平均绝对通道差 DX12 0.441、Vulkan 0.439，P99 均为 3。检查车身和拱门保留原有轮廓和高光。DX12 路缘原始显示序列相邻帧差从 7.0711 变为 7.0953，包含相机运动。这只覆盖短轨迹，因此仍按已有默认关闭的预览参数处理。开启后距离全路径均值仍差 3.855／3.551 ms。

两个减光学预算的档分别去掉了路面宽反光和柱顶玻璃件绿色反光。直接光少两个邻居使目标阶段两端约省 0.05／0.07 ms，但整帧只领先较快基线约 0.025／0.032 ms，且局部照明样本变化大于基线波动。RELAX 阶段两端约省 0.08／0.09 ms，整帧均慢于各自较快一次基线，菜单灯周边的滤波也有变化。光学复用在 Vulkan 整帧退步。合成复用着色器的 DXIL 静态纹理读取从 46 降到 43，DX12 合成时间增约 0.005 ms，Vulkan 基本持平。除已有轮盘参数外，没有第二项同时显示两端明确整帧收益和通过此次画面复核，因此不再组合这些候选。此次没有修改生产代码、默认设置或用户面板。

批次脚本及数据在本机 `artifact/render-graph/{run-bistro-matrix.py,analyze-bistro-matrix.py,dx12-matrix-individual-*,vulkan-matrix-shortlist-*}`。每项裁图前两列为同姿态基线与候选，第三列为放大五倍的差分。仅覆盖 Bistro Outside 的一条移动轨迹，没有重复测试静止、其他 GI、Cycles 和游戏场景。

单变量对照之后曾准备独立验证总反弹上限。参考 PBRT 的散射顶点计数和 RTXDI 的 GI 储层布局。隔离回放构建缺少示例的测试支持文件，未进入 GPU 测量。用户随后取消，试验代码已撤回。上述单变量实测继续有效。 [PBRT 路径追踪](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [NVIDIA RTXDI ReSTIR GI](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)

### NRC 配置下的光学续追与整帧

以 `91f91d67e` 的渲染器源码为基线，NRC 使用本机 RTXGI NRC 0.16.0。Bistro Outside，RTX 4090／621.47，原生 1920 × 1080，同一移动起点 179、曝光、1 SPP、六个光学事件、NRC 两次反弹、191,446 个 OMM 三角形、两路 NRD 与 DLAA。每档预热 60 帧、计时 84 帧、窗口呈现 144 帧，之后另外读回八个姿态。前后各测一次基线。DX12 实际加载 Agility 620，候选与基线的光学 DXIL 都显示普通 DXC 1.8.2502.8。首次隔离构建缺目标声明，第二次暴露回放示例引用了实验专用接口。补齐目标和移除示例专用诊断后完成测量，未改渲染器基线。

候选只在透射系数大于零时生成介质边界与对应的透射 Fresnel。零透射的反射仍计算原材质 BRDF 的 Fresnel，也保留当前介质对光段的吸收、散射和起点偏移。闭合玻璃、全反射、薄片、阴影、选灯和训练预算沿用原算法。两端用同一独立副本比较。DX12 四个光学 DXIL 容器分别检查到 11 处静态内联求交指令，不据此估计每帧实际求交数量。

| 后端 | 档位 | 光学首段 ms | 续追 ms | 整帧 ms | P95 ms | 峰值 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 首次基线 | 1.609 | 4.265 | 15.108 | 16.283 | 5841.8 |
| DX12 | 候选 | 1.593 | 4.266 | 15.041 | 16.165 | 5839.8 |
| DX12 | 末次基线 | 1.600 | 4.205 | 15.051 | 16.444 | 5846.3 |
| Vulkan | 首次基线 | 1.562 | 3.859 | 14.947 | 15.666 | 6400.2 |
| Vulkan | 候选 | 1.495 | 3.853 | 14.696 | 15.469 | 6409.8 |
| Vulkan | 末次基线 | 1.513 | 3.818 | 14.676 | 15.418 | 6401.7 |

DX12 候选只比最快基线省 0.010 ms，Vulkan 慢 0.020 ms，续追均未稳定下降。八个对位姿态的候选 RGB8 平均绝对通道差是 0.115／0.133，前后基线互差 0.107／0.171，P99 全部为 1。帧幅没有提供采纳依据。候选留在隔离回放，正式着色器保持原版。结果及裁图 `artifact/render-graph/{dx12,vulkan}-matrix-nrc-opaque-optics-*`。

依据与署名见[相关资料](../research-credits.md#nrc-配置下的整帧优化)。本次从共享光学阶段入手，官方网络保持原接口。

### NRC 配置下的其余阶段批量对照

沿用上节的 Bistro 窗口、原生 1080p、硬件和时间窗口，各档实际启用 NRC，保持六个光学事件。每批前后各跑基线。三个用户关注的时间组合分别是两路降噪与漫射打包、首交和 G-buffer/储样、合成/重建及余项。余项按完整 GPU 帧扣除前两组、光学阶段、NRC 追踪和 SDK 更新查询、直接光阶段，含 NRC 信号整理、AO 与队列、提交和余下阶段。P95 直接从整帧样本排序取得。

- **信号融合**用 SDK 原有预测纹理作颜色输入，从已有的追踪前缀读取第一次间接命中距离。漫射打包时继续清理同样的 RGB，基础光照读取相同的颜色。删除一个整屏计算派发和一张 RGBA32F 中间图。DLAA、NRC 训练与查询、NRD 的信号保持。
- **GTAO** 在这个模式只产生独立 AO 值。像素 GI 的读取无需这个值，成片不使用基础光照缓冲的 AO 通道。候选在同一成片视图把半径设为零，接触阴影、选灯可见性、分层诊断和其他 GI 继续使用各自原配置。
- **RELAX** 用已有用户设置将 A-Trous 从 5 次改成 4 次，验证在 NRC 的信号方差下与此前 ReSTIR GI 试验是否不同。
- **首交**仅解除三角形数达到像素数时优先硬件首交的性能规则，继续使用现有光栅资格与硬件补查。**初始储样**将直接光初始候选 4 改成 2，空间邻居仍为 4。**重建**以 Tileink 原生 TSR 对比原生 DLAA，内部尺寸与显示尺寸均保持 1080p。初始储样、降噪迭代和重建方式是质量档对照。
- **组合**仅同时打开信号融合和跳过成片 GTAO。

| DX12 档位 | 目标阶段均值 ms | 整帧 ms | GPU FPS | 整帧 P95 ms | 峰值 MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 降噪批基线范围 | 信号整理 0.047、环境队列 0.285–0.287 | 15.008–15.071 | 66.35–66.63 | 15.659–15.767 | 5837.9–5842.5 |
| 信号融合 | 整理 0、漫射打包 0.288 | 14.969 | 66.80 | 15.686 | 5808.5 |
| 无成片 GTAO | 环境与队列 0.232 | 14.976 | 66.77 | 16.250 | 5850.6 |
| RELAX 4 次 | 漫射滤波 0.633 | 15.013 | 66.61 | 15.601 | 5831.9 |
| 首交批基线范围 | 首交和储样 1.131–1.133 | 14.962–15.043 | 66.47–66.84 | 15.668–16.139 | 5837.0–5841.9 |
| 光栅首交 | 首交和储样 2.733 | 16.507 | 60.58 | 17.198 | 5866.5 |
| 初始储样 2 个 | 首交和储样 1.084 | 15.031 | 66.53 | 15.820 | 5846.3 |
| 原生 TSR | 重建 0.306、合成 0.477 | 15.012 | 66.61 | 16.571 | 5711.3 |
| 信号融合加无成片 GTAO | 三组合计 4.394 | 14.944 | 66.92 | 16.007 | 5800.8 |

光栅首次确认实际运行，增加约 1.60 ms 首交与储样成本，按筛选规则不跑 Vulkan。原生 TSR 的合成与重建加总比 DLAA 少约 0.18 ms，整帧均值持平而 P95 变高。初始候选少两个只省约 0.05 ms 的几何与储样阶段，建筑和路面出现更大的采样差异。以初版 8 张对应帧的 RGB8 绝对通道差计，RELAX 4 次、首交、初始储样、TSR 的 P99 分别为 4、19、22、34。它们未超过保画质的候选表现，留在试验。组合的 8 张对应帧平均差 0.170，P99 为 1。最大 24×24 区域均值差为 1.48，基线两次互差最大为 2.38。复核整图、窗框、路缘和车辆边缘。只覆盖一条移动轨迹。

| Vulkan 档位 | NRC 整理 / 环境队列 ms | 整帧 ms | GPU FPS | P95 ms | 峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 首次基线 | 0.041 / 0.298 | 14.770 | 67.71 | 15.554 | 6408.2 |
| 信号融合 | 0 / 0.298 | 14.718 | 67.94 | 16.179 | 6375.6 |
| 无成片 GTAO | 0.041 / 0.229 | 14.557 | 68.69 | 15.483 | 6409.7 |
| 信号融合加无成片 GTAO | 0 / 0.230 | 14.506 | 68.94 | 15.202 | 6374.5 |
| 末次基线 | 0.041 / 0.297 | 14.615 | 68.42 | 15.537 | 6416.2 |

| 组合阶段，前后基线均值 → 候选 | DX12 ms | Vulkan ms |
| --- | ---: | ---: |
| 两路降噪和漫射信号打包 | 1.637 → 1.628 | 1.624 → 1.614 |
| 首交、G-buffer 和储样 | 1.132 → 1.130 | 1.116 → 1.109 |
| 合成、DLAA、剩余阶段和提交 | 1.764 → 1.635 | 1.890 → 1.758 |
| 三组合计 | 4.531 → 4.394 | 4.628 → 4.481 |
| 完整 GPU 帧 | 15.003 → 14.944 | 14.693 → 14.506 |

Vulkan 组合比最快基线还省 0.109 ms，DX12 只省 0.018 ms。Vulkan P95 比较低的一次基线再少 0.335 ms，DX12 P95 落在两次基线之间。组合峰值显存比配对基线的平均各少约 39／38 MiB。删除的 1080p RGBA32F 中间图理论尺寸为 31.64 MiB，设备用量峰值还包含分配波动。Vulkan 组合八图的 RGB8 平均绝对通道差为 0.144，P99 为 1，基线互差为 0.162，P99 同为 1。独立的信号融合 Vulkan P95 有一次回退。

本轮六种单项和一个组合为隔离回放，确认阶段工作可以削减。整帧提升的量级尚小，DX12 P95 没有稳定下降，组合暂留实验副本。没有进行生产接入或由此重写快照。原始计时与对比 `artifact/render-graph/{dx12,vulkan}-matrix-nrc-other-stages-*` 和 `dx12-matrix-nrc-camera-composition-*`，脚本 `run-nrc-frame-trial.py`、`nrc-stage-summary.py` 与 `analyze-bistro-matrix.py` 同目录。对比图各列依次为初次基线、候选、放大五倍的差分。研究与 SDK 署名见[相关资料](../research-credits.md#nrc-配置下的整帧优化)。

#### 正式接入验证

应用户要求采用组合。着色器明确绑定追踪前缀的命中距离，删掉 NRC 打包中间图和独立派发。GTAO 旁路只在实际 NRC 成片视图生效，保留独立 AO 视图。SDK 继续在自己的输出合成预测光。

Release 着色器检查验证打包和两种基础光照入口。第一次单测发现消费阶段特化未启用，改由帧配置传入后通过。DX12、Vulkan 确认实际启用 NRC、NRD、DLAA，各运行 `textured_mesh_light` 和 `vitrine_liquid_glass` 两张原生 1080p 图，均通过。DX12 正确性测试使用系统 SDK 616，与测试性能的 Agility 620 分开记录。灯面测试两端与旧 NRC 图逐像素一致，液态玻璃 Vulkan 逐像素一致。库内没有旧的 DX12 NRC 液态玻璃图，新 DX12 对旧 Vulkan 的 RGB8 平均绝对差为 0.0159，P99 为 1。对照已保存的 Cycles 8192 SPP 图复核，展柜保留旧版颗粒。拼图在本机 `artifact/render-graph/nrc-production-snapshot-comparison.png`，列顺序为旧版、正式接入、Cycles。

## 依据与署名

- Microsoft，[Timing (Direct3D 12 Graphics)](https://learn.microsoft.com/en-us/windows/win32/direct3d12/timing) 与 [Queries (Direct3D 12)](https://learn.microsoft.com/en-us/windows/win32/direct3d12/queries)。用各队列频率转换 GPU 时间戳，并保留现有查询寿命。
- Khronos Vulkan 工作组，[vkCmdWriteTimestamp2](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdWriteTimestamp2.html)。核对阶段边界的时间戳含义。Tileink 独立实现帧图标签，两端调用原有计时器。
- Juha Sjoholm，NVIDIA，2022，[Best Practices for Using NVIDIA RTX Ray Tracing (Updated)](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)。参考减少着色器运行中的无关分支和存活状态。Alex Dunn，NVIDIA，2019，[Tips and Tricks: Ray Tracing Best Practices](https://developer.nvidia.com/blog/rtx-best-practices/)。用于核对复杂光线着色器的局部工作和调度成本。这两项建议无法预测本机的实际收益。
- Samuli Laine、Tero Karras、Timo Aila，2013，[Megakernels Considered Harmful: Wavefront Path Tracing on GPUs](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)。调度与存活状态的背景。结合项目已有的[队列试验](bistro-hybrid-lanes.md)与[光学分拆试验](bistro-hybrid-transport.md)，本轮验证在现有派发内省掉多余工作。
- NVIDIA CUDA 团队，[CUDA C++ Best Practices Guide 13.5](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/#shared-memory)。参考减少重复读取的原则。层级索引和已加载的接收面数据由 Tileink 自行复用。
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026，[Split Radiance Cascades v2](https://arxiv.org/abs/2607.20384v2)与 entropylost 维护的[参考工程 Chandra](https://github.com/entropylost/chandra)。核对从可见表面追踪，并按命中距离分配稀疏区间的原始设计。此次保留间隔划分和每个区间的估计量。文章结果未用于推算 Tileink 的 Bistro 帧时。
