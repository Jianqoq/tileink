# 粗玻璃全路径的选灯与阴影求交

基线为 Tileink `e54c8ccc1`，复用 [Falcor 对照小房间](rear-transmission-gi-reuse.md#falcor-全路径耗时差距的拆分)。同机位，132 个三角形，12 个发光三角形，无独立环境光。玻璃厚 3 cm，IOR 1.5，粗糙度 0.20。RTX 4090，驱动 621.47，DX12，原生 1920×1080，1 SPP，反弹上限 6，NEE 和 MIS 开，轮盘、降噪、重建和累积关。Tileink 确认加载 Agility 620，普通计算着色器用 DXC 1.8.2502.8，无 SER。首轮使用已安装编译器路径，确认轮把同一编译器放到自动查找位置。Falcor 9.0 使用随附 Agility 717、Slang 和带 SER 的 MinimalPayload。下列 FPS 从平均 GPU 时间换算，均不含窗口呈现。

## 同一条光路的源码对照

| 环节 | Falcor 9.0 | Tileink |
| --- | --- | --- |
| 选择网格灯 | 默认 `LightBVH`，`generateLightSample` 采一次，`sampleLight` 检查允许的半球。 [配置](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.h#L168) · [选灯](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L553) | `ti_propose_at` 默认五候选，逐个求 BSDF PDF 并选择一个；`ti_at_mass` 同时用于直接光和 BSDF 命中灯的 MIS。 [连接](../../../src/shaders/sampling/scene/connections.hlsli#L363) · [质量](../../../src/shaders/sampling/scene/nee_at.hlsli#L69) |
| 发射阴影线 | `handleHit` 在可见性前求 `evalPdf` 与 `eval`。加权响应为正才调用 `traceVisibilityRay`。 [阴影调用](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L1041) | 本场景的原始全路径先用 `ti_lit_side` 做便宜筛选，然后验证选中样本，再求最终响应。 [直接光积分](../../../src/shaders/sampling/scene/reference.hlsli#L954) |
| 续追求交 | `computeRayOrigin` 沿几何法线偏移到出射一侧，按材质不透明性建 BLAS。MinimalPayload 用 `HitObject::TraceRay`，可按材质提示重排。 [起点](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/ShadingData.slang#L73) · [BLAS](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L2877) · [续追](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L212) | `ti_query_segment` 对有起点或终点图元的射线请求候选，在着色器里检查 `ti_self` 与 `ti_inward_contact` 后提交。实体玻璃的起点另有折边和介质保护。 [候选](../../../src/shaders/sampling/scene/query.hlsli#L454) · [起点](../../../src/shaders/sampling/scene/media.hlsli#L246) |
| 散射和路径权重 | `StandardBSDF::sample` 对选中的单波瓣返回权重，同时计算 MIS 用的混合密度。粗糙玻璃从所采微表面法线直接计算权重。 [StandardBSDF](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang#L288) · [镜面与透射](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/SpecularMicrofacet.slang#L312) | `ti_sample_lobe` 生成方向后求混合密度，`ti_response` 对该方向求所有有响应的波瓣，粗糙玻璃额外求两侧能量补偿。积分器再计算 `f / x.pdf`。 [采样](../../../src/shaders/sampling/scene/light_scatter.hlsli#L46) · [响应](../../../src/shaders/sampling/scene/response.hlsli#L43) |

这套 Falcor 配置的一个灯样本与 Tileink 的一个胜出样本都最多发射一条阴影线。每顶点入选前实际评估的工作量不同。去掉双方的表面 NEE 后仍有 1.22 ms 差额。替换 Tileink 的遍历入口并保留原候选判断会更慢，详见下文。

## 着色器分段

单独编译 NVAPI GPU 全局计时器版本，采样每个 8×8 像素块的一个像素，读回第 130–132 帧。计时覆盖一个调用到返回的线程耗时，包括等待和发散。百分比相对同一批采样位置的完整路径着色器计时。它们不是 GPU 各阶段毫秒数，不能直接乘整帧时间或用于跨架构比较。每像素调用数按 32,400 个采样位置归一。空标记约占记录总时长 0.01%，带插桩整帧约 6.81 ms，性能表使用独立的无插桩构建。

| Tileink 区间 | 采样时长占比 | 每像素调用 |
| --- | ---: | ---: |
| NEE-AT 候选生成与打分 | 23.87% | 5.69 |
| 续追最近命中查询 | 12.48% | 5.63 |
| 直接光遮挡查询 | 8.95% | 5.13 |
| 主光线查询 | 0.90% | 1.00 |
| 材质和顶点属性求值 | 5.04% | 6.25 |
| 另外的命中几何解析 | 2.04% | 6.25 |
| BSDF 采样与响应 | 13.36% | 15.38 |
| 其余着色、路径状态及计时开销 | 33.36% | |

Falcor 的 GPU 整帧为 2.447 ms，首交 V-buffer 0.104 ms，`tracePass` 2.167 ms。单独开启 PixelStats 的三帧均值为每像素 5.36 次续追和 2.11 次阴影查询，两者均不含独立首交。Tileink 的 NEE-AT 五个候选共用最后一次可见性检查，所以候选计算次数与阴影射线次数应分别看。

Falcor 按 BSDF 支持的半球筛选光源，并在 `any(Lr > 0)` 后才调用阴影查询。默认关闭介质内部的上半球采光，仍保留受支持的透射半球。Tileink 当前这条路径先测试选中候选的可见性，再求最终的物理响应。候选打分给 BSDF PDF 一个正下限以保证提议支撑，所以得到正的储样权重不等于最终的直接光贡献为正。把整套 BTDF 和光照重新算到每一条被挡住的光路也有代价，见下表的前置响应试验。

在 Falcor 中只切换 `useLightsInDielectricVolumes`，关闭 / 开启时的阴影为 2.107 / 2.144 次每像素，续追均为 5.356 次，整帧 GPU 均值 / P95 为 2.382 / 2.693 和 2.444 / 2.805 ms。介质内反射半球规则只占两套程序的阴影次数差的一小部分。首个诊断调用第二次 `updatePass` 时丢了之前传入的反弹设置，结果作废。另一次编译出现 Slang 的 `reference to deleted symbol`。最终在创建渲染阶段时一次性传入全部参数，断言实际反弹、轮盘和介质开关，两档各使用自己的缓存和进程。

## 性能消融与验收

各变体预热 60 帧，性能探针统计之后 120 帧，粗玻璃的四轮测量按基线、候选、候选、基线或反向顺序运行。表中每套配置合并两轮；单候选只跑一轮。候选保持原 BSDF、可见性和随机序列；单候选保留 MIS，但改了估计器及选灯反馈，只用于定位耗时。

| 试验 | 基线均值 / P95 ms | 候选均值 / P95 ms | 结论 |
| --- | ---: | ---: | --- |
| 将候选共用的局部视向移出循环 | 6.391 / 6.631 | 6.373 / 6.615 | 收益约 0.02 ms，撤掉。区别于 Bistro 带 RR 的同类旧试验，本轮是无重建粗玻璃。 |
| 不透明最近命中先用硬件，若被原端点或介质接触判定拒绝则重查 | 6.467 / 6.801 | 6.396 / 6.672 | 两次基线相差 0.12 ms，未确认稳定收益，撤掉。镜面折叠边和介质接触的判定保持原样。未读取重查率。 |
| 先做完整直接光 BSDF，只对有响应的胜出候选发阴影线 | 6.460 / 6.759 | 6.466 / 6.715 | 整帧无稳定收益，撤掉。独立的射线减量未测。 |
| 实心遮挡一经确认立即返回 | 6.577 / 6.961 | 6.124 / 6.383 | 原编译器路径，四轮的第一条基线较慢。 |
| 实心遮挡确认轮 | 6.514 / 6.801 | 6.204 / 6.533 | 自动发现同版 DXC，保留。153.5 → 161.2 GPU FPS。 |
| 单候选、关闭 NEE-AT 反馈 | 6.204 / 6.533 | 4.840 / 5.078 | 确认这组场景约 1.36 ms 来自多候选及反馈，保留生产配置原有五候选。 |

在修复后分别给五候选与单候选再采三帧计数。阴影由每像素 5.132 降至 2.555，续追同为 5.632，材质求值同为 6.247 次。即使五候选最后只验证一个灯样本，它也比单候选更容易选到一个需要遮挡查询的样本。原有阴影数差的约 85% 随这一项消失。单候选仍比 Falcor 慢约 2.4 ms，不能将剩余差额归给阴影查询数量、介质开关或纯材质读取。两套主着色器仍有不同的路径状态、BSDF 实现、求交入口与 GPU 调度。本轮没有给 Falcor 内部相同子程序加计时，无法把这 2.4 ms 精确分配到它们。

另以相同场景和反弹上限分别完全关闭两边的表面 NEE。Tileink 为 2.576 / 2.959 ms，Falcor 为 1.361 / 1.633 ms。Falcor 的阴影计数确认为零，续追仍为 5.356 次每像素。Tileink 的诊断构建去掉表面选灯及其遮挡调用，保留 BSDF 续追和命中发光体的路径。关 NEE 后仍相差约 1.22 ms，因此直接光之外的着色和续追成本也要计入。消融会改变直接光与路径着色器的编译结果，其差值只能界定阶段范围。

保留项在无 alpha 裁切且关薄片透光的 DXIL 全路径中，于第一个通过区间、NEE 遮挡排除、出发面及目标面判定的遮挡返回零透过率。命中第三个物体时无法触发任何端点排除，直接省去图元索引、重心坐标和光线查询提交。浮点覆盖、薄片透射、混合光追和 Vulkan 继续走各自已有的分支。此变化不新增完整路径、阴影查询、缓存或 GPU 资源，优化的是既有阴影查询的着色器工作。未单独采显存。

DX12 Release 单线程回归 `merged`、`near_mesh_light_occlusion`、`textured_mesh_light`、`vitrine_clear`、`leaf_back_light`、`atmosphere_day`。12 张 1080p 的 1 / 4 SPP PNG 与之前同配置快照逐字节相同，粗玻璃原机位也是同一 PNG。沿用已有 Cycles 参考。工作区格式检查、Release Clippy 和最终 diff 检查通过，Clippy 报告 22 个既有警告。Vulkan 未跑。原始计时、编译日志、输出图和本地插桩脚本位于 `artifact/rear-gi/falcor/` 的 `stage-profile`、`profile-after`、`binary-shadow-dx12`、`binary-shadow-confirm` 等目录。

## 续追求交和出发面复用

同一小房间、机位、粗糙度 0.20 和 DX12 工具链，Tileink 以 `e54c8ccc1` 加上一节的阴影优化为基线。保持原生 1080p、1 SPP、6 跳和无重建。新增两套关闭表面 NEE 的隔离计时，使用各自的 NVAPI 全局计时器，每个 8×8 块采一个像素，各读回三帧。Falcor 沿用 MinimalPayload 和 SER，`HitObject::TraceRay` 前后计时。Tileink 在 `ti_trace_from` 前后计时，包含非不透明候选的着色器验证。表里的微秒是样本线程内等待和工作合计，既非硬件独占时间也非 GPU 帧时。

| 区间 | Tileink，µs | Falcor，µs | 归一方式 |
| --- | ---: | ---: | --- |
| 续追最近命中 | 2.737 | 1.317 | 每次续追，分别约 5.63 / 5.36 次每像素 |
| 命中几何、材质 | 10.35 | 6.23 | 每像素。Tileink 合计属性、材质和独立几何解析，Falcor 合计几何装载与 BSDF 实例属性装载。 |
| BSDF 散射 | 13.24 | 5.50 | 每像素。Tileink 单独计样本与响应，Falcor 计 `generateScatterRay`，含该例的状态更新。 |

Falcor 的线程计时跨 SER 时还包括重新调度的等待。比较两套线程时间只能定位重工作区间，不能把差值加减得到整帧差。隔离 Falcor 插桩首次读回失败，随附 Python 缺少 NumPy。改用程序自带的 EXR 捕获后，默认 RGB 输出不含总计时通道；显式捕获 RGBA 并用 FreeImage 读回浮点像素后成功。装载着色器目录在每次运行结束时恢复。

在 Tileink 中，接受续追候选时，同实例的折边要用出发面的平面排除数值自交。材质属性已经用这两个世界空间边向量计算过相同的叉积，通用路径原先把它清零，导致求交时再读一次出发三角形。缓存平面能先排除明显离面的候选，接近折边的候选仍由原本的 `ti_split_edge` 判定。也单独验证了把无贴图原始路径的续追命中定位推迟到材质求值，借用同一份属性顶点数据。

| 粗玻璃 DX12，生产 NEE-AT 五候选 | 基线均值 / P95 ms | 候选均值 / P95 ms | 结论 |
| --- | ---: | ---: | --- |
| 延后命中几何到材质求值 | 6.203 / 6.566 | 6.046 / 6.303 | 单独有收益，最终撤掉。 |
| 通用 DXIL 路径复用出发面 | 6.210 / 6.513 | 5.938 / 6.142 | 单独有收益。 |
| 两项合用 | 6.178 / 6.518 | 5.956 / 6.281 | 合用无额外收益，空窗均值由 4.682 增至 4.732 ms。 |
| 支持实体介质的路径复用出发面 | 6.019 / 6.042 | 5.766 / 5.786 | 保留。166.1 → 173.4 GPU FPS。空窗均值 / P95 为 4.367 / 4.389 → 4.366 / 4.386 ms。 |

每次 60 帧预热、120 帧计时，粗玻璃各候选与基线交叠两轮。上表全部粗玻璃 PNG 与基线逐字节相同。生产改动只保留支持实体介质的 DXIL 路径上的出发面复用。顺序数学、独立边向量表示和可能被浮点索引舍入的大索引继续走原重算路线。这个优化复用已有计算，未改变 BVH、起点偏移、折边容差、弹射数、候选数、阴影线数量或 GPU 资源布局。

用隔离的同一个 Rust 快照测试，在 DX12 Release 单线程渲染 `vitrine_frosted`、`water_entry_submerged`、`glass_caustic`、`glass_absorption_depth`、`double_shell` 和 `near_mesh_light_occlusion`。为了覆盖原始路径，在这个临时构建中关闭 RR，分别运行基线和最终版本，1 / 4 SPP 的 12 张 PNG 全部逐字节相同。首次读回把显示纹理交给要求 RGBA32F 的读取器而失败，改用显示纹理正常的 PNG 保存路径。正式快照配置和参考图继续使用仓库版本。原始分段计时、回放和回归结果在 `artifact/rear-gi/falcor/continuation-profile/`。未测 Vulkan 或 Bistro。

参考 NVIDIA 的 Dirk Gerrit van Antwerpen（2023）《Solving Self-Intersection Artifacts in DirectX Raytracing》，以及 Carsten Wächter、Nikolaus Binder（2019）《A Fast and Robust Method for Avoiding Self-Intersection》，核对舍入界限、切触和起点偏移的区别。此次保留 Tileink 原折边判定，只复用同一平面。Louis Bavoil（NVIDIA，2025）关于 SER 和活跃状态的说明用于解释为何分段等待不可直接相加。Falcor 9.0 的 MinimalPayload 与 GPU 计时工具仅在 Falcor 隔离构建中使用。 [DXR 自交](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/) · [Wächter 与 Binder](https://research.nvidia.com/publication/2019-03_fast-and-robust-method-avoiding-self-intersection) · [SER 与活跃状态](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Falcor MinimalPayload](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang)

## 分离派发、求交和储样评分

本轮以 `e54c8ccc1` 加前两节的实心遮挡提前返回和出发面复用为基线。RTX 4090 / 621.47，DX12 确认加载 Agility 620，Compute 和常规 RayGen 使用自动发现的 DXC 1.8.2502.8，SER 变体另有 DXC 1.9.2609.5。仍用同一粗糙度 0.20 的房间、原生 1080p、1 SPP、6 跳、五个 NEE-AT 候选。各组预热 60 帧后量 120 帧，第二轮逆序。无下列调整额外发射完整路径或上调每个储样的阴影查询预算。

| 派发方式 | GPU 均值 / P95 ms | 同组队列基线 | PNG |
| --- | ---: | ---: | --- |
| 取消队列，单次 Compute | 5.746 / 5.766 | 5.771 / 5.796 | 与队列图不同 |
| 取消队列，单次 RayGen | 5.553 / 5.574 | 5.771 / 5.796 | 与单次 Compute 相同 |
| 取消队列，RayGen + SER | 6.819 / 6.854 | 5.771 / 5.796 | 两次重复不同 |
| 保留队列，只换首段 RayGen | 5.856 / 5.880 | 5.761 / 5.782 | 与基线逐字节相同 |
| 保留队列，只换续段 RayGen | 5.951 / 5.973 | 5.761 / 5.782 | 与基线逐字节相同 |
| 保留队列，两段 RayGen | 6.014 / 6.043 | 5.761 / 5.782 | 与基线逐字节相同 |
| 保留队列，续段 RayGen + SER | 6.518 / 6.563 | 5.761 / 5.782 | 两次重复不同 |

单次 RayGen 对同一路径的单次 Compute 快 0.19 ms。但相对现在的队列版本，它改变了路径切点与候选的状态保存，原始 PNG 不同。保留队列后仅改变派发入口，图像一模一样且更慢。当前的 SER 试验是已查询命中后用末跳位做重排提示，与 Falcor 在 `HitObject::TraceRay` 后传入命中对象和材质提示的方式不同。未给非确定像素归因，相关变体没有进入生产代码。早期相似的 DX12 与 Vulkan 结果使用 Bistro 和重建设置，本轮隔离了无重建粗玻璃与光线队列。

| 着色或求交改变 | 同组基线均值 / P95 ms | 候选均值 / P95 ms | 结果 |
| --- | ---: | ---: | --- |
| PDF 和响应避开零玻璃量的 Fresnel | 5.774 / 5.796 | 5.763 / 5.787 | 相同 PNG，增益约 0.01 ms。 |
| 纯透射材料避开未用的不透明能量积分 | 5.774 / 5.796 | 5.767 / 5.787 | 相同 PNG，增益约 0.01 ms。 |
| 前两项合用 | 5.774 / 5.796 | 5.757 / 5.779 | 相同 PNG，增益约 0.02 ms。 |
| RayQuery 预先排除程序化图元 | 5.760 / 5.783 | 5.736 / 5.753 | 相同 PNG，增益约 0.02 ms。 |
| 第三方实心命中先识别实例，再取接触属性 | 5.760 / 5.783 | 5.774 / 5.794 | 相同 PNG，更慢。 |
| 前两项求交改动合用 | 5.760 / 5.783 | 5.743 / 5.766 | 相同 PNG，收益小于仅加查询标志。 |
| 到反弹上限后只读常量自发光，未着色材料回原求值 | 5.769 / 5.795 | 5.924 / 5.943 | 相同 PNG，更慢。 |
| 上一项再把末端几何解析限定在回退路径 | 5.769 / 5.795 | 5.963 / 5.981 | 相同 PNG，更慢。 |

以上着色变体均排除。先前 Vulkan Bistro 查过类似的重心坐标裁减，此次用 DX12 小房间和当前出发面复用基线重测。末端绕开求值时仍保留网格灯命中 MIS、自发光和未着色表面，实际收益被额外分支和重新编译后的着色器抵消，本轮没有寄存器占用数据可分配其代价。

储样评分另试了三个仅影响选中候选的函数。五个候选的分布、获胜后的遮挡预算和 MIS 仍用真实 PDF。评分变化重算相应的储样倍率。常量和法线余弦仍乘上原光源估计、几何与提议质量项。顶点 Fresnel 变体将候选的方向 Fresnel 换为顶点视角的值，保留微表面密度和折射 Jacobian。比较各组连跑 128 帧的线性 RGB，以每 8×8 块一个像素计每像素时间方差，再汇总其均方根；另记录原始帧时。该检查只覆盖这间房的固定机位。

| RIS 评分 | GPU 均值 / P95 ms | 平均线性 RGB | 逐像素时间标准差的均方根 |
| --- | ---: | ---: | ---: |
| 原 BSDF PDF | 5.767 / 5.791 | 0.264048 | 0.41771 |
| 常量 | 5.656 / 5.675 | 0.264036 | 0.47714 |
| 法线余弦 | 5.658 / 5.680 | 0.263993 | 0.47557 |
| 顶点 Fresnel | 6.007 / 6.031 | 0.264059 | 0.41770 |

单次 1 SPP 图的平均辐射相近，常量和余弦的时序波动分别增加约 14.2% 与 13.9%。默认完整评分继续使用。证据在 `artifact/rear-gi/falcor/raw-dispatch*`、`bsdf-exact`、`query-exact`、`terminal-exact` 和 `ris-proxy`。

Justin Talbot、David Cline、Parris Egbert（2005）《Importance Resampling for Global Illumination》及 Benedikt Bitterli 等（2020）《Spatiotemporal reservoir resampling for real-time ray tracing with dynamic direct lighting》用于区分候选评分、提议概率、最终贡献与可见性。Bruce Walter 等（2007）和 Eric Heitz（2014）用于核对微表面 BTDF 的 Fresnel、Jacobians 和有效方向。Christoph Peters（2021）的多边形光源采样用于评估后续减少候选的途径，本轮没有切换该采样器。评分、遍历与试验脚本由 Tileink 独立实现。 [Talbot 等](https://diglib.eg.org/items/7b8d7c38-ee96-4415-acdd-3dd164fa8fad) · [Bitterli 等](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [Walter 等](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Heitz](https://jcgt.org/published/0003/02/03/) · [Peters](https://www.momentsingraphics.de/Siggraph2021.html)

## 原生 DXR 续追和生产查询标志复核

复用本报告的粗玻璃、自动工具链、五候选和 60 帧预热 / 120 帧计时。在隔离 RayGen 的队列续段用原生 DXR 遍历替代 inline RayQuery。Any-hit 沿用 Tileink 的出发面、折边和介质接触判断。经典 `TraceRay` 用 28 字节 payload 返回原始命中属性。DXR 1.2 的 `HitObject::TraceRay` 直接读取对象的重心坐标及命中属性。图像与原队列的 PNG 逐字节相同。

| DX12 续段入口 | 整帧 GPU 均值 / P95 ms |
| --- | ---: |
| inline RayQuery，保留队列的 RayGen | 5.951 / 5.973 |
| 经典 DXR `TraceRay`，一次短测 | 6.443 / 6.508 |
| DXR 1.2 `HitObject::TraceRay`，不重排，一次短测 | 6.662 / 7.188 |
| DXR 1.2 `HitObject::TraceRay`，用命中对象重排，一次短测 | 6.468 / 6.522 |

经典调用首次试验因遗漏 miss 着色器表记录而发生设备移除，补齐合法的空记录后复测成功。HitObject 两次编译尝试分别纠正 `GetAttributes` 的出参语法和 SM 6.9 payload 访问标注。随后发现串行脚本的试验环境变量泄漏并使下一次查询标志对照误启用了原生阶段，清理环境变量后重跑。以上无效尝试均不参与计时。重排版本在恢复原生产查询标志后短测，约 143.6 万个像素与不重排版本不同，8 位 RGB MAE 为 1.922。重排和不重排两个版本都比 inline RayGen 慢。原始对照在 `artifact/rear-gi/falcor/native-continuation-sbt`、`native-hitobject` 与 `native-hitobject-reorder`。该实现只在隔离构建中使用。参考 Microsoft DirectX 团队《DirectX Raytracing Functional Spec》1.2 的着色器表、payload 访问和 HitObject 重排约定。 [DXR 规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#hitobject-traceray)

单独将排除程序化图元的标志限定在无 alpha 裁切的 DXIL 全路径。相对上轮保留的出发面基线，粗玻璃两轮合计为 **5.990 / 6.306 → 5.960 / 6.401 ms**，一轮变慢，一轮变快。开窗对照一轮为 **4.483 / 4.786 → 4.415 / 4.755 ms**。同场景前后 PNG、6 个相关场景的 12 张原始 PNG 以及 2 个场景的 4 张 RR PNG 均逐字节相同。粗玻璃 P95 回退，候选标志从生产撤下。原始数据见 `artifact/rear-gi/falcor/continuation-profile/triangles-final` 和 `query-exact`。此前只放宽编译器浮点约束的 Bistro 试验不符合有效样本检查，本轮保留 `-Gis`。Chris Bieneman（Microsoft）的 HLSL《Math Modes》用于核对放宽全局约束和保留局部表达式顺序的差别。 [历史试验](bistro-transport.md) · [HLSL 提案](https://microsoft.github.io/hlsl-specs/proposals/0009-math-modes/)

## 局部灯表频数直接读取

同一台 RTX 4090、DX12 Agility 620、自动发现 DXC 1.8.2502.8，使用相同粗玻璃和生产五候选，60 帧预热、120 帧计时，在两轮中反转候选顺序。该表的基线包含上节排除程序化图元的试验标志。12 个网格灯图元可以把每个组的整数频数额外存入原本未用的高位。两种试验均保留原表的有序样本下标、每组频数、抽样概率与 MIS；不增加缓冲区、阴影线或光路。第一种在原排序后填频数，第二种用组内直方图与整数前缀和生成相同的有序样本。三种结果的 1080p PNG 逐字节相同。

| 生成及查询方法 | 整帧 GPU 均值 / P95 ms |
| --- | ---: |
| 基线，排序与分级读取 | 5.749 / 5.770 |
| 保持排序，直接读取频数 | 5.707 / 5.726 |
| 直方图生成有序样本，直接读取频数 | 5.710 / 5.728 |

最多节省约 0.04 ms。相对 Falcor 的差距很小，本轮没有将额外的灯表布局纳入生产。此前 Bistro #276、#297 试验改变分级搜索，仍使用原布局；本轮回答能否彻底绕过小表的多次依赖读取。证据在 `artifact/rear-gi/falcor/nee-dense`。Nikolay Sakharnykh（NVIDIA，2015）的组内直方图文章用于核对共享原子及争用，Guy E. Blelloch（1990）的《Prefix Sums and Their Applications》用于从整数频数检索有序样本。算法和打包独立实现。 [历史试验](bistro-rtxpt.md) · [Sakharnykh](https://developer.nvidia.com/blog/gpu-pro-tip-fast-histograms-using-shared-atomics-maxwell/) · [Blelloch](https://www.cs.cmu.edu/afs/cs.cmu.edu/project/scandal/public/papers/CMU-CS-90-190.html)

## 关闭 Falcor 的 LightBVH 再对照

在相同 DX12 粗玻璃用例中连测两轮，共每档 240 帧，第二轮逆序。Falcor 9.0 保持 MinimalPayload、SER、6 跳、MIS、每次一次选灯，运行时从 `PathTracer.properties` 断言当前选灯器。仅在诊断构建中让 Tileink 使用已有静态光源功率分布和单次选灯，此处关掉 NEE-AT 反馈。Tileink 两档同样使用上节的试验标志、Agility 620 与 DXC 1.8.2502.8。Falcor 继续使用随附 Agility 717 和 Slang。帧时统计不含画面读回与射线计数。

| 程序与采样器 | GPU 均值 / P95 ms | GPU FPS | 每像素阴影 / 续追 |
| --- | ---: | ---: | ---: |
| Falcor LightBVH | 2.411 / 2.498 | 414.7 | 2.107 / 5.356 |
| Falcor Power | 2.163 / 2.235 | 462.4 | 2.354 / 5.355 |
| Tileink 五候选 NEE-AT | 5.751 / 5.770 | 173.9 | 本轮未插桩 |
| Tileink 静态分布，单候选 | 4.404 / 4.418 | 227.1 | 本轮未插桩 |

Falcor 的功率抽样在多发约 0.25 条阴影线每像素时快约 0.25 ms，说明选灯器的工作和阴影数量都影响耗时。Tileink 从五候选降为单候选省 1.35 ms；两套功率加权的单候选实现仍相差约 2.24 ms。两边的采样器、概率和着色模型各自独立。本轮没有做单候选的画质等价验收，保留生产的五候选。旧的 2.555 条阴影线每像素来自同配置的早期独立诊断，不能当作本轮新计数。数据位于 `artifact/rear-gi/falcor/source-sampler`。使用 Falcor 9.0 的官方可选采样器与 PixelStats，未将 Falcor 的实现放进 Tileink。 [Falcor 采样器选择](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.cpp#L1350) · [Tileink 静态采样器](../../../src/shaders/sampling/scene/nee_select.hlsli#L42)

## 复用散射 PDF 的中间项

沿用粗玻璃 DX12 和默认五候选，均为交叠两轮、各预热 60 帧计时 120 帧。根据 Walter 等（2007）和 Heitz（2018），同一个出射方向的 BTDF 求值和 PDF 共享可见法线密度、方向 Fresnel 和折射 Jacobian。试验保存 PDF 中已经求出的单次透射项，响应函数沿用原能量补偿、透射率和遮蔽项。第二组也复用反射 VNDF，按几何半球确定中间项含义。导引改变几何法线或没有计算过该中间项时继续单独求值。两组没有改变估计器、光路预算和随机采样，比较图逐字节相同。

| 改动 | 同组基线 GPU 均值 / P95 ms | 试验 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 只复用直接光 BTDF 项 | 5.752 / 5.771 | 5.732 / 5.751 |
| 直接光与续追都复用 BTDF 项 | 5.752 / 5.771 | 5.694 / 5.712 |
| 撤掉程序化图元试验标志后复测 BTDF 两处 | 5.754 / 5.776 | 5.749 / 5.768 |
| 在干净基线上同时复用反射 VNDF 和 BTDF | 5.754 / 5.776 | 5.717 / 5.741 |

相对生产候选的增益约 0.04 ms。新增临时状态和两类波瓣的调试覆盖没有进入生产。原始证据在 `artifact/rear-gi/falcor/bsdf-parts` 与 `bsdf-lobes`。Falcor 9.0 对采样生成权重的组织方式用于解释路径的工作差异。本轮保持 Tileink 按混合密度求完整贡献，只独立实现中间项复用。 [Walter 等](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Heitz](https://jcgt.org/published/0007/04/01/) · [Falcor 的采样权重](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/SpecularMicrofacet.slang#L312)

## 按采中的散射项求续追权重

沿用同一 DX12 回放、RTX 4090、Agility 620 和自动发现的 DXC 1.8.2502.8，基线为 `e54c8ccc1` 加本报告保留的实心遮挡和出发面优化。五个灯候选、1 SPP、6 跳、无重建、无轮盘；每档 60 帧预热后两轮各计时 120 帧，第二轮反转顺序。在线性 RAW 中另取 96 帧，每 8×8 块固定取一个样本，计算全图平均 RGB 和逐像素时间标准差的均方根。时间统计和读回分离。

对于可加的散射项，设选中项的联合密度为 `p_j(ω)`，所有项的方向边缘密度为 `p_B(ω)`。续追用 `f_j(ω)|cos θ| / p_j(ω)`，连接灯与 BSDF 命中灯都继续用 `p_B(ω)` 计算原 MIS 权重。这样对每个方向先按标签取期望，会恢复该方向的完整散射积分。实体粗玻璃保留单次散射与宽角残余的两个提案。单次项用 VNDF 与响应中共有的 Fresnel、密度和折射 Jacobian 约掉后的权重；选中宽角项时仍使用原能量补偿表及该项的采样概率。采样方向、光锥、介质栈、反弹数和灯表算法沿用基线。每次抽样的权重会变，统计量用于检查可见方差。

| 场景与变体 | 均值 / P95 ms | 平均线性 RGB | 时间标准差均方根 |
| --- | ---: | ---: | ---: |
| 粗糙度 0.12，基线 | 5.713 / 5.734 | 0.248605 | 0.330980 |
| 粗糙度 0.12，仅玻璃 | 5.523 / 5.543 | 0.248601 | 0.331062 |
| 粗糙度 0.12，玻璃和不透明 | 5.361 / 5.382 | 0.248654 | 0.334160 |
| 粗糙度 0.20，基线 | 5.762 / 5.786 | 0.263973 | 0.413790 |
| 粗糙度 0.20，仅玻璃 | 5.575 / 5.597 | 0.263977 | 0.413809 |
| 粗糙度 0.20，仅不透明 | 5.992 / 6.016 | 0.264055 | 0.416659 |
| 粗糙度 0.20，玻璃和不透明 | 5.408 / 5.428 | 0.264045 | 0.416537 |
| 粗糙度 0.45，基线 | 5.869 / 5.890 | 0.306691 | 0.389448 |
| 粗糙度 0.45，仅玻璃 | 5.715 / 5.735 | 0.306698 | 0.390540 |
| 粗糙度 0.45，玻璃和不透明 | 5.546 / 5.565 | 0.306728 | 0.393983 |
| 开窗，基线 | 4.369 / 4.391 | 0.263699 | 0.118174 |
| 开窗，仅玻璃 | 4.370 / 4.392 | 0.263699 | 0.118174 |
| 开窗，玻璃和不透明 | 4.160 / 4.180 | 0.263786 | 0.127362 |

仅玻璃的三档平均亮度差都低于 0.003%，全图时间标准差增加最多约 0.28%。开窗把不透明材质也拆开时，时间标准差增加约 7.8%，相同 GPU 时间预计仍有更大的方差，因为方差和帧时的乘积增加约 11%。因此生产候选只包含可完整分解的纯粗糙玻璃，限制在无纹理的原始全路径，原有 delta、混合材质、Vulkan 和重建路径沿用完整响应。试验数据位于 `artifact/rear-gi/falcor/sampled-lobes`。

依据 Eric Veach（1997）第 9 章的 MIS 权重互补关系、Bruce Walter 等（2007）的微表面折射 Jacobian、Eric Heitz（2018）的 VNDF 权重约消以及 Falcor 9.0 的波瓣采样组织。试验独立求 Tileink 已有的单次和残余项，不采用 Falcor 的 BSDF 源码。 [Veach](https://graphics.stanford.edu/courses/cs348b-03/papers/veach-chapter9.pdf) · [Walter 等](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Heitz](https://jcgt.org/published/0007/04/01/)

采用生产约束后，粗糙度 0.20 的 GPU 均值 / P95 **5.759 / 5.783 → 5.677 / 5.698 ms**，约 **173.6 → 176.2 GPU FPS**。开窗 **4.363 / 4.383 → 4.360 / 4.377 ms**，渲染 PNG 逐字节相同。DX12 Release 用同一个单线程 Rust 快照入口跑 `vitrine_frosted`、`glass_absorption_depth`、`double_shell`、`water_total_internal`、`rough_mesh_light_grazing`。8 张原始图逐字节相同。毛玻璃的两张图改采中的散射项，灯、球和底板轮廓没有可见变化。相对既有 8192 SPP 降噪 Cycles 图，毛玻璃原始 1 SPP 的 8 位 RGB MAE 为 **29.850 → 29.868**，4 SPP 为 **25.052 → 25.071**。本次比较保留 Tileink 的原始采样噪声。主工作树的 Release Clippy 因 Cargo 扫描仓库时遇到访问限制而停止，同一源码的隔离工作树通过，有 22 条既有警告。格式和 diff 检查通过。输出位于 `artifact/rear-gi/falcor/sampled-lobes/regression` 和 `continuation-profile/glass-weight`。

## Falcor 每顶点五候选对照

使用相同粗玻璃 0.20、1080p、1 SPP、6 跳和相同硬件。Falcor 9.0 保持 MinimalPayload、SER、MIS 及默认静态光源设置。只在隔离的 Falcor 构建打开已有 LightTileRIS，将默认按深度减少的候选数改为每个符合条件的顶点固定五个。相对单次 LightBVH 的区别包括预采样、RIS 评分和 MIS，候选数对齐，采样器各自独立。首次 CMake / MSBuild 无编译进展，停止并恢复源文件。改用已配置项目的 MSBuild 直接构建 PathTracer 插件，复测后恢复 C++、运行时 Slang 和插件。插件 SHA-256 与试前一致。

| DX12 模式 | GPU 均值 / P95 ms | GPU FPS | 每像素阴影 / 续追 |
| --- | ---: | ---: | ---: |
| Falcor 单候选 LightBVH | 2.384 / 2.479 | 419.4 | 2.107 / 5.356 |
| Falcor 五候选 LightTileRIS | 3.262 / 3.366 | 306.5 | 4.966 / 5.356 |
| Tileink 五候选，按项求纯玻璃续追权重 | 5.677 / 5.698 | 176.2 | 另一次旧基线采集为 5.132 / 5.632 |

Falcor 五候选的灯样本预生成约 0.006 ms，`tracePass` 约 2.967 ms。预生成阶段存储灯面样本和属性。`GenerateSample` 仍对每个候选求接收方方向、BSDF 响应、PDF 和 MIS，并将胜者的响应与 PDF 交给 `handleHit`。Tileink 的 `ti_propose_at` 对每个候选现场生成灯面点、加载几何并以 BSDF PDF 评分，随后为胜者求完整响应和可见性。对齐候选预算后，帧时仍差约 **2.414 ms**。可见性计数接近，求交端点规则和采样分布各自独立。原始结果位于 `artifact/rear-gi/falcor/falcor-five`。 [Falcor LightTileRISHelper](https://raw.githubusercontent.com/NVIDIAGameWorks/Falcor/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang) · [Falcor 胜者着色与遮挡](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L1044) · [Tileink 候选循环](../../../src/shaders/sampling/scene/connections.hlsli#L411)

## 预生成灯面与胜者重建

以 `e54c8ccc1` 加本报告保留的三项优化为基线，粗糙度 0.20，RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，原生 1080p、1 SPP、6 跳、五候选，无轮盘、重建及累积。继续用同一机位，把 Falcor 9.0 的样本预生成和胜者重建分开验证。Falcor `PackedLoadedLightSample` 用 32 字节存灯样本编号、位置或方向、打包法线、光通量和 PDF。其候选评分用接收面信息和预生成数据，胜者才通过灯 API 在偏移后的出发点重建连接。NVIDIA RTXDI 的本地灯预采样也区分提议样本与接收面评分。

Tileink 的隔离原型独立预计算发光三角形边向量、面法线和峰值等常量，然后测试为每个灯面逐帧预生成 32 或 512 个等面积位置。各档保留原五次选灯及 BSDF PDF 评分、胜者可见性与 MIS，重建保留抽中位置的重心坐标。只缓存几何时继续使用原随机序列和运算顺序。缓存按双缓冲分别分配，12 个灯面时每份约 780 字节、6.9 KB 或 99.1 KB。原型仅覆盖能证明是纯网格灯且数量不超过 64 的场景。另有编译期确定不走回退的对照和单独的胜者重建对照。首次因原型分配的缓冲区大小未按 4 字节对齐而中止，修正后重跑。

| 方案 | 动态回退，GPU 均值 / P95 ms | 去掉回退分支，GPU 均值 / P95 ms | 线性平均 RGB / 时间标准差 RMS |
| --- | ---: | ---: | ---: |
| 原版 | 5.684 / 5.705 | 5.675 / 5.699 | 0.263977 / 0.413809 |
| 预计算灯面几何 | 5.841 / 5.864 | 5.738 / 5.758 | 0.263977 / 0.413809 |
| 每个灯面 32 个预采点 | 5.837 / 5.864 | 5.711 / 5.735 | 0.263961 / 0.416668 |
| 每个灯面 512 个预采点 | 6.039 / 6.061 | 未测 | 0.264083 / 0.423301 |
| 循环中只保留胜者标识、评分和槽位，循环后以原随机序列重建 | 未测 | 5.846 / 5.866 | 0.263977 / 0.413809 |

每档两轮，预热 60 帧计时 120 帧，组内反序。另读回 96 帧线性原图，每 8×8 块固定取一个像素。预计算几何和单独重建胜者的 PNG 与原版逐字节相同。32 和 512 点的时序波动分别多约 0.69% 和 2.29%。去掉回退仍有耗时差，几何计算省下的工作不足以抵消此原型的开销。关闭回退版本只用于拆分成本。各候选均未进入生产，也没有新增可调参数。原始结果在 `artifact/rear-gi/falcor/mesh-sample-pool`、`mesh-sample-static`。 [Falcor 样本布局](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/Lights.slang#L47) · [RTXDI Integration](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md) · [RTXDI Shader API](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/ShaderAPI.md) · [RTXDI Application Bridge](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RtxdiApplicationBridge.md)

## 阴影首命中的端点回退

Falcor 的 `traceSceneVisibilityRay` 在可跳过 alpha 测试的分支使用 `FORCE_OPAQUE` 与 `ACCEPT_FIRST_HIT_AND_END_SEARCH`，先由着色给出正确偏移的阴影线端点。Tileink 的通用查询通常用 `FORCE_NON_OPAQUE` 检查发起图元、灯面图元以及必要的介质或覆盖条件。本轮在可证明是二值实心遮挡的分支独立测试硬件首命中。命中无关的实心图元直接返回遮挡，未命中判为可见，命中必须排除的端点则回原候选查询。另一个变体把区间两端各移动一个浮点可表示值，仍保留端点验证和回退。

| 阴影查询 | GPU 均值 / P95 ms | 二次查询占比 | 额外查询 / 像素 |
| --- | ---: | ---: | ---: |
| 原版 | 5.683 / 5.707 | 0% | 0 |
| 硬件首命中，原区间 | 6.012 / 6.031 | 22.30% | 1.14 |
| 硬件首命中，严格内部区间 | 5.955 / 5.976 | 12.47% | 0.64 |

沿用上节的机位与配置，各档计时两轮。另在第 130–132 帧按每 8×8 块一个像素计数，每帧 32,400 个像素，计数帧排除在计时外。额外工作仅为阴影查询，不增加完整光路。原区间的 PNG 逐字节相同，改区间的 PNG 变化尚未定位。该方案在当前端点契约下更慢，两个变体均排除。原始结果在 `artifact/rear-gi/falcor/opaque-shadow-first`。 [Falcor inline 可见性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330) · [Tileink 候选查询](../../../src/shaders/sampling/scene/query.hlsli#L454) · [Microsoft DXR 查询标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags) · [Juha Sjoholm，NVIDIA，2022](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rt-ray-tracing-updated/)

## 对齐 DX12 运行时

同一 Tileink 隔离回放、同一渲染代码和路径预算，分别加载默认的 Agility 620 和机器上 Falcor 9.0 构建附带的 Agility 717 预览版。通过 DX12 测试宿主的加载日志确认实际版本。另在 717 上以诊断覆盖指定 DXC 1.9.2609.5，前两档使用自动 DXC 1.8.2502.8。各档两轮，预热 60 帧计时 120 帧，第二轮反序。首次脚本匹配 Agility 引导常量的正则错误，只构建了默认宿主，修正后重新执行。试验产物和版本日志在 `artifact/rear-gi/falcor/dx12-toolchains`，试后恢复隔离宿主源码。

| 本轮 Tileink DX12 工具链 | GPU 均值 / P95 ms |
| --- | ---: |
| Agility 620 + 自动 DXC 1.8 | 5.686 / 5.707 |
| Agility 717 + 自动 DXC 1.8 | 5.683 / 5.706 |
| Agility 717 + 显式 DXC 1.9 | 5.686 / 5.709 |

六次回放的 PNG 逐字节相同。运行时和编译器版本的均值差都在 0.004 ms 以内。这个对照排除了它们在当前 Compute 路径中足以解释 2.41 ms 差距的可能。Falcor 仍使用 Slang 编译和带 SER 的 MinimalPayload，本轮没有把这些因素视为相同，也没有更换默认工具链。 [Microsoft D3D12 Redistributable 规范](https://microsoft.github.io/DirectX-Specs/d3d/D3D12Redistributable.html) · [Microsoft Agility 版本](https://devblogs.microsoft.com/directx/directx12agility/) · [Shader Model 6.9 Retail](https://devblogs.microsoft.com/directx/shader-model-6-9-retail-and-more/) · [Agility 1.620 发布](https://devblogs.microsoft.com/directx/agilitysdk-1-620-retail-and-1-722-preview/)

## 合并续追命中与属性读取

Falcor 9.0 的 `handleHit` 把命中数据交给 `loadShadingData`，同一次 `getVertexData` 插值返回位置、几何与着色法线以及材质所需的顶点属性。Tileink 在 `ti_trace_from` 提交命中后原先先用 `ti_resolve_geometry` 读取三角形，随后 `ti_path_material` 又读三角形计算着色法线。继续验证这项工作的原因是上一轮独立的延迟命中解析随旧出发面实现合用时没有获得额外收益。本轮基线包含后来保留的实体介质出发面复用及粗玻璃散射权重，另补充开窗对照。 [Falcor `PathTracer`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L835) · [Falcor `LoadShadingData`](https://raw.githubusercontent.com/NVIDIAGameWorks/Falcor/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LoadShadingData.slang) · [Falcor `getVertexData`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.slang#L487)

沿用 `e54c8ccc1` 加已保留优化、RTX 4090 / 621.47、DX12 Agility 620 和自动 DXC 1.8.2502.8，粗玻璃 0.20 与同机位开窗，1080p、1 SPP、6 跳、五候选，无轮盘、重建和累积。每档两轮，每轮预热 60 帧计时 120 帧，第二轮反序。试验独立实现。首先检查原输入中的每个三角形，其三个法线均是同一个轴向单位向量，边向量的叉积与该法线共线，UV 都为零，实例变换为单位矩阵且无纹理。用该证据估算减少顶点属性工作的上限。然后保留原插值和布局，拆开合并命中解析与位置法线向量读取。旧 Bistro #390–392 测的是顶点布局、数据展开及光追重建，本轮保留原索引和字节布局，针对无重建的资料读取。 [Bistro #390–392](bistro-rtxpt.md#390392连续三角形属性与顶点步长分开验证)

| 方案 | 粗玻璃 GPU 均值 / P95 ms | 开窗 GPU 均值 / P95 ms | PNG 与同组原版 |
| --- | ---: | ---: | --- |
| 平面属性试验原版 | 5.673 / 5.696 | 4.368 / 4.386 | 同基线 |
| 同法线只读一次，保留插值顺序 | 5.667 / 5.691 | 4.350 / 4.370 | 逐字节一致 |
| 直接按几何面生成轴向着色法线 | 5.622 / 5.647 | 4.296 / 4.315 | 变化 |
| 轴向法线并合并命中解析 | 5.498 / 5.522 | 4.239 / 4.261 | 与仅轴向法线相同 |
| 原插值试验原版 | 5.687 / 5.710 | 4.371 / 4.391 | 同基线 |
| 将位置和法线改用相邻向量读取 | 5.710 / 5.731 | 4.394 / 4.413 | 逐字节一致 |
| 仅将命中解析合并到原着色属性读取 | 5.595 / 5.619 | 4.338 / 4.356 | 逐字节一致 |
| 向量读取加合并解析 | 5.606 / 5.629 | 4.348 / 4.367 | 逐字节一致 |

轴向法线原型里，粗玻璃改变 598,586 像素，显示域 RGB 平均绝对差 0.647/255；开窗改变 720,234 像素，差 0.618/255。其余可精确比较的输出逐字节一致。用一个法线取样带来的收益小并依赖输入证明，轴向法线改变了原归一化，向量读取更慢。淘汰这三种实现及其组合。保留原插值的合并解析有约 0.09 ms 的隔离收益。上述变体不增加完整光路和阴影查询。首次像素读回分析缺少 PIL，PowerShell Core 也未装载 System.Drawing.Common，随后用 Windows PowerShell 的 System.Drawing 完成。原数据位于 `artifact/rear-gi/falcor/flat-attributes` 与 `general-attributes`。

Evgeny Makarov（NVIDIA，2023）关于顶点流与光追数据访问的工程材料，以及 Louis Bavoil（NVIDIA，2025）关于跨光追阶段活跃状态的分析用于区分重复读取与缓存更多中间值的成本。本轮没有展开几何、压缩状态或引入新的 GPU 缓存。 [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

保留的实现以已有原始、无贴图、标准材质 DXIL 路径的编译条件限定合并范围。在使用差分、重建引导、薄片透射或顺序数学的路径上，消费者仍按各自的顺序读取几何。新分支用原始整数命中索引加载三角形，复用原 `ti_resolve_edges` 与材质属性插值。继续用相同配置做两轮逆序对照。再次验证采用同一个隔离测试二进制，只用临时诊断开关控制该分支。首次验证脚本用了 PowerShell 保留的变量名，尚未运行 GPU 即退出。改名后完成。 [命中解析](../../../src/shaders/sampling/scene/query.hlsli#L375) · [材质属性](../../../src/shaders/sampling/scene/attributes.hlsli#L20)

| 场景 | DX12 原始均值 / P95 ms | 合并后均值 / P95 ms | GPU FPS |
| --- | ---: | ---: | ---: |
| 粗玻璃 | 5.675 / 5.702 | 5.565 / 5.589 | 176.2 → 179.7 |
| 开窗 | 4.368 / 4.388 | 4.324 / 4.343 | 228.9 → 231.3 |

两组基线和候选的 PNG 均逐字节相同。DX12 Release 单线程使用同一个 `render_snapshots` 循环，隔离关闭 RR 和薄片直射以覆盖该路径，重渲染 `vitrine_frosted`、`double_shell`、`water_entry_submerged`、`glass_absorption_depth`、`atmosphere_terminator` 与 `near_mesh_light_occlusion`。两轮测试通过，12 张 1080p 的 1 / 4 SPP PNG 逐字节相同，复用原有 Cycles 8192 SPP 降噪参考。查看了毛玻璃展柜同一构图的灯、球和轮廓。测试源和已跟踪快照未修改。没有单采显存或复测 Vulkan、RR。原始对照及 PNG 位于 `artifact/rear-gi/falcor/shading-geometry`。粗玻璃与 Falcor 五候选的既有 3.262 ms 结果仍相差约 2.30 ms。

## 实体玻璃的折边保护

Falcor 9.0 的 `ShadingData::computeRayOrigin` 选择几何法线的一侧，`GeometryHelpers` 沿这一方向偏移浮点位表示。实现引用 Wächter 与 Binder 的 Ray Tracing Gems 第 6 章。Tileink 的实体介质在法线偏移之外，还要在折边附近把出发点推回三角形内部，嵌入物体的反射另有入射段回退。NVIDIA 的 van Antwerpen（2023）说明了沿法线投影浮点误差的方式，作为比较点。此次独立复用 Tileink 已有判定及偏移公式。 [Falcor `GeometryHelpers`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Utils/Geometry/GeometryHelpers.slang#L54) · [Wächter 与 Binder，2019](https://research.nvidia.com/publication/2019-03_fast-and-robust-method-avoiding-self-intersection) · [van Antwerpen，2023](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/)

原起点函数每次实体续追都读三角形、求三个边长并逐边比较。沿用粗玻璃 0.20 房间、机位、RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8、原生 1080p、1 SPP、6 跳、五候选，无轮盘、重建及累积。基线 `e54c8ccc1` 包含前文四项保留优化。每档两轮，每轮 60 帧预热、120 帧计时，第二轮反序。另对第 130–132 帧每 8×8 块采一个像素。三帧取到 158,415 次实体出发，其中一次需折边修正。现有嵌入面退避在该机位计数为零。计数帧从性能统计排除。

| 试验 | GPU 均值 / P95 ms | PNG 和同组原版 |
| --- | ---: | --- |
| 原版 | 5.578 / 5.600 | 同基线 |
| 读取三角形后按平方距离先判安全区 | 5.546 / 5.573 | 逐字节一致 |
| 着色阶段保留两条边供射线出发复用 | 5.594 / 5.615 | 逐字节一致 |
| 共享边向量加平方距离判定 | 5.595 / 5.616 | 逐字节一致 |
| 仅法线偏移，诊断折边逻辑的开销上限 | 5.395 / 5.416 | 变化 |
| 着色阶段判定试验原版 | 5.564 / 5.587 | 同基线 |
| 着色阶段仅对实体材质计算判定 | 5.510 / 5.528 | 逐字节一致 |
| 着色阶段计算判定，出发时只读一个布尔值 | 5.390 / 5.408 | 逐字节一致 |

最快的等价原型用材质已经读取的两条边和已有的叉积，求到边缘最小距离的保守下界。每条边的距离是该边对应的重心权重乘该边对应的高度。用最小权重和最长边高度给出统一下界，用 `2 × (|e|² + |f|²)` 上界最长边长度的平方。平方比较通过且有明确余量才沿用原法线偏移。极端尺度、无效下界和靠近边缘的命中走原修正。方案也保留嵌入反射回退。试验无新增完整路径、可见性或阴影查询，无新缓冲。证据在 `artifact/rear-gi/falcor/launch-offset` 与 `launch-early`。第一次脚本拼接产生未闭合的 HLSL 条件，首档未出图，修正后重跑。用于验证保守判定的独立着色器测试首次漏载共享函数，抽出单独的数学模块后重新验证。

生产版仅在已有命中合并的 DXIL 原始路径且支持封闭介质时启用。平方半径、边长上界和乘积均需处于正常浮点范围，安全比较使用四倍余量。实体命中可用布尔结果直接选择原来的法线起点，保留近边命中的既有重查、推回与后续求交。另采用把玻璃平移到画面外的对照，材质表仍有实体介质，检验运行相同着色器时在无实体命中的代价。 [安全判定与浮点保护](../../../src/shaders/sampling/scene/launch_offset.hlsli) · [续追起点选择](../../../src/shaders/sampling/scene/reference.hlsli#L1231)

| DX12 场景 | 原版 GPU 均值 / P95 ms | 优化后 GPU 均值 / P95 ms | GPU FPS |
| --- | ---: | ---: | ---: |
| 粗玻璃 | 5.571 / 5.594 | 5.384 / 5.406 | 179.5 → 185.7 |
| 开窗 | 4.329 / 4.349 | 4.329 / 4.350 | 231.0 → 231.0 |
| 玻璃在画外 | 5.024 / 5.046 | 5.023 / 5.048 | 199.1 → 199.1 |

三组各两轮的基线、候选 PNG 逐字节相同。DX12 Release 的独立 GPU 测试通过，覆盖内部点、三角形斜边和侧边、细长与退化三角形、反向绕序、极大平移和平方下溢。同一个 Release 单线程 3D 快照测试重渲 `vitrine_frosted`、`double_shell`、`water_entry_submerged`、`glass_absorption_depth`、`atmosphere_terminator` 和 `near_mesh_light_occlusion`，诊断构建关闭 RR 和薄片直射。两次测试通过，12 张 1080p 的原始 1 / 4 SPP PNG 逐字节相同。另查看了水下折射轮廓与原有 Cycles 8192 SPP 降噪参考。粗玻璃与原 Falcor 五候选的 3.262 ms 相差约 2.12 ms。未测显存和 Vulkan。原始结果位于 `artifact/rear-gi/falcor/launch-confirm`。

## Falcor 五候选的 SER 开关

Falcor 9.0、同一粗玻璃 0.20 机位、同硬件、同原生 1080p、1 SPP、6 跳和固定五个候选。沿用 Falcor 提供的 Agility 717 与 Slang。保持 MinimalPayload、MIS、关闭轮盘，独立进程仅切 `useSER`，由运行时属性验证。每档预热 60 帧，录制 124 帧，汇总后 120 帧，第二轮反序。每轮计时之外另记录 3 帧 PixelStats。之前的无 SER 对照用理想界面和原生单候选，本轮直接对齐有粗糙透射和五个候选的工作负载。

| Falcor DX12，五候选 | GPU 均值 / P95 ms | tracePass ms | 阴影查询 / 续追每像素 |
| --- | ---: | ---: | ---: |
| SER 关 | 3.643 / 3.680 | 3.339 | 4.966 / 5.356 |
| SER 开 | 3.282 / 3.376 | 2.971 | 4.966 / 5.356 |

同批 GPU 帧时差约 0.36 ms，计数相同。打开 SER 时，Falcor 使用 HitObject 和预测下一个命中是否结束、是否选灯、是否计算发光等的提示，重排之后在 RayGen 内处理命中。关闭时走 MinimalPayload 的普通追踪调度，因此这里测的是 Falcor 的整套切换效果。Tileink 5.384 ms 对比两档分别差 1.74 与 2.10 ms。该数值说明调度只解释差距的一部分，并不预言 Tileink 使用同一 API 的收益。Falcor 的改动在独立本机副本上完成，试验后插件 SHA-256 与试前相同。记录在 `artifact/rear-gi/falcor/falcor-five-ser`。 [Falcor MinimalPayload 调度](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L137) · [Falcor 提示位](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L282) · [Microsoft DXR SER 规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#shader-execution-reordering) · [Louis Bavoil，NVIDIA，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

## 直接复用采样微表面法线

Falcor 9.0 `SpecularMicrofacet::sample` 在采样粗糙反射或折射的方向后，直接用选中的微表面法线与透射余弦计算方向密度和样本权重。Tileink 已保留单次与残余散射的独立权重，上一轮只复用方向 PDF 的中间量。本轮区分两个问题。其一，从已有的 VNDF 法线和 Fresnel 计算条件密度，省去从方向反推半程向量。另一组还复用 Fresnel 返回的透射余弦来构造出射方向。其二，单独简化纯粗玻璃的选灯响应与着色波瓣初始化，沿用原始方向 PDF。新法线版本仍以单次和残余的混合密度做 MIS，且仍由原几何半球判定接受方向。接近折射率匹配、镀膜、薄片、混合波瓣和无效密度继续用原始算法。 [Falcor `SpecularMicrofacet`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/SpecularMicrofacet.slang#L327) · [Walter、Marschner、Li 与 Torrance，2007](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Heitz，2018](https://jcgt.org/published/0007/04/01/) · [Pharr、Jakob 与 Humphreys，2023](https://www.pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF)

基线 `e54c8ccc1` 加本报告的生产优化，包含实体玻璃出发点判定。同一粗玻璃 0.20 机位、RTX 4090 / 621.47，DX12 Agility 620 和自动 DXC 1.8.2502.8，原生 1080p、1 SPP、6 跳、五候选，无轮盘、重建与累积。各档两轮，预热 60 帧、计时 120 帧，第二轮反序。没有改变路径或阴影查询预算。

| 实验 | GPU 均值 / P95 ms | 同帧 PNG |
| --- | ---: | --- |
| 原版 | 5.384 / 5.407 | 同基线 |
| 复用采样法线和 Fresnel 求密度 | 5.385 / 5.407 | 改变 1 像素 |
| 再用同一透射余弦构造出射方向 | 5.390 / 5.414 | 与上档逐字节相同 |
| 只简化纯玻璃波瓣初始化和直接响应 | 5.480 / 5.503 | 与原版逐字节相同 |
| 复用透射余弦并简化纯玻璃响应 | 5.573 / 5.593 | 与法线复用档逐字节相同 |

微表面数据复用在当前 Tileink 内没有节省帧时，纯玻璃分支候选增加约 0.10 ms。各档淘汰，无新增生产代码。逐帧计时、对照 PNG 和只读像素比较位于 `artifact/rear-gi/falcor/sampled-microfacet`。实验按已公开的微表面方程独立实现。

## 同一 Tileink 着色器的 Slang 前端对照

沿用上述原始粗玻璃房间与运行条件。两份命中和续追阶段的 HLSL 来自同一个 Tileink 构建。对照使用原有 DXC 1.8.2502.8；试验先让本机 Falcor 随附的 Slang 2025.13.2 做 HLSL 前端和优化，再由同一个 DXC 以相同的 `cs_6_5`、`-O3` 与严格浮点标志生成 DXIL。Slang 输入使用原 HLSL，指定 compute、`sm_6_5`、精确浮点和 HLSL 输出。其他管线与运行时继续用原构建。 [Slang 编译命令](https://docs.shader-slang.org/en/stable/external/slang/docs/user-guide/08-compiling.html) · [Slang 编译器设计](https://docs.shader-slang.org/en/latest/external/slang/docs/design/overview.html)

首轮捕获函数名与 PowerShell 自带别名重名，改名后取得两份完整输入。首次装载 Slang 生成的 DXIL，原 ABI 校验发现输出名称带有 Slang 追加的后缀。随后根据声明寄存器只恢复资源名称，并恢复常量缓冲原有的声明形式和成员名。最终仍通过原运行时 DXIL 反射校验，绑定槽、成员类型和值保持一致。两档各两轮，预热 60 帧、计时 120 帧，第二轮反序。没有对采样、阴影查询、浮点参数或画质设置做消融。

| Tileink DX12 编译路径 | GPU 均值 / P95 ms | PNG |
| --- | ---: | --- |
| HLSL → DXC | 5.386 / 5.406 | 同基线 |
| HLSL → Slang → HLSL → 同一 DXC | 5.485 / 5.506 | 与原版逐字节相同 |

同一着色器经过 Slang 前端更慢约 0.10 ms。该结果排除了把 Tileink 现有 HLSL 简单交给 Falcor 附带的 Slang 前端即可获得速度差的解释。这里不比较 Falcor 的 Slang 原生实现和 Tileink 的 HLSL 所携带的不同状态。无生产工具链修改。原始及生成 HLSL、绑定映射、GPU 计时与图片位于 `artifact/rear-gi/falcor/slang-frontend`。

## Falcor 不透明图元的候选提交对照

使用 Falcor 9.0、同粗玻璃 0.20 机位、RTX 4090 / 621.47、附带 Agility 717 与 Slang、原生 1080p、1 SPP、6 跳、固定五个候选、MIS 和关闭轮盘。保持 MinimalPayload 与 SER 关闭。`common.gltf` 的 11 种材质 alpha 模式全部为 `OPAQUE`，几何均为三角形，因此可在隔离副本的阴影查询上强制报告非不透明候选、直接提交首个三角形。续追变体只对 `TraceRay` 加 `FORCE_NON_OPAQUE`，沿用 Falcor 原 any-hit 材质处理和原起点。各档两轮、预热 60 帧，录制 124 帧并取后 120 帧，第二轮反序。另读回每轮 3 帧 PixelStats，排除在计时外。 [Falcor MinimalPayload](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L305) · [Falcor 阴影查询](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330) · [Microsoft DXR 光线标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags)

| Falcor DX12 查询方式 | GPU 均值 / P95 ms | tracePass 均值 ms | 阴影 / 续追，每像素 |
| --- | ---: | ---: | ---: |
| 原版 | 3.654 / 3.772 | 3.343 | 4.966 / 5.356 |
| 阴影强制候选，首个三角形直接提交 | 3.583 / 3.626 | 3.275 | 4.966 / 5.356 |
| 续追强制候选，沿用 any-hit | 3.934 / 3.977 | 3.631 | 4.966 / 5.356 |
| 两项同时启用 | 3.867 / 3.914 | 3.561 | 4.966 / 5.356 |

续追让所有图元通过非不透明候选约增加 0.28 ms，包含 Falcor 的 any-hit 开销。阴影变体直接提交首个候选约快 0.07 ms，包含较短候选循环和编译结果的影响。本轮只计射线数，未采硬件计数，也未把 Tileink 的真实折边、端点和介质候选逻辑放进 Falcor，因此不把这些差值当成 Tileink 的单项成本。早先 Tileink 的不透明最近命中回退对照受基线波动影响。本次逆向试验确认让续追进候选处理有可测代价，剩余差距也需要继续检查着色和执行状态。产物在 `artifact/rear-gi/falcor/falcor-five-traversal`，Falcor 隔离插件及运行时着色器试后恢复。本轮所有生产渲染配置保持原样。

## 不透明续追的候选读取

Falcor 9.0 按材质设置 BLAS 的不透明标记，用几何法线偏移起点。原生续追让硬件提交不透明三角形，遮挡查询则可用首命中终止。Tileink 的续追保留原图元、共享折边和包围介质的接触检查。先前的硬件最近命中试验受基线漂移影响，本轮按 Falcor 的分工重测，并统计 Tileink 第一次硬件命中是否能直接采用。试验独立实现。 [Falcor 续追](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L305) · [Falcor 几何标记](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L2877) · [Falcor 起点偏移](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/ShadingData.slang#L73) · [Microsoft DXR Inline](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#tracerayinline-control-flow) · [Dirk Gerrit van Antwerpen，NVIDIA，2023](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/)

基线 `e54c8ccc1` 加本报告前面保留的优化。同一机位、粗糙度 0.20、RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8、原生 1080p、1 SPP、6 跳、五候选，无轮盘、重建和累积。每档两轮，预热 60 帧，计时 120 帧，第二轮反序。源端点和介质判定保持一致。各档 PNG 逐字节相同。

| Tileink DX12 续追变体 | GPU 均值 / P95 ms |
| --- | ---: |
| 原候选循环 | 5.386 / 5.407 |
| 硬件最近命中，被拒后重查原区间 | 5.355 / 5.375 |
| 同上，重用查询对象 | 5.360 / 5.382 |
| 单次查询，先判断候选所属实例 | 5.279 / 5.299 |

第 130–132 帧每 8×8 像素块取一个像素，共 547,418 条符合条件的续追。首次硬件命中有 76,763 条落在出发图元，占 14.02%，需要再遍历同一区间。本机位没有观察到第一次命中因折边或包围介质接触而被拒绝。这些检查仍参与试验。前两种变体最多增加一次续追查询，不增加阴影线或完整路径，节省约 0.03 ms。第三种变体先读取候选实例，仅出发或包围介质实例需要读取图元编号和候选距离。其他实例可直接提交，最终胜者再读重心坐标。该变体只遍历一次，不增加阴影线或完整路径。原始产物在 `artifact/rear-gi/falcor/nearest-replay`。

第三种实现限于已有命中合并的 DXIL 原始全路径。宿主必须确认没有 alpha 覆盖，且当前射线必须有出发图元、无灯面终点。影线、主光线、有 alpha 材质和需要重建引导的光路维持原查询。生产形态确认轮沿用同样的采样、工具链和计时设置。首次隔离脚本漏同步起点判定的头文件，基线未通过着色器编译，补齐与生产代码一致的依赖后重跑。 [续追查询](../../../src/shaders/sampling/scene/query.hlsli#L535)

| DX12 场景 | 原版 GPU 均值 / P95 ms | 候选 GPU 均值 / P95 ms | GPU FPS |
| --- | ---: | ---: | ---: |
| 粗玻璃 | 5.388 / 5.407 | 5.272 / 5.294 | 185.6 → 189.7 |
| 开窗 | 4.333 / 4.355 | 4.292 / 4.312 | 230.8 → 233.0 |
| 玻璃在画外 | 5.028 / 5.052 | 4.918 / 4.941 | 198.9 → 203.3 |

三组性能回放的 PNG 逐字节一致。DX12 Release 单线程、关闭 RR 和薄片直射，分别以前后版本运行同一个 `render_snapshots`。`vitrine_frosted`、`water_entry_submerged`、`glass_absorption_depth`、`double_shell`、`near_mesh_light_occlusion`、`atmosphere_terminator` 的 12 张 1080p 原始 1 / 4 SPP 图逐字节一致。保留第三种实现。粗玻璃与 Falcor 五候选关 SER 的 3.643 ms 仍差 1.63 ms，和开 SER 的 3.282 ms 差 1.99 ms。各应用有不同的采样器和起点约束，不能把剩余差值归到单个着色步骤。未测 Vulkan 或显存。确认轮产物在 `artifact/rear-gi/falcor/nearest-confirm`。

## 单次 RayGen 与 Local 队列对照

Falcor 9.0 的 MinimalPayload 在一个 RayGen 中完成一条相机路径。命中程序只返回打包交点和距离，路径状态留在 RayGen。Tileink 的同一原始粗玻璃路径按 40 像素高的区域维护 Local 队列，第二次散射后保存续段。本机位将 27 行区域拆成三个条带，每条带做一次前缀和一次续段派发。前一轮带标记的帧中，累计前缀 1.64 ms、续段 3.39 ms，复用同一个 63.28 MiB 路径缓冲。单次调度与分段调度的优劣取决于排队访存和着色器活跃状态的代价。Samuli Laine、Tero Karras 与 Timo Aila（2013）的波前路径追踪论文分析了复杂材质时分离着色的收益。Louis Bavoil（NVIDIA，2025）说明了跨求交活跃状态对 RTX 调度的影响。本轮在 Tileink 自己的内联查询上独立实现，保持着色和路径预算。 [Falcor MinimalPayload](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L49) · [Laine 等，HPG 2013](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

基线 `e54c8ccc1` 加本报告保留项，包括不透明续追的延后候选读取。RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8。同一粗玻璃 0.20 机位、原生 1080p、1 SPP、6 跳、五候选，无轮盘、重建或累积。每档两轮，预热 60 帧，计时 120 帧，第二轮反序。改变派发入口的变体用原始 D3D12 内联遍历，未开 SER。没有额外完整路径、可见性查询或阴影线。

| DX12 调度 | GPU 均值 / P95 ms | PNG | Local 路径缓冲 MiB |
| --- | ---: | --- | ---: |
| 三条带，第二次散射后压紧 | 5.269 / 5.292 | 基线 | 63.28 |
| 第一次散射后压紧 | 5.337 / 5.359 | 变化 | 63.28 |
| 第三次散射后压紧 | 5.057 / 5.076 | 变化 | 63.28 |
| 合并为一个完整条带 | 5.012 / 5.032 | 一致 | 189.84 |
| 三条带，头部字段按平面读写 | 5.234 / 5.256 | 一致 | 63.28 |
| 单次 Compute，保留原精度和着色变体 | 5.262 / 5.279 | 一致 | 0 |
| 单次 RayGen，保留原精度和着色变体 | 5.082 / 5.104 | 一致 | 0 |

移动切点时，NEE-AT 的距离编码发生在不同反弹，原始 PNG 随之变化。此轮未对差异逐像素归因。整屏队列快约 0.26 ms，路径缓冲须多占 126.56 MiB。路径记录改排布仅节省 0.035 ms。单次 RayGen 取消物化续段，使用原队列接续计算的距离精度，并留用已有命中合并和出发面偏移。原始结果在 `artifact/rear-gi/falcor/schedule-v1`。

首次生产形态回放使用已有 `no_scattering` 着色器变体判断是否适用。该变体还要求 `core_maps`，使无贴图粗玻璃仍执行了六个 `sampling_step`，两档计时均约 5.27 ms，不能作为单次派发的验收。改从材质表直接验证体散射是否为零，原着色器的自由程和吸收分支继续按原逻辑编译。在确认回放中检查派发计数。 [选择入口](../../../src/native/scene3d/sampling/scene/reference.rs#L740)

| DX12 确认轮 | 原版 GPU 均值 / P95 ms | 单次派发 GPU 均值 / P95 ms | 派发数 |
| --- | ---: | ---: | ---: |
| 粗玻璃，0.20 | 5.265 / 5.286 | 5.073 / 5.093 | 6 → 1 |
| 开窗，场景没有玻璃 | 4.286 / 4.308 | 4.287 / 4.307 | 6 → 6 |
| 玻璃移到画外，材质仍在场景内 | 4.914 / 4.937 | 4.983 / 5.006 | 6 → 1 |

三组前后 PNG 逐字节一致。玻璃移到画外后仍省路径缓冲，但全屏单调度比原版慢 0.069 ms。对照的 63.28 MiB 是续段缓冲本身的容量，未独立采整进程峰值显存。两次单线程 DX12 Release 快照测试中，`vitrine_frosted`、`water_entry_submerged`、`glass_absorption_depth`、`double_shell`、`near_mesh_light_occlusion` 和 `atmosphere_terminator` 的 1 / 4 SPP 1080p 原始图共 12 张逐字节一致。入口和资源绑定测试、格式及 Release Clippy 通过，Clippy 有既有警告。确认轮产物在 `artifact/rear-gi/falcor/schedule-confirm-v2`。粗玻璃距 Falcor 五候选的关 SER / 开 SER 版本仍差 1.43 / 1.79 ms。未测 Vulkan。

单次派发资格已验证材质没有体散射，路径仍编译了使用自由程与最近命中距离比较的通用分支。此对照只把已有 `TI_NO_SCATTERING` 变体扩到已知无散射的标准材质，折射和介质边界求交照常执行。先前 Bistro 的 `pruneVol` 用贴图、RR 和另一种着色器入口，本轮对齐粗玻璃的原始路径和新单次派发。PBRT 第四版对散射和吸收的区分用于核对该裁减的物理前提。相同场景、工具链、采样和两轮 60 帧预热 / 120 帧计时。以下各档 PNG 逐字节相同。 [Bistro 试验](bistro-transport.md) · [Pharr、Jakob、Humphreys，2023，PBRT §11.1](https://www.pbr-book.org/4ed/Volume_Scattering/Volume_Scattering_Processes)

| DX12 路径 | 粗玻璃均值 / P95 ms | 玻璃在画外均值 / P95 ms |
| --- | ---: | ---: |
| 原队列 | 5.273 / 5.294 | 4.916 / 4.939 |
| 队列，编译期去掉自由程分支 | 5.426 / 5.449 | 5.012 / 5.032 |
| 单次 RayGen | 5.087 / 5.106 | 4.990 / 5.018 |
| 单次 RayGen，编译期去掉自由程分支 | 4.923 / 4.948 | 4.706 / 4.724 |

同一裁减对原队列反而更慢。单次 RayGen 下快 0.16–0.28 ms，消除了玻璃在画外时的回退。该差额是整帧测量，不能直接分配给单个指令或寄存器。两个试验各自复用原光路和阴影预算，产物在 `artifact/rear-gi/falcor/schedule-free-flight`。

最终确认轮只在单次 RayGen 启用该裁减。遵循实际 GPU 能力和用户的 Compute 选择。三组各 240 帧的整帧成绩如下，所有回放 PNG 逐字节一致。单次 RayGen 直接省去 63.28 MiB 的续段缓冲。粗玻璃的采样阶段累计 GPU 标记时间约从 5.035 降至 4.672 ms。其余阶段仍执行原灯表反馈和显示。结果在 `artifact/rear-gi/falcor/schedule-confirm-v3`。

| DX12 原始路径 | 原版 GPU 均值 / P95 ms | 最终版 GPU 均值 / P95 ms | GPU FPS |
| --- | ---: | ---: | ---: |
| 粗玻璃，0.20 | 5.270 / 5.289 | 4.916 / 4.938 | 189.7 → 203.4 |
| 开窗，场景没有玻璃 | 4.290 / 4.309 | 4.289 / 4.309 | 233.1 → 233.2 |
| 玻璃移到画外 | 4.918 / 4.937 | 4.708 / 4.726 | 203.4 → 212.4 |

最终版单线程 DX12 Release 再跑相同六个场景。12 张 1080p PNG 逐字节一致。`vitrine_frosted` 的 1 SPP 记录确认由 Compute 切到 RayGen，4 SPP 及其余五个场景仍走兼容 Compute。入口单测、Release Clippy、格式和中英文网站构建通过。粗玻璃距 Falcor 五候选关 SER 的 3.643 ms 仍差 1.273 ms，距开 SER 的 3.282 ms 差 1.634 ms。

## 选灯循环的不变量与反馈读写

Falcor 9.0 的 LightTileRIS 在同一接收面上逐个评估预生成灯样本，胜者保留已求出的 BRDF 和 PDF。Tileink 继续从原 NEE-AT 表和原随机数生成同样五个候选。只比较三类可分离的工作。第一，按现有整数槽位规则提前读出五个索引，或只把全局表总数和起始地址提到循环外。第二，同一接收面的局部视线、GGX 的入射 masking 项和粗糙度系数只算一次。按 Heitz（2018）及 Walter 等（2007）的可见法线与折射密度公式，半程向量、有效半球、Fresnel、折射 Jacobian 和两侧残余分布仍按候选方向求值。第三，在选中灯的直接光反馈中复用已读出的全局提议概率，或把该像素的反馈票暂留在寄存器里。Talbot、Cline 和 Egbert（2005）的 RIS 用于核对评分、提议密度与最终权重的分工。Bavoil（NVIDIA，2025）用于检查额外活跃状态的代价。方案均独立实现。 [Falcor `LightTileRISHelper`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L67) · [Falcor `StandardBSDF`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang#L320) · [Heitz，2018](https://jcgt.org/published/0007/04/01/paper.pdf) · [Walter 等，2007](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Talbot 等，2005](https://diglib.eg.org/items/7b8d7c38-ee96-4415-acdd-3dd164fa8fad) · [Bavoil，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

以 `e54c8ccc1` 加本报告保留项为基线，首次在单次 RayGen 与无自由程变体合用的生产路径上复核。之前的中间项实验是复用一个方向的 BSDF 贡献与 PDF，本轮跨五个方向复用接收面数据。Bistro #255 曾比较过重建路径的全局概率复用和预取，本轮复测的是无重建的粗玻璃。RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8。同一粗玻璃 0.20 机位、原生 1080p、1 SPP、6 跳、五候选，无轮盘、重建或累积。每档两轮，各预热 60 帧计时 120 帧，第二轮反序。没有增加完整路径或阴影、可见性查询。两组中所有 PNG 与基线逐字节一致。 [Bistro #255](bistro-rtxpt.md)

| 接收面与灯表试验 | 整帧 GPU 均值 / P95 ms |
| --- | ---: |
| 同组基线 | 4.917 / 4.942 |
| 只复用接收面的 GGX 项 | 4.909 / 4.940 |
| 只复用全局表总数和地址 | 4.880 / 4.899 |
| 提前读五个候选索引 | 4.862 / 4.900 |
| 提前读索引和接收面项合用 | 4.801 / 4.820 |
| 展开五次循环 | 5.710 / 5.780 |

| 反馈试验 | 整帧 GPU 均值 / P95 ms |
| --- | ---: |
| 同组基线 | 4.917 / 4.947 |
| 只在结束写回储样票 | 4.963 / 4.983 |
| 合并票和重投影元数据，结束写回 | 4.962 / 4.988 |
| 复用胜出灯的全局概率 | 4.848 / 4.868 |
| 复用概率且在结束写回储样票 | 4.955 / 4.976 |

提前取候选不改变 Tileink 的灯面采样点，也不要求保存 Falcor 的灯样本布局。循环展开与延后写票均淘汰。试验测到的是整帧结果，尚无硬件计数可区分寄存器、占用率和访存的贡献。原始结果在 `artifact/rear-gi/falcor/nee-vertex` 和 `artifact/rear-gi/falcor/nee-vote`。

原型改成与原 PDF 共用计算函数后，复核两项收益能否叠加。粗玻璃四档的 GPU 均值 / P95 为原版 **4.914 / 4.937 ms**，提前读取加接收面复用 **4.790 / 4.808 ms**，单独复用反馈概率 **4.850 / 4.868 ms**，三者合用 **4.793 / 4.816 ms**。各档两轮共 240 帧，PNG 逐字节一致。反馈概率复用单独有收益，叠加后 P95 略回退，撤下该项。对照在 `artifact/rear-gi/falcor/nee-confirm`。 [接收面概率密度](../../../src/shaders/sampling/scene/bsdf.hlsli#L283) · [候选索引读取](../../../src/shaders/sampling/scene/nee_at.hlsli#L133)

最终版在默认五候选、最多三个局部候选的单次 DX12 RayGen 上启用提前读取和接收面复用。变更候选预算继续按原顺序逐次读取。生产形态复测采用两轮反序、每档 240 帧，三组前后图逐字节一致。原始数据在 `artifact/rear-gi/falcor/nee-confirm-final`。

| DX12 原始路径 | 原版 GPU 均值 / P95 ms | 最终版 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 | 4.921 / 4.943 | 4.799 / 4.818 |
| 玻璃在画外 | 4.703 / 4.722 | 4.585 / 4.601 |
| 开窗 | 4.289 / 4.310 | 4.288 / 4.311 |

粗玻璃的 `sampling_step` 标记时间由 4.680 降至 4.559 ms，整帧由 203.2 升至 208.4 GPU FPS。距同配置 Falcor 五候选关 SER 的 3.643 ms 仍差 1.156 ms。该对照记录沿用原先的独立 Falcor 构建，未将两套算法的着色差异归到同一个成本项。

DX12 Release 单线程复测 `vitrine_frosted`、`water_entry_submerged`、`glass_absorption_depth`、`double_shell`、`near_mesh_light_occlusion`、`atmosphere_terminator`。关闭 RR 和薄片直射的 12 张 1080p 1 / 4 SPP 原始图逐字节相同，日志确认毛玻璃 1 SPP 实际使用 RayGen。格式与隔离 Release Clippy 通过，Clippy 有 22 条既有警告。保留最终版，本轮未测 Vulkan 或显存。

## 单次 RayGen 与 Falcor 的阴影消融

重新沿同一条源码调用链对照。Falcor 9.0 的 `LightTileRISHelper` 从预生成的灯面样本取点，保留胜出的 BSDF 响应和 PDF。接收点和发光点分别沿各自的几何法线通过 `computeRayOrigin` 偏移，`kRayEpsilon` 在此路径为零。它只对有贡献的胜者调用 `traceVisibilityRay`。DXR 通过 BLAS 的 opaque 标记处理实心三角形。Tileink 的 `ti_propose_at` 用 NEE-AT 动态采样，`ti_transmittance` 暴露候选，另外核对出发面、发光端点和同一对象的折边，并保留已有遮挡排除语义。Falcor 的 alpha-test 开关仍为默认，测试场景材质均为 opaque。 [Falcor 接收端](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L103) · [Falcor 灯面端](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/Lights.slang#L228) · [Falcor inline 查询](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330) · [Falcor BLAS](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L2875) · [Tileink 阴影查询](../../../src/shaders/sampling/scene/query.hlsli#L597)

以 `e54c8ccc1` 加前面已保留的改动为基线。以前的消融用的是 Tileink 分段派发或 Falcor 单候选，本轮在 Tileink 单次 RayGen 和 Falcor MinimalPayload 上对齐到每次五候选。两边均用原粗玻璃 0.20 房间和机位、RTX 4090 / 621.47、DX12、1920×1080、1 SPP、6 跳、MIS 开，SER、轮盘、重建和累积关。Tileink 实际加载 Agility 620 和自动 DXC 1.8.2502.8，Falcor 沿用随附 Agility 717 和 Slang。每档两轮，每轮预热 60 帧并取 120 帧，第二轮反序。计数帧与计时分开。按 Jim MacArthur 和 Martin Stich（NVIDIA，2020）的计时指导区分整帧消融和着色器内时间。依 Microsoft《DirectX Raytracing Functional Spec》核对首命中、跳过程序化图元和候选提交的语义。 [NVIDIA DXR 计时](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/) · [DXR 光线标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags)

| 模式 | Tileink 整帧 GPU 均值 / P95 ms | Falcor 整帧 GPU 均值 / P95 ms | 均值差 ms |
| --- | ---: | ---: | ---: |
| 原样 | 4.796 / 4.814 | 3.634 / 3.664 | 1.162 |
| 保留选灯，跳过实际阴影查询 | 4.057 / 4.073 | 3.446 / 3.489 | 0.611 |
| 关闭表面 NEE，Tileink 保留反馈准备 | 2.103 / 2.109 | 1.131 / 1.133 | 0.972 |
| 关闭表面 NEE，并跳过 Tileink 反馈准备 | 1.748 / 1.828 | 1.131 / 1.133 | 0.617 |

Falcor 的阴影调用由每帧约 **1,030 万**降到零，最近命中调用均约 **1,111 万**。Falcor 的 `tracePass` 从 3.330 降到 3.147 ms，Tileink 的 `sampling_step` 从 4.557 降到 3.822 ms。整帧差距随阴影查询消融缩小 **0.551 ms**。Tileink 的反馈会随可见结果变化，编译器也会改变活跃状态，故该差值包含这些交互。剩下约 0.62 ms 在两边关闭表面 NEE 且 Tileink 不准备反馈时仍存在，涉及续追、命中属性和散射计算的总体差异。这个消融没有重新统计 Tileink 的射线数或采集硬件计数。关闭 NEE 时，发光命中使用只从 BSDF 采样的权重。

另在 Tileink 的实心三角形阴影分支测了两种独立实现。只限定三角形为 **4.771 / 4.788 ms**，限定三角形并延后同物体端点的重心坐标读取为 **4.865 / 4.885 ms**。两种的 PNG 均与各自的原样图逐字节一致，阴影和完整光路的预算相同。第一种收益 0.025 ms，第二种回退 0.069 ms，均撤下。旧试验直接切硬件首命中、遇端点重查也已回退，见[原区间与严格内部区间](#阴影首命中的端点回退)。两边的关闭版只用于诊断，Tileink 的原样图为画质基准。未测 Vulkan 或显存。

原始帧时、Tileink PNG 和 Falcor 计数分别在 `artifact/rear-gi/falcor/light-cost-tileink` 与 `artifact/rear-gi/falcor/light-cost-falcor`。隔离的两套诊断版本均已复原，没有生产着色器变更。

## 阴影区间与贴灯挡片

前一轮发现同项阴影消融使差距缩小 0.551 ms。本轮独立复现 Falcor 的硬件首命中组织方式，区分三件事。第一，保留获胜候选和阴影线，只把最终 MIS 概率和权重计算移进可见分支。第二，在原区间强制实心首命中，无条件跳过图元判定，仅测其代价和自遮挡。第三，分别沿两端几何法线移动阴影端点，或沿原方向改 `TMin/TMax`。两种端点试验使用世界空间坐标、三角形尺度与夹角估计 FP32 误差，只有源和灯的采样点经三角形内部检验才走硬件分支。接近折边、无网格灯端点、过短区间和不符合二值不透明证明的连接回原实现。两个试验都没有改变 BSDF、可见性之外的采样和能量公式。 [Falcor 9.0 灯面](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L103) · [Talbot、Cline 和 Egbert，2005](https://diglib.eg.org/items/7b8d7c38-ee96-4415-acdd-3dd164fa8fad) · [Dirk Gerrit van Antwerpen，NVIDIA，2023，Connection rays](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays) · [Microsoft DXR 光线标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags)

基线为 `e54c8ccc1` 加本报告此前的保留项。RTX 4090 / 621.47，DX12 已加载 Agility 620、自动 DXC 1.8.2502.8，同一粗玻璃 0.20 的机位，1920×1080，1 SPP，6 跳，五候选，单次 RayGen，关闭轮盘、SER、重建和累积。每档两轮，各预热 60 帧后取 120 帧，第二轮反序。各变体的原始统计保留在隔离构建。本组没有增加完整路径、候选数或阴影查询预算。

| 试验 | 同组原版 GPU 均值 / P95 ms | 候选 GPU 均值 / P95 ms | 原粗玻璃图 |
| --- | ---: | ---: | --- |
| 仅在阴影线可见时完成权重 | 4.796 / 4.816 | 4.978 / 4.997 | PNG 相同 |
| 原区间直接硬件首命中 | 4.796 / 4.816 | 4.217 / 4.235 | 显示域 RGB 均值由 50.48 降至 41.88 |
| 分别沿法线移动出发面和灯面端点 | 4.797 / 4.815 | 4.575 / 4.600 | 显示域 RGB MAE 1.94 |
| 保持方向，裁掉两端误差区间 | 4.797 / 4.815 | 4.551 / 4.579 | PNG 相同 |

额外在灯下面摆放独立真实挡片，主对照间距为 3 个 FP32 ULP，第二档间距为 256 ULP，各跑同一帧时回放一次。挡片与灯是不同图元。3 ULP 时，裁区间让约 **78.82%** 像素至少有一个通道偏差大于 10，显示域 RGB 均值由 **8.94 升至 45.06**。法线移动版同样漏光。256 ULP 时两版整图均值与基线相差小于 0.002，仍有约 0.91% 的像素至少一个通道偏差大于 10。这里的误差区间只描述本身的交点舍入，不能保证区间内没有别的物体。两个端点试验均撤下。

隔离 DX12 Release 单线程 `render_snapshots` 对原版和裁区间版各跑了一次，关 RR 和薄片直射。十张 PNG 中八张相同。使用 RayGen 的 `vitrine_clear` 和 `vitrine_frosted` 1 SPP 显示域 RGB MAE 分别为 0.047 和 0.036，至少一个通道相差大于 10 的像素分别占 0.092% 和 0.081%。这两项变化尚未逐光路定位。`double_shell`、`rough_mesh_light_grazing` 和 `near_mesh_light_occlusion` 在这次配置走 Compute，因此它们的 PNG 相同只确认了回退。资料保存在 `artifact/rear-gi/falcor/shadow-finish`、`shadow-interval` 和 `shadow-interval-challenge`。

另试硬件内段未命中后复核首尾短区间，同时在内段首次命中端点对象时应用原图元判定。可见连接比原版最多多两次阴影查询，完整路径数不变。两轮反序同配置下，原粗玻璃从 **4.799 / 4.816 ms** 变为 **5.494 / 5.515 ms**，PNG 相同。3 ULP 挡片从 **4.736 / 4.752 ms** 变为 **5.526 / 5.551 ms**，恢复了遮挡主体，显示域 RGB MAE 仍为 0.466，0.81% 像素至少一通道相差大于 10。该差异尚未逐射线定位，额外阴影查询的实际次数没有采计数，方案撤下。数据在 `artifact/rear-gi/falcor/shadow-verify`。

另用 Falcor 9.0 渲染同一挡片的 3、256 和 2048 ULP 间距。保持五候选、6 跳、1 SPP、关闭 SER 和轮盘。原版的 `loadEmissiveLightSample` 沿发光面法线调用 `computeRayOrigin`。本例法线沿 Z，灯高 2.36 m，默认灯面偏移是 **768 ULP（0.183 mm）**。把灯面位移单独缩为八分之一后，该坐标的位移为 **96 ULP（0.0229 mm）**。每档预热 60 帧，取 120 个 GPU 帧，图均在第 187 帧抓取。对比只读同一 Falcor ToneMapper 的显示域 RGB 均值。 [Falcor 发光点](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/Lights.slang#L228) · [Falcor 位偏移](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Utils/Geometry/GeometryHelpers.slang#L54) · [Wächter 与 Binder，2019](https://research.nvidia.com/publication/2019-03_fast-and-robust-method-avoiding-self-intersection)

| 挡片间距 | Falcor 原版 RGB 均值 | Falcor 只缩小灯面偏移后的均值 |
| --- | ---: | ---: |
| 3 ULP | 20.64 | 20.64 |
| 256 ULP | 20.64 | 5.07 |
| 2048 ULP | 5.06 | 5.07 |

只有跨过新旧偏移界限的 256 ULP 档恢复遮光，验证了近灯漏光由灯的可见性端点移到挡片前面造成。Falcor 三档的原版整帧 GPU 均值为 3.608、3.600、3.559 ms，无挡片对照为 3.642 ms。这些数值各来自一次计时，不能用于判断小幅优化。Falcor 的插件、源码和运行时着色器已恢复。结果分别在 `artifact/rear-gi/falcor/shadow-contact-falcor` 和 `shadow-contact-falcor-tail`，本节没有生产改动，未测 Vulkan 或显存。

## 接收面状态与 RayGen 像素顺序

沿用 `e54c8ccc1` 加本报告保留项，RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，粗玻璃 0.20 固定机位，原生 1080p，1 SPP，单次 RayGen，6 跳、五候选，MIS 开，轮盘、SER、重建和累积关。每档两轮各预热 60、计时 120 帧，第二轮反序。以下各档的粗玻璃 PNG 均逐字节相同。没有额外完整光路、可见性或阴影查询。

Falcor 9.0 从实例数据读取逆转置矩阵，命中时变换插值法线。Tileink 本轮将已有余子式及符号预计算到原参数缓冲，保留原插值和归一化。当前场景实例的线性部分为单位矩阵，原始轨迹能验证这里的结果，不能当成一般非均匀缩放和动画预计算的验证。相机介质试验则用全部体积网格的保守世界包围盒。逆向射线仅在至少一轴已在盒外且继续远离时跳过检测，盒内、范围未知和可能相交仍执行现有 `ti_interior`。关闭整个检测的诊断只估计该机位的收益上限。Bistro #220 和 #381 曾分别隔离初始介质和余子式复用，本轮变更数据流并改测单次 RayGen。首轮因 HLSL 2021 禁止对布尔向量用短路运算符而中止，将判断改为显式向量 `and` 后完成。 [Falcor 顶点属性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.slang#L449) · [Falcor 路径介质状态](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathState.slang#L130) · [Thiago Ize，2013，Robust BVH Ray Traversal](https://jcgt.org/published/0002/02/02/) · [历史实验](bistro-rtxpt.md)

| 接收面状态试验 | GPU 均值 / P95 ms |
| --- | ---: |
| 同组原版 | 4.798 / 4.816 |
| 以包围盒排除背向介质查询 | 4.794 / 4.813 |
| 预计算实例法线变换 | 4.820 / 4.835 |
| 包围盒和法线变换合用 | 4.814 / 4.844 |
| 关闭初始介质查询，仅诊断 | 4.882 / 4.902 |

接收面的 BSDF 对照复用直射与续追两次响应中的固定视向。第一档附带方向反照率表的结果，第二档再复用漫反射和平均 Fresnel 项。基于 Kulla 和 Conty 的方向反照率表达式，仍按各自出射方向求另一侧的能量损失。两组直接光选样、可见性、续追 PDF 和随机数保持原顺序。该试验与前文跨五个候选复用 GGX 不变量相区别。 [Christopher Kulla、Alejandro Conty，2017，Revisiting Physically Based Shading at Imageworks](https://blog.selfshadow.com/publications/s2017-shading-course/imageworks/s2017_pbs_imageworks_slides.pdf) · [Falcor StandardBSDF](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang#L288) · [Louis Bavoil，NVIDIA，2025，活跃状态分析](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

| 响应共享试验 | GPU 均值 / P95 ms |
| --- | ---: |
| 同组原版 | 4.796 / 4.814 |
| 共享局部视向和方向反照率 | 4.822 / 4.847 |
| 再共享漫反射和平均 Fresnel 项 | 4.845 / 4.869 |

另按 Aila 与 Laine 的光线调度研究及 NVIDIA 的分块局部性资料，独立验证单次 RayGen 的像素排列。每个线程仍以原像素坐标生成相同路径。分块测试将同一物理派发网格映射为逻辑 8×8 块，覆盖所有填充区。与 Bistro #383 只调整 Compute 组间顺序不同，本轮调整 RayGen 的像素与启动位置映射。 [Timo Aila、Samuli Laine，2009](https://research.nvidia.com/publication/2009-08_understanding-efficiency-ray-traversal-gpus) · [Louis Bavoil，NVIDIA，2020，分块技术](https://developer.nvidia.com/blog/optimizing-compute-shaders-for-l2-locality-using-thread-group-id-swizzling) · [Bistro #383](bistro-rtxpt.md#382383反馈写回与首段纵向分块)

| RayGen 像素排列 | GPU 均值 / P95 ms |
| --- | ---: |
| 同组原版 | 4.796 / 4.816 |
| 8×8 块内行优先 | 5.052 / 5.072 |
| 8×8 块内 Morton | 5.048 / 5.075 |
| 块间列优先、块内行优先 | 5.094 / 5.119 |
| 保持块位置，仅在块内转置 | 4.771 / 4.791 |

接收面与像素顺序变体均已撤下。块内转置在本机位仅节省 0.025 ms。没有硬件计数可将时间变化分别归给 RT 核心、活跃寄存器和 L2 缓存。原始资料位于 `artifact/rear-gi/falcor/receiver-cache`、`bsdf-receiver` 和 `raw-ray-order`。

## 当前单次 RayGen 的续追计时

把 Jim MacArthur 与 Martin Stich（NVIDIA，2020）的 NVAPI 全局时钟接到隔离的 DXR RayGen，使用创建状态对象线程的扩展槽。保持上节原粗玻璃配置。每 8×8 像素固定取一个像素，分别从第 130–132 帧记录 97,200 条相机路径。无 NEE 组关闭反馈准备与表面直接光，仍做 BSDF 续追和灯面自发光。两组插桩 PNG 各与对应未插桩组逐字节相同。标记含等待、编译器与线程发散的影响，表内比例来自取样线程计时。带标记的 GPU 整帧均值为 5.070 和 1.979 ms，性能基准须用未插桩帧时。 [NVIDIA DXR 时钟](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/) · [NVIDIA NVAPI 线程扩展槽](https://github.com/NVIDIA/nvapi/blob/main/nvapi.h)

| 计时区间 | 五候选，线程计时占比 | 关闭 NEE 和反馈，线程计时占比 |
| --- | ---: | ---: |
| 续追最近命中 | 9.78% | 25.42% |
| 属性和材质求值 | 4.98% | 9.70% |
| 散射方向采样 | 4.49% | 9.82% |
| BSDF 响应 | 6.49% | 6.26% |
| 介质边界及波瓣初始化 | 3.17% | 6.18% |
| 提议、评分和胜出样本权重 | 22.41% | — |
| 直接光阴影查询 | 7.52% | — |
| 初始介质查询 | 0.85% | 1.69% |

两组每个取样像素均为 **5.632 次续追、6.247 次材质求值**。五候选组还有 **5.133 次直接光阴影查询**和一次主光线查询，关闭 NEE 后的记录为零次阴影查询。Falcor 五候选关闭 SER 的 PixelStats 是每像素 **5.356 次续追、4.966 次阴影查询**，另有独立首交。Tileink 的测值来自像素子集。剩余差距不能仅由查询数量或表内线程比例换算，继续优先核对最近命中的候选处理。同一插桩构建重跑 3 ULP 挡片，PNG 与原生产路径逐字节相同。原始日志和图位于 `artifact/rear-gi/falcor/current-raygen-profile`。插桩未进入生产，本轮未测 Vulkan 或显存。

## 对照 Falcor 的硬件最近命中

Falcor 9.0 的 MinimalPayload 把路径状态留在 RayGen，调用 DXR `TraceRay` 求下一个交点。最近命中只返回实例、图元、重心坐标和距离。场景为实心三角形设置 BLAS opaque 标记，普通实心候选不经过 any-hit。Tileink 的单次 RayGen 在续追时使用 `FORCE_NON_OPAQUE`，因此也会接收到普通实心候选，但只对出发体和包围介质读取需用于折边及边界判定的额外数据。Falcor 逆向加上候选回调的独立对照见上文，本轮在同一 Tileink RayGen 内尝试缩小需要着色器判定的范围。 [Falcor 最近命中](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L305) · [Falcor BLAS 标记](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L2875) · [Tileink 续追](../../../src/shaders/sampling/scene/query.hlsli#L536) · [Microsoft DXR 光线标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags) · [Juha Sjoholm，NVIDIA，2022，实心与非实心候选](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/#non-opaque-geometries)

实例掩码试验把可见的独立实例按原序号分为四组。对不涉及出发体、发光体或包围介质的组使用硬件不透明求交，其余组保留原检查。阴影允许在不涉及端点的组内遇到严格位于原区间内部的挡物时提前结束。续追先取无关组的最近交点，限制待检查组的查询范围，距离相同时按原实现重查。第二个试验保留原区间，先用硬件取得最近交点，只有交点未通过原折边或介质接触判定时才执行原内联查询。分别验证内联 RayQuery 和传统 `TraceRay`。传统版本独立实现最近命中着色器，使用 28 字节载荷，无 any-hit。全路径预算不变。拆组阴影最多多一次额外查询，拆组续追最多多两次，先求最近交点再回退最多多一次续追查询。没有采集实际回退频率。

基线为 `e54c8ccc1` 加本报告保留项。RTX 4090 / 621.47，DX12 Agility 620，粗玻璃 0.20 原固定机位，1920×1080，1 SPP，6 跳，五候选，MIS 开，轮盘、SER、重建和累积关。正常配置自动选择 DXC 1.8.2502.8。传统 `TraceRay` 的 20 和 28 字节实现用该编译器编译 `lib_6_5` 都报 `llvm::cast<X>() argument of incompatible type!`。仅为复查编译失败，固定使用本机 DXC 1.9.2609.5 重测 28 字节候选和对应原版。每轮预热 60 帧、计时 120 帧。双轮组的原版和候选交换运行顺序。内联回退组只完成一轮。

| 试验 | DXC | GPU 均值 / P95 ms |
| --- | --- | ---: |
| 掩码试验同组原版 | 自动 1.8 | 4.799 / 4.817 |
| 拆组阴影，两份 RayQuery 状态 | 自动 1.8 | 4.971 / 5.002 |
| 拆组阴影，复用一份状态 | 自动 1.8 | 4.912 / 4.932 |
| 拆组续追 | 自动 1.8 | 4.949 / 4.970 |
| 最近交点试验同组原版 | 自动 1.8 | 4.795 / 4.814 |
| 先取不透明最近交点，内联回退 | 自动 1.8 | 4.865 / 4.900 |
| 传统求交试验同组原版 | 固定 1.9 | 4.796 / 4.814 |
| 传统 `TraceRay` 最近交点，内联回退 | 固定 1.9 | 5.937 / 6.128 |

全部完成的回放 PNG 逐字节相同。两个独立提交 BVH 查询的实现均无收益，尚未测得串行求交、回退概率和传统着色器调度各占多少。候选均撤下，未测 Vulkan 或显存。原始输出在 `artifact/rear-gi/falcor/mask-split`、`opaque-closest`、`opaque-closest-28` 和 `opaque-closest-28-dxc19`。

## 将末段移出散射循环

Falcor 9.0 的 `handleHit` 先加载材质、计算自发光及 MIS，再检查反弹上限。Tileink 原始路径同样在最后一个交点完成自发光后终止。Pharr、Jakob 与 Humphreys（2023）的《PBRT 4e》也保留截断时最后一段的可见发光。本轮把最后一段的贡献移到循环外，让主循环只处理允许再次散射的顶点。第一档在末段仍调用完整材质求值。第二档限定已证明无贴图的标准材质，普通材质只读常量自发光，unlit 材质因需要顶点颜色和底色继续走完整求值。末段依旧使用原命中、灯光 MIS、反馈和天空贡献。此前 [末段快速材质试验](#分离派发求交和储样评分)是在队列路径的主循环内部加入运行时分支，本轮比较的是单次 RayGen 的循环拆分。Louis Bavoil（NVIDIA，2025）的跨光追活跃状态分析用于区分循环结构和属性读取。 [Falcor `handleHit`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L913) · [PBRT 路径积分](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

基线为 `e54c8ccc1` 加本报告保留项。RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，粗玻璃 0.20 原机位，1920×1080，1 SPP，配置 6，五候选，MIS 开，轮盘、SER、重建和累积关。各档分别预热 60 帧再计时 120 帧，两轮反序。两边相同的 6 是配置上限。Falcor 的 `surfaceBounces > kMaxSurfaceBounces` 在本次命中发光处理之后、新方向生成之前判断。Tileink 的最后命中则进入 `bounce == features.y + 1` 的处理。两者都会处理上限之后的最后一段，本轮没有通过少追一段提速。

| Tileink DX12 变体 | GPU 均值 / P95 ms |
| --- | ---: |
| 原版 | 4.797 / 4.815 |
| 末段独立，仍完整材质求值 | 4.815 / 4.850 |
| 末段独立，常量发光快路径 | 4.777 / 4.806 |

PNG 均逐字节相同，代码没有改变完整路径或阴影查询预算。常量发光档只节省 0.020 ms，完整求值档反而变慢。两档均撤下。产物位于 `artifact/rear-gi/falcor/terminal-tail`。本轮未测 Vulkan 和显存。

## 无吸收和散射的介质透过率

Falcor 在命中时只对路径内部栈非空的介质求吸收透过率。Tileink 的已有宿主证明限定标准材质没有吸收或散射，仍保留玻璃折射和介质边界。该版本的 `ti_volume` 返回零系数，让编译器化简 `ti_beer`。依据 Pharr、Jakob、Humphreys（2023）《PBRT 4e》的透过率积分，零消光沿有限区间的透过率恒为 1。隔离试验直接返回 1，测量显式化简是否还有收益。只对上述已证明无吸收和散射的单次 RayGen 启用。与末段常量发光档合用时同时检验能否叠加。 [Falcor 介质求值](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L852) · [PBRT 透过率](https://pbr-book.org/4ed/Volume_Scattering/Transmittance)

与上节使用同一场景、渲染配置、硬件和自动工具链。各档两轮反序，总计 240 帧。

| Tileink DX12 变体 | GPU 均值 / P95 ms |
| --- | ---: |
| 原版 | 4.796 / 4.815 |
| 显式返回恒等透过率 | 4.811 / 4.829 |
| 显式返回恒等透过率与末段常量发光合用 | 4.780 / 4.797 |

全部 PNG 与同组原版逐字节相同，完整路径和阴影预算相同。独立显式化简反而变慢，合用档的差额基本等于末段独立试验的收益，两项均未保留。缺少机器指令和驻留寄存器计数，不能由整帧结果判断编译器具体折叠了哪些运算。未测 Vulkan 和显存。原始输出位于 `artifact/rear-gi/falcor/transmittance-identity`。

## 灯面峰值、全局概率与反馈权重

Falcor 9.0 的 LightTileRIS 将采样点与灯面属性准备好，逐接收点求 BSDF、几何项和提议权重。试验沿用 Tileink 的原有 NEE-AT 表和每个像素的五个样本。灯面方案只对纯网格灯路径生效，候选用标量峰值评分，中奖者直接使用此前加载的原 RGB，再执行原采样点的纹理调制和可见性。第一档在着色时计算峰值。第二档在现有的发光图元填充阶段，将原有纹理均值缩放后的峰值写进灯面中心纹素未使用的第四通道，不增加资源或派发。此前 [预生成灯面试验](#预生成灯面与胜者重建)使用单独的缓存和新样本序列。本轮只复用峰值，保留原来从连续三角形采样的位置。 [Falcor LightTileRISHelper](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L67) · [Falcor 灯面记录](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/Lights.slang#L47)

另一组将全局提议概率和默认的反馈增益 `pow(max(1e-6, mass), -0.65)` 放在已有灯表填充阶段。质心、发光纹理、灯表频数、提议分布和赢家可见性沿用现有实现。增益只用于选灯反馈，未进入直接光着色。单项每灯增加 4 字节，每组双缓冲各增加 48 字节，两项同时缓存则各增加 96 字节。原 [反馈概率复用试验](#选灯循环的不变量与反馈读写)尝试从着色里传递胜者概率，本轮有意避免跨可见性保留该状态。Chris Wyman（NVIDIA，2020）《Lighting Scenes with Millions of Lights Using RTX Direct Illumination》用于核对提议概率、RIS 权重和可见性的分工。Moreau、Pharr 与 Clarberg（2019）以及 Conty 与 Kulla（2018）的灯树工作用于了解更换采样分布的代价，此处继续使用现有采样分布。 [NVIDIA RTXDI](https://developer.nvidia.com/blog/lighting-scenes-with-millions-of-lights-using-rtx-direct-illumination/) · [Moreau 等](https://research.nvidia.com/labs/rtr/publication/moreau2019manylight/) · [Conty 与 Kulla](https://fpsunflower.github.io/ckulla/data/many-lights-hpg2018.pdf)

基线为 `e54c8ccc1` 加本报告保留项。RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，粗玻璃 0.20 原机位，1920×1080，1 SPP，配置 6，五候选，MIS 开，轮盘、SER、重建和累积关。每档两轮逆序，各预热 60 帧、计时 120 帧。

| Tileink DX12 变体 | GPU 均值 / P95 ms |
| --- | ---: |
| 灯面试验同组原版 | 4.800 / 4.818 |
| 候选标量峰值，复用原 RGB | 4.805 / 4.825 |
| 从灯表读取峰值，复用原 RGB | 4.796 / 4.814 |
| 概率与反馈试验同组原版 | 4.797 / 4.814 |
| 缓存反馈增益 | 4.804 / 4.825 |
| 缓存全局提议概率 | 4.799 / 4.820 |
| 两项合用 | 4.795 / 4.815 |

全部 PNG 逐字节相同。两组均保留原候选数、完整路径、阴影和可见性查询预算。缓存带来的收益不足 0.005 ms，变体均撤下。未测整进程显存和 Vulkan。原始产物位于 `artifact/rear-gi/falcor/emitter-peak` 和 `light-feedback-cache`。

## Falcor 的硬件首交与光栅首交

Falcor 9.0 的 PathTracer 从独立 V-buffer 读取实例、图元和重心坐标。项目可以使用 `VBufferRT` 或 `VBufferRaster` 填充同一个输入。本轮在 Falcor 内只切换首交生产者，评估把首交改成光栅能省多少。在 RTX 4090 / 621.47、DX12 Agility 717 和 Falcor 随附 Slang 上沿用粗玻璃 0.20 原机位。原生 1080p，1 SPP，配置 6，五候选，MIS 开，关闭轮盘、SER、重建、累积，两档都使用 16 步的 Stratified 抖动序列。由于光栅 V-buffer 不提供 `viewW`，两档均由无光圈相机和命中位置计算视向，并固定双面首交。这个局部对照的基线和前面连接了 `viewW` 的实验有区别。每档两轮反序，预热 60 帧，采集 124 帧，保留后 120 帧。PixelStats 每轮另取 3 帧。 [Falcor PathTracer 输入](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/docs/usage/path-tracer.md) · [VBufferRT](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/GBuffer/VBuffer/VBufferRT.cpp) · [VBufferRaster](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/GBuffer/VBuffer/VBufferRaster.cpp)

| Falcor DX12 首交 | GPU 整帧均值 / P95 ms | 首交均值 ms | tracePass 均值 ms | 每像素阴影 / 续追 |
| --- | ---: | ---: | ---: | ---: |
| 硬件光追 | 3.637 / 3.696 | 0.100 | 3.340 | 4.9655 / 5.3564 |
| 光栅 | 3.698 / 3.736 | 0.152 | 3.342 | 4.9655 / 5.3564 |

两档的首交表示有细微差异。相同帧的 8 位 RGB 平均绝对差为 0.00047/255，约 0.0243% 的像素有变化，观察到的灯面和玻璃轮廓一致。这个结果排除了用光栅首交解释本用例中 Falcor 的优势，尚未测得 Tileink 拆出独立硬件首交阶段的成本。首次脚本遗漏已有的照明对照环境变量，加载阶段终止，没有有效计时。补齐后跑完四次，Falcor 插件及源码已恢复。未测 Vulkan、运动和显存。原始输出位于 `artifact/rear-gi/falcor/primary-falcor`。

## Tileink 独立硬件首交与合并属性读取

参考上节 Falcor 的独立 V-buffer，在 Tileink 隔离构建增加只绑定相机常量、场景加速结构和输出的首交阶段。它用原相机采样点和原不透明标志发射同一条主光线，以 16 字节保存打包的实例与图元编号、FP32 命中距离及 FP32 重心坐标。后续 RayGen 从记录恢复首交再按原顺序着色。分别用 Compute 和 RayGen 写记录，便于区分生产者入口的影响。这个试验不让首交阶段顺便生成 RR 引导、材质记录或第一条续追。Laine、Karras 和 Aila（2013）的波前路径追踪分析用于核对分段可以缩短状态生命周期，也会增加显存读写。Microsoft DXR 规范用于核对首交参数、硬件不透明提交和分离的查询阶段。此前 Bistro #209 的 RR 首交去重和 #288 的材质缓存采用不同输入与切点。 [Falcor PathTracer 输入](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/docs/usage/path-tracer.md) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#tracerayinline-control-flow) · [Bistro 历史记录](bistro-rtxpt.md)

另测单次 RayGen 内的首交几何合并。原路径先恢复首交几何，供初始介质和反馈使用，再在着色时读取顶点属性。试验在已证明无吸收、无散射、无贴图的原始路径，把首交几何与材质属性从同一组三角形数据恢复，并在第一次散射及选灯前执行原来的介质和反馈初始化。该变体无需中间图像或新派发。复用已有的 `ti_resolve_edges` 及材质读取函数。 [Tileink 首交与着色顺序](../../../src/shaders/sampling/scene/reference.hlsli#L445) · [Tileink 几何与属性](../../../src/shaders/sampling/scene/attributes.hlsli#L104)

基线 `e54c8ccc1` 加本报告保留项，RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，粗玻璃 0.20 原机位，1080p、1 SPP、配置 6、五候选，MIS 开，关闭轮盘、SER、重建和累积。各档两轮、预热 60 帧后计 120 帧，第二轮逆序。分段的整帧时间来自 240 帧，首交和主着色标记来自计时外额外的 16 个样本帧。存在超出编号范围的实例或图元时，带动态回退的变体会执行原查询。该房间的实例和三角形编号都在打包范围内。试验没有改变采样数量、完整路径预算或阴影查询预算。

| Tileink DX12 方案 | GPU 整帧均值 / P95 ms | 独立首交均值 ms | 主着色标记均值 ms |
| --- | ---: | ---: | ---: |
| 拆分组同组原版 | 4.800 / 4.817 | — | 4.556 |
| Compute 首交，RayGen 着色 | 4.952 / 4.975 | 0.083 | 4.625 |
| RayGen 首交，RayGen 着色 | 4.954 / 4.978 | 0.093 | 4.617 |
| 编号预检组同组原版 | 4.795 / 4.814 | — | 4.548 |
| 编号预检，Compute 首交，RayGen 着色 | 4.881 / 4.902 | 0.083 | 4.546 |
| 编号预检，RayGen 首交，RayGen 着色 | 4.894 / 4.912 | 0.094 | 4.543 |
| 合并属性组同组原版 | 4.791 / 4.812 | — | 4.552 |
| 单次 RayGen，合并首交与材质读取 | 4.942 / 4.972 | — | 4.689 |

编号预检只允许实例及网格图元编号可证明适合打包且没有分组 BLAS 和集群重映射的场景。省去编号回退后，主着色标记回到与原版基本一致的 4.54–4.55 ms，独立派发仍增加约 0.086–0.099 ms。PNG 均逐字节相同。拆分额外持有一张 31.64 MiB 的首交纹理，未测整进程显存。合并首交材质读取也没有获得收益。变体均撤下。没有采集 GPU 驻留和缓存命中计数，无法进一步分配标记耗时。首个隔离原型把完整路径的可写绑定用于首交，DXIL 反射拒绝了未写入的输出。改为独立精简管线后，两阶段函数首次放在缓冲声明之前，DXC 报未声明资源。调整源码拼接顺序后完成有效回放。原始输出位于 `artifact/rear-gi/falcor/tileink-primary`、`tileink-primary-lean`、`tileink-primary-static` 与 `primary-anchor`。未测 Vulkan。

## 同一条光线的候选处理对照

此前对照用两边各自产生的光线。本轮保持 Tileink 原径、命中和能量，只在计时样本里对同一条续追或阴影线发起两个查询。生产版保留原图元检查，诊断版在同一 TLAS、遮罩和原区间直接强制不透明。阴影诊断仍在首个不透明命中时终止。两种查询都读取命中身份用于比较，但只有生产结果参与路径。第 130–135 帧每个 8×8 块取一个像素，共 194,400 条相机路径。偶数帧先生产查询，奇数帧先诊断查询。RTX 4090 / 621.47，DX12 Agility 620、自动 DXC 1.8.2502.8，粗玻璃 0.20 原机位，1080p、1 SPP、配置 6、五候选，MIS 开，重建、轮盘、SER 和累积关。继承原始 NVAPI 实验的线程计时，读取诊断结果额外增加求交和写入，只用于同线比较。 [Jim MacArthur、Martin Stich，NVIDIA，2020](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/) · [Timo Aila、Samuli Laine，2009](https://research.nvidia.com/publication/2009-08_understanding-efficiency-ray-traversal-gpus) · [DXR 查询标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags)

| 射线 | 同线比较数 | 先查生产版，生产 / 不透明 ns | 先查不透明，生产 / 不透明 ns | 命中或可见性不同 |
| --- | ---: | ---: | ---: | ---: |
| 续追 | 1,095,224 | 1,797 / 691 | 1,787 / 694 | 152,786（13.95%） |
| 阴影 | 997,648 | 1,456 / 714 | 1,454 / 753 | 218,715（21.92%） |

所有不同的续追命中都来自不透明查询命中了出发图元。其中 140,227 条生产查询继续找到了其他命中，12,559 条生产查询走空。所有不同的阴影线都由不透明查询把原本可见的连接判成遮挡，111,973 条命中出发图元，106,742 条命中目标灯面。这个对照验证的是原区间内跳过检查的成本和画质代价。Falcor 自己使用偏移端点，不能从这组计数推断 Falcor 的自遮挡率。没有把每线程的纳秒差换算成整帧时间。

相同的记录将直射选灯拆成候选生成（含灯表读取、灯面点和几何密度）、有效候选的 BSDF 密度、储样更新和胜者完成。四段分别占**插桩后的**线程总时间约 6.15%、2.46%、0.67% 和 1.95%。它们包含计时和写入开销，和外层逐顶点选灯计时存在重叠。插桩输出的 1080p PNG 与未插桩基线逐字节相同，诊断未进入生产。原始结果位于 `artifact/rear-gi/falcor/paired-ray-profile`，未测 Vulkan 或显存。

## 用齐次形式计算候选 GGX 密度

在现有接收面预计算的基础上，对标准材质的直射候选试验不归一化整个半程向量。若未归一化半程向量为 `H`，分布参数中的平方项可写作 `dot(H * H, float3(1 / alpha_x², 1 / alpha_y², 1)) / dot(H, H)`。Fresnel 和折射 Jacobian 仍然用归一化的点积。第一档只改反射候选，第二档也改折射候选。极小半程向量、无效粗糙度和非标准波瓣沿用原路径。两档保留由原函数算出的胜者 MIS 方向密度，分开比较候选评分和正常着色。随机采样位置、候选数、出发及目标端点判定、阴影和完整路径预算都不变。基于 Heitz（2018）的 GGX 可见法线密度、Walter 等（2007）的微表面折射 Jacobian 及 Pharr、Jakob、Humphreys（2023）的 GGX 分布独立变换表达式。 [Heitz](https://jcgt.org/published/0007/04/01/) · [Walter 等](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [PBRT](https://pbr-book.org/4ed/Reflection_Models/Roughness_Using_Microfacet_Theory)

基线为 `e54c8ccc1` 加本报告保留项。设备、相机及采样沿用上节，去掉计时插桩。两轮交错，每档各预热 60 帧，总计 240 帧。

| Tileink DX12 候选评分 | GPU 均值 / P95 ms | 显示域 RGB MAE（8 位） | 有变化的像素 |
| --- | ---: | ---: | ---: |
| 原版 | 4.796 / 4.814 | — | — |
| 仅反射使用齐次形式 | 5.065 / 5.092 | 0.00000048 | 3 |
| 反射与折射使用齐次形式 | 5.077 / 5.099 | 0.983 | 45.72% |

反射和折射同时改动时，一帧显示域平均 RGB 从 50.484 到 50.482，单通道差异超过 10 的像素约 2.16%。未定位这些变化中有多少来自选择、反馈或浮点表达式，也未据一帧做方差判断。两档都使整帧变慢，已撤下。未测 Vulkan 或显存。原始结果位于 `artifact/rear-gi/falcor/nee-homogeneous`。

## 单次阴影查询内的端点处理

Falcor 9.0 先偏移接收端和网格灯端，再让 DXR 在首个有效遮挡处终止。前面的 3 ULP 挡片试验表明，移动端点可能跳过真实遮挡。这次独立修改 Tileink 的单次查询，保留原生射线区间、每像素路径和五个灯候选。三种候选读法仅用于已经证明没有透明阴影和排除实例的 DX12 实心三角形。第一档先按实例和图元编号丢弃准确匹配的出发面及灯面，再取候选距离和重心坐标。第二档拆开源折边判定与灯面的共享边判定。第三档同时用静态查询标志排除程序图元。另独立测试从灯端反向查询，以及保持原方向、把整段缩放到 `TMax=1`。后两档在照明上使用原采样点和权重，原区间用新的浮点表达式表示。查阅 NVIDIA GameWorks Falcor 9.0、Dirk Gerrit van Antwerpen（NVIDIA，2023）的连接光线双端点说明和 Microsoft DXR 1.52 的候选提交及静态光线标志。 [Falcor 遮挡查询](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L310) · [连接光线](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays) · [DXR 规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-commitnonopaquetrianglehit)

基线为 `e54c8ccc1` 加本报告保留项。RTX 4090 / 621.47，DX12 Agility 620、自动 DXC 1.8.2502.8，粗玻璃 0.20 原机位，1920×1080，1 SPP，单次 RayGen，配置 6，五个候选，MIS 开，轮盘、SER、重建及累积关。粗玻璃每档两轮，每轮预热 60 帧再计时 120 帧，第二轮反序。3 ULP 与 256 ULP 挡片各档各取 120 帧。查询预算与完整路径预算不变。

| 变体 | 同组原版均值 / P95 ms | 候选均值 / P95 ms | 粗玻璃显示域 RGB MAE（8 位） |
| --- | ---: | ---: | ---: |
| 提早按图元编号排除两端 | 4.798 / 4.816 | 4.812 / 4.834 | 0 |
| 拆开两端共享边处理 | 4.798 / 4.816 | 4.862 / 4.880 | 0 |
| 拆开并静态限定三角形 | 4.798 / 4.816 | 4.809 / 4.828 | 0 |
| 从灯端反向查询 | 4.793 / 4.812 | 4.946 / 4.965 | 0.990 |
| 将区间缩放到 `TMax=1` | 4.793 / 4.812 | 4.852 / 4.870 | 0.977 |

前三档在粗玻璃和两档挡片上的 PNG 都与原版逐字节一致。反向查询与缩放区间在 3 ULP 挡片上的 RGB MAE 分别为 0.485 和 0.305，约 0.923% 和 0.480% 的像素至少一通道相差超过 10，整图均值仍约为 8.94。256 ULP 档差异的量级相近。没有逐条定位这两档的画面差异。五档都更慢，未保留生产改动。原始帧时和 PNG 位于 `artifact/rear-gi/falcor/shadow-endpoints` 与 `shadow-parameter`。未测 Vulkan 和显存。

## 阴影挡物复用的命中率

按照 [Bistro 上一次的遮挡缓存记录](bistro-render-graph-timing.md)，先量当前粗玻璃场景可安全复核的挡物比例。Eric Haines 与 Donald Greenberg（1986）的光源缓冲、Andrew Pearce 与 David Jevans（1991）的阴影相干性研究用于确定先检查已知挡物的实验。验证采用 Tomas Möller 与 Ben Trumbore（1997）的射线三角形求交，独立实现 CPU 双精度回放。对于缓存的图元，重新与当前阴影线求交。只计入重心坐标离边大于 0.0002、远离平行且距离两端大于 32 个世界坐标尺度 FP32 ULP 的交点。始终排除准确匹配起点或灯面编号的图元。 [The Light Buffer](https://erich.realtimerendering.com/LightBuffer.pdf) · [Exploiting Shadow Coherence in Ray Tracing](https://graphicsinterface.org/wp-content/uploads/gi1991-15.pdf) · [Fast, Minimum Storage Ray-Triangle Intersection](https://doi.org/10.1080/10867651.1997.10487468)

同一硬件、DX12 和粗玻璃设置，采样第 130–133 帧每个 64×64 区块中的 8×8 像素，插桩输出与原版 PNG 逐字节一致。三个相邻帧对共 **502,244** 条阴影线，**102,552** 条被挡。若缓存只允许另一个物体上的三角形，上一跳、同一像素上一帧、上一帧十字邻域、当前帧左上邻域的复核通过率分别为全部查询的 0.15%、0.12%、0.46%、0.23%。上一帧每个发光三角形出现次数最多的两个独立挡物图元合计只有 0.08%。允许缓存两端所在物体的其他三角形后，后一种预选方法可复核 **80,410** 条，约占全部查询 **16.01%**、被挡查询 **78.41%**。在上述筛选范围内，没有把原查询可见的线判成遮挡。

16.01% 是使用离线统计选取上帧最常见挡物的回放结果，未计 GPU 缓存管理和 FP32 复核的开销。接入前还须证明候选满足原有折边和端点规则。插桩只用于读取求交记录，未修改可见性。未测试缓存的 GPU 帧时、显存、移动机位和 Vulkan。原始记录与分析程序在 `artifact/rear-gi/falcor/shadow-blocker-coherence` 及其父目录，生产代码没有引入复用路径。

## GPU 复核已知挡物

用第 130 帧采集记录，为每个发光三角形离线选出最常见的两个挡物。数据只写入隔离重放着色器的常量表。索引版重新从场景缓冲读取当前三角形，按 Möller 与 Trumbore（1997）复核交点。仿射版按 Doug Baldwin 与 Michael Weber（2016）的预变换原理，离线存储平面和重心坐标变换，仅在深度与落点均远离不确定区时接受结果。两版沿用现有出发面、折边和灯面判定，仅在已有二值遮挡查询内提前返回遮挡。没有修改可见连接、着色、反弹配置或阴影采样预算。实际接入仍需存储、更新和校验缓存。 [Möller 与 Trumbore](https://doi.org/10.1080/10867651.1997.10487468) · [Baldwin 与 Weber，Fast Ray-Triangle Intersections by Coordinate Transformation](https://jcgt.org/published/0005/03/03/)

基线为 `e54c8ccc1` 加本报告保留项，硬件、场景和计时顺序同上一轮端点试验。头两次尝试分别因 HLSL 保留字 `point` 和空表项的向量初值不完整中止。修正后，第一次可执行对照仍未进入快路。诊断记录显示启用次数为零，找到闭合介质使这场启用了独立直射实例掩码，试验把掩码限为 `0xff`。改用生产路径的有效直射掩码后重跑，下表只使用有效试验。

| DX12 变体 | 粗玻璃均值 / P95 ms | 3 ULP 挡片均值 / P95 ms | 256 ULP 挡片均值 / P95 ms |
| --- | ---: | ---: | ---: |
| 原版 | 4.796 / 4.815 | 4.735 / 4.751 | 4.734 / 4.748 |
| 按图元索引加载几何 | 5.022 / 5.049 | 5.018 / 5.039 | 5.016 / 5.038 |
| 预存仿射变换 | 4.846 / 4.865 | 4.845 / 4.868 | 4.843 / 4.861 |

每个场景的两种候选都与同组原版 PNG 逐字节相同。另以插桩采同一段四帧，669,779 条已记录的阴影查询中两种方式分别跳过 107,299 次遍历（16.0201%）。在取样记录中没有把原本可见的连接判成遮挡，后续路径也未改变。未插桩整帧依然分别多花 0.226 和 0.050 ms。两种通用缓存的验证成本抵消了收益，且现有数据还没有计入运行时缓存管理，因此不引入生产缓存。首帧数据中最常见的可复核挡物是窗板的另一侧。其两个三角形被记录命中 26,709 次，其中 26,708 次的出发面也在同一窗板上。此分布把进一步试验缩小到闭合几何的出射求交。资料位于 `artifact/rear-gi/falcor/shadow-hint` 与 `shadow-hint-capture`。未测 Vulkan 和显存。

## 闭合盒体的对侧遮挡

上轮记录的高命中来源集中在通过同一窗板相对面的阴影线。本轮不读挡物缓存。在隔离构建中从现有场景网格确认一个封闭轴对齐盒体，检查八个角点、六面的十二个三角形以及每条无向边恰好有两个相邻三角形，生成出发图元对应的面编号。对于这类几何上朝内的二值阴影线，直接算对侧平面的交点。仅在交点严格位于区间内部及对侧面的一个三角形内部时返回全遮挡。排除近端点、近乎平行、落到边和对角线附近、灯点属于该物体等连接，全部回原求交。此实现只检验对侧面，不接受碰到相邻侧面的候选。Ares Lagae 与 Philip Dutré（2005）的四边形求交用于比较对两个三角形重复算同一平面的代价。Amy Williams、Steve Barrus、R. Keith Morley、Peter Shirley（2005）的盒体求交用于复核平行方向和区间判断。这里独立实现对侧交点与保守筛选。 [An Efficient Ray-Quadrilateral Intersection Test](https://graphics.cs.kuleuven.be/publications/LD05ERQIT/) · [An Efficient and Robust Ray-Box Intersection Algorithm](https://doi.org/10.1080/2151237X.2005.10129188)

基线为 `e54c8ccc1` 加本报告保留项。硬件、配置、每组帧数及轮次顺序同前。没有增加完整路径、可见性或阴影查询。粗玻璃的 GPU 均值 / P95 从 **4.798 / 4.818 ms** 到 **4.813 / 4.838 ms**。3 ULP 档从 **4.734 / 4.749 ms** 到 **4.743 / 4.768 ms**，256 ULP 档从 **4.735 / 4.748 ms** 到 **4.744 / 4.765 ms**。每档前后 PNG 逐字节一致。另在四帧诊断的 669,779 条查询中确认 **106,230 条（15.8605%）** 提前结束，未发现可见性或后续路径不同。该原型已用常量省掉读取网格元数据，整帧仍无收益，生产不保留。未测 Vulkan、显存或动态场景。帧时与图在 `artifact/rear-gi/falcor/shadow-box-exit`，独立计数在 `shadow-box-exit-capture`。

## 反弹终止原因与漫反射提议权重

Falcor 和 Tileink 都会在零吞吐量、采样无效或反弹预算耗尽时终止。本轮分别在 Falcor 9.0 的 `generateScatterRay` / `handleHit` 和 Tileink 的原始全路径循环记录首次终止理由、每跳是否透射及实际续追数量。保留各自的采样序列。关闭 NEE、轮盘、SER、重建和累积，配置仍为 6 跳，每个 8×8 像素区块取一个像素，共四帧、每档 129,600 条相机路径。RTX 4090 / 621.47，同一机位、1920×1080、1 SPP。Tileink DX12 Agility 620 与自动 DXC 1.8.2502.8，Falcor DX12 Agility 717、Slang 和 MinimalPayload。主对照为粗糙度 0.20 的玻璃房间。开窗对照的 Tileink 调度路径不同，第一次试跑出现诊断资源与变体绑定不匹配。改为把玻璃移出画外，保留相同的闭合介质能力和单次 RayGen，完成对照。Tileink 粗玻璃插桩的 PNG 与已有无 NEE / 无反馈基线逐字节一致。Pharr、Jakob 与 Humphreys（2023）的《PBRT 4e》用于核对无效样本、零贡献与概率补偿。Bruce Walter、Stephen Marschner、Hong Song Li 与 Kenneth Torrance（2007）的粗糙透射模型及 Eric Heitz（2018）的可见法线采样用于分清波瓣提议和玻璃散射。 [Falcor PathTracer](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang) · [PBRT 路径积分](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Walter 等](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Heitz](https://jcgt.org/published/0007/04/01/)

Falcor 的 `StandardBSDF` 以漫反射亮度和视向 Fresnel 高光分别生成权重，再归一化。Tileink 这条路径的粗糙电介质原本按 Fresnel 和高光系数给出反射波瓣概率，只有已存在的远距路径变体纳入漫反射亮度。反向在隔离 Falcor 构建中，把非零漫反射材质的 `diffuseWeight` 临时设为 1，保留零漫反射、同一 BSDF、采样 PDF 路径和其余设置。 [Falcor StandardBSDF](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang#L174) · [Tileink 波瓣](../../../src/shaders/sampling/scene/bsdf.hlsli#L185)

| 机位 | 变体 | 每像素反射续追 | 每像素透射续追 | 每像素续追合计 | 因 BSDF 无效而终止的相机路径 |
| --- | --- | ---: | ---: | ---: | ---: |
| 粗玻璃 | Tileink 原样 | 4.112 | 1.519 | 5.632 | 6.39% |
| 粗玻璃 | Tileink 使用漫反射亮度 | 3.816 | 1.512 | 5.328 | 15.29% |
| 粗玻璃 | Falcor 原样 | 3.848 | 1.514 | 5.362 | 14.48% |
| 粗玻璃 | Falcor 忽略非零漫反射亮度 | 4.089 | 1.517 | 5.606 | 7.39% |
| 玻璃在画外 | Tileink 原样 | 5.143 | 0 | 5.143 | 7.90% |
| 玻璃在画外 | Tileink 使用漫反射亮度 | 4.695 | 0 | 4.695 | 19.02% |
| 玻璃在画外 | Falcor 原样 | 4.737 | 0 | 4.737 | 17.88% |
| 玻璃在画外 | Falcor 忽略非零漫反射亮度 | 5.104 | 0 | 5.104 | 8.96% |

玻璃场景的前两跳透射占比分别约为 72% 和 67%，两边接近。原样组都没有单独由零吞吐量终止的样本，Falcor 没有记录到嵌套介质拒绝重查。反向调整使 Falcor 的续追量增加，解释了两个机位实测计数差额约九成。Tileink 改成按漫反射亮度采样后，粗玻璃的总续追量也降至接近 Falcor 原版。未把 BSDF 无效继续拆成候选法线、反射半球或密度分支。也未用计数百分比推算帧时。

在无插桩 Falcor 内单独复测修改，粗玻璃整帧均值 / P95 由 **1.117 / 1.122 ms** 到 **1.131 / 1.140 ms**，`tracePass` 均值 **0.86265 → 0.86289 ms**。画外对照整帧 **1.080 / 1.086 → 1.078 / 1.081 ms**，`tracePass` **0.81603 → 0.81303 ms**。每档两轮，预热 60，采集 124 帧并取后 120 帧，第二轮反序。Falcor 反向试验证明采样概率能改变续追数量，在此配置下对续追阶段的 GPU 时间影响很小。Falcor 运行时着色器均恢复。

Tileink 的对应试验只在 DX12 单次 RayGen 的粗糙不透明介电表面沿用已有远距路径的亮度提议式。保持现有散射响应函数、反弹上限及灯候选预算，按改变后的概率计算 PDF/MIS。粗玻璃每个版本双轮反序，每轮预热 60、计时 120 帧。画外档各一轮。开启表面 NEE 时，粗玻璃整帧均值 / P95 **4.795 / 4.813 → 4.800 / 4.822 ms**，画外档 **4.587 / 4.608 → 4.556 / 4.571 ms**。关闭表面 NEE 和反馈准备后复测，粗玻璃 **1.754 / 1.828 → 1.761 / 1.828 ms**，画外档 **1.655 / 1.661 → 1.646 / 1.653 ms**。这种提议能对齐两边大部分续追数量，对粗玻璃的整帧差距没有实测收益。

开启表面 NEE 的粗玻璃单帧 8 位 RGB MAE 为 3.867，均值 50.484 → 50.314，约 12.21% 像素至少一个通道相差超过 10。画外场景对应 MAE 为 4.149、均值 48.455 → 48.264、13.15%。一张 1 SPP 图无法评价方差或能量偏差。画外的单轮结果不足以采用候选，未改生产路径，未测 Vulkan 或显存。诊断原始资料见 `artifact/rear-gi/falcor/path-ends-tileink`、`path-ends-tileink-albedo`、`path-ends-falcor`、`path-ends-falcor-flat`、`albedo-proposal-falcor-timing`、`albedo-proposal` 和 `albedo-proposal-nonee`。

## 命中使用的材质常量和网格灯索引

Falcor 9.0 从命中实例得到材质编号，然后读取对应的 `MaterialDataBlob`，仅在发光命中计算灯面 PDF。Tileink 原有材质表同时保存常量、纹理布局和程序资料。原始单次 RayGen 的无贴图标准材质仅需表头十二个 `float4`。将这部分原样缓存到 `Evaluation`，每帧附在已有路径参数表内。命中改读连续常量，保留全部浮点位和着色顺序。原有材质表仍供其他消费者使用。另一项从当前帧实际已注册的网格灯目录获取编号、起始索引及三角形数。当目录只有一个范围且起点和长度各自能用 16 位表示时，把这三个字段直接放进既有视图参数。多范围、空目录、过大范围仍使用原分页表。外部显式注册灯和从材质生成的灯使用同一目录。两个方案独立实现，没有使用 Falcor 源码。与 Bistro #390–392 不同，本轮不转换顶点流和几何布局。Bavoil（NVIDIA，2025）的着色器状态分析以及 Pharr、Jakob 与 Humphreys（2023）的发光命中 MIS 用于约束保留哪些数据和权重。 [Falcor 命中数据](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LoadShadingData.slang) · [Falcor 材质记录](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Material/MaterialSystem.slang) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [PBRT](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)

在 `e54c8ccc1` 加本报告保留项、RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8 下跑同一粗玻璃 0.20 机位，1080p、1 SPP、6 跳、五候选、MIS 开，重建、SER、轮盘和累积关。预热 60 帧、计时 120 帧，主对照两轮反序。分别测单灯范围、材质常量、合用。粗玻璃同组 GPU 均值 / P95 从 **4.798 / 4.815 ms** 到 **4.782 / 4.797**、**4.774 / 4.798**、**4.764 / 4.782 ms**。玻璃在画外的单轮原版 **4.585 / 4.601 ms**，三个候选分别为 **4.565 / 4.590**、**4.558 / 4.573**、**4.548 / 4.566 ms**。所有同机位的 PNG 逐字节一致。没有改动完整路径、可见性或阴影数。粗玻璃使用十一份材质记录，参数附表增加 2,112 字节，缓存每材质 192 字节。不增加资源绑定或 GPU 阶段。

用生产形态在隔离构建复测，每组各两轮，反序执行。多灯对照沿用粗玻璃房间和机位，在现有支撑物上增加第二组网格发光以验证分页回退。开窗对照不使用这条单次 RayGen 路径。

| DX12 工况 | 原版 GPU 均值 / P95 ms | 合用后 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.798 / 4.817 | 4.764 / 4.783 |
| 玻璃在画外 | 4.586 / 4.603 | 4.547 / 4.568 |
| 粗玻璃、两个网格灯实例 | 4.976 / 4.994 | 4.953 / 4.977 |
| 无玻璃 | 4.288 / 4.309 | 4.288 / 4.307 |

四组 PNG 逐字节一致，粗玻璃约从 208.4 到 209.9 GPU FPS。保留两项。最终版运行 DX12 单线程 Release 快照 `vitrine_frosted`、`double_shell`、`textured_mesh_light`、`near_mesh_light_occlusion`。8 张 1080p、1 / 4 SPP 原始图逐字节一致，`vitrine_frosted` 的 1 SPP 确认通过 RayGen。Vulkan 同样用单线程 Release 重跑 `vitrine_frosted`，两张 PNG 逐字节一致，确认走 Compute。复用原有 Cycles 8192 SPP 参考图。网格灯目录的两项测试、`cargo fmt` 及 DX12 Release Clippy 通过，Clippy 有 22 项既有警告。性能证据在 `artifact/rear-gi/falcor/hit-records` 与 `hit-records-confirm`，最终快照在 `hit-records-final` 与 `hit-records-vulkan`。没有单测 Vulkan 帧时、应用 CPU 帧时、整进程峰值显存或动画。粗玻璃和已测 Falcor 3.634 ms 基线仍差约 1.13 ms。

## 先结算续追权重再查直接光遮挡

Falcor 9.0 的 `PathTracer.slang` 先计算灯样本的 BSDF 和 MIS，贡献为正才发阴影线，之后生成下一段路径。Tileink 此前在候选查询中先查可见性，再用 BSDF 计算直接光。此轮参考 Falcor 的可见性门控，独立调整 Tileink 的执行顺序。最终版先算直接光的未遮挡贡献和续追的吞吐量，再查询原来的阴影线。保留入射路径的吞吐量来结算直射，保留原候选、PDF、端点、折边检查和续追规则。仅对 DX12 单次 RayGen 的原始、无贴图标准材质实心场景启用，继续使用同一参数表和调度。路线选择还参考 Louis Bavoil（NVIDIA，2025）的跨求交状态分析、Juha Sjoholm（NVIDIA，2022）的 RTX 最佳实践，以及 Pharr、Jakob、Humphreys（2023）的《PBRT 4e》直射估计。Laine、Karras、Aila（2013）的波前论文用于评估另一条可降低活跃状态的分段方案。本轮只测试同一调度内改动，过去的局部队列对照已有独立记录。 [Falcor BSDF 与可见性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L1041-L1107) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [PBRT](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)

基线为 `e54c8ccc1` 加本报告此前保留项，含材质常量和网格灯索引。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。使用同一机位、原生 1080p、1 SPP、6 跳、五候选、MIS 开，RR 重建、SER、轮盘和累积关。先用原始粗玻璃 0.20、玻璃在画外和距灯 3 ULP 的挡片比较三个变体。第一档阴影前只验半球。第二档先计算两个方向的 BSDF，阴影后更新吞吐量。第三档阴影前先更新吞吐量。粗玻璃跑两轮并反转顺序，其余各跑一轮。每轮预热 60 帧，计时 120 帧。同工况四档 PNG 逐字节一致。首轮隔离构建漏带上轮的网格灯目录文件并编译失败，补齐后重跑。

| DX12 工况 | 原版均值 / P95 ms | 半球门控 | 先算 BSDF | 先结算续追 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.763 / 4.784 | 4.766 / 4.788 | 4.727 / 4.743 | 4.684 / 4.700 |
| 玻璃在画外 | 4.548 / 4.567 | 4.553 / 4.577 | 4.353 / 4.368 | 4.297 / 4.312 |
| 粗玻璃、3 ULP 挡片 | 4.707 / 4.722 | 4.706 / 4.723 | 4.705 / 4.718 | 4.667 / 4.681 |

保留第三档。用生产形态对每个工况各跑两轮，第二轮反序。双网格灯场景在原有支撑物增加第二组网格发光。四组原版与修改版 PNG 逐字节一致。

| DX12 工况 | 原版 GPU 均值 / P95 ms | 修改后 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.764 / 4.785 | 4.681 / 4.696 |
| 玻璃在画外 | 4.547 / 4.567 | 4.297 / 4.314 |
| 粗玻璃、两个网格灯实例 | 4.955 / 4.981 | 4.864 / 4.880 |
| 粗玻璃、3 ULP 挡片 | 4.708 / 4.722 | 4.667 / 4.684 |

主场景约从 209.9 到 213.6 GPU FPS，仍比已测 Falcor 3.634 ms 慢 1.047 ms。实测是整帧 GPU 时间。用独立插桩记录粗玻璃的四帧，每 8×8 区块取一个像素，逐路径逐跳核对。两版都是 669,779 次阴影查询、136,842 次遮挡，查询位置与遮挡结果一致，捕获的 PNG 也逐字节一致。这一验证排除了该场景靠少发阴影线取得收益。源码上，直接光响应与续追材质响应都在阴影前用完。本轮没有测实际寄存器数量、占用率或 Shader Profiler 硬件停顿，无法据此分配 GPU 加速。

单线程 DX12 Release 跑 `vitrine_clear`、`vitrine_frosted`、`double_shell`、`rough_mesh_light_grazing`、`near_mesh_light_occlusion`，关闭 RR 和薄片直射。前两组的 1 SPP 进入 RayGen，其余进入 Compute。10 张 1080p 原始图逐字节一致，复核清玻璃球轮廓及架子边缘。Vulkan 用相同配置跑 `vitrine_frosted` 的两张图，均走 Compute，修改前后逐字节一致。沿用 Cycles 8192 SPP 降噪参考图。格式检查和 DX12 Release Clippy 通过，Clippy 有 22 项既有警告。原始测量见 `artifact/rear-gi/falcor/shadow-schedule`、`shadow-schedule-confirm`、`shadow-schedule-count` 与 `shadow-schedule-vulkan`。本轮未测 Vulkan 帧时、峰值显存和动画。

## 阴影两端邻域的几何判定

上轮照 Falcor 9.0 偏移阴影光线起终点的思路做隔离对照，距灯 3 ULP 的真实挡片会被跳过。本轮研究移除端点短区间前，能否证明该区间没有其他三角形。Dirk Gerrit van Antwerpen（NVIDIA，2023）的连接光线说明和 Thiago Ize（2013）的 BVH 舍入论文用于约束端点处理。按 Tomas Akenine-Möller（2001）的分离轴判定独立实现 CPU 几何估算，把三角形的重心坐标域分格，用保守填充的世界轴对齐盒或三角形局部坐标的盒检查每格是否遇到其他图元。局部盒对应世界中的平行六面体。用原接收点与近似灯端、法向、射线方向和局部尺度估算应保护的短区间。 [Falcor 发光灯样本](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L556) · [连接光线](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays) · [Ize](https://jcgt.org/published/0002/02/02/paper.pdf) · [Akenine-Möller](https://fileadmin.cs.lth.se/cs/Personal/Tomas_Akenine-Moller/pubs/tribox.pdf)

复用相同 RTX 4090 DX12 粗玻璃场景的四帧捕获，共 669,779 条直射阴影线。世界盒 4×4 与局部盒 4×4 通过两端测试的都为零。世界盒 8×8 的两端通过数为 19,352（2.89%），局部盒 8×8 为 55,385（8.27%），局部盒 16×16 为 206,865（30.89%）。三档通过两端测试的原先可见线分别为 14,673、42,477、159,114。灯底的端点分格在 3 ULP 真实挡片的对照中全部判为不安全，256 ULP 对照的通过比例与无挡片接近。这些数据只估计可能符合资格的比例。硬件端点舍入、参数重表达、候选并列和动态几何失效尚未验证，未测试 GPU 时间或画面，也没有生产改动。只有能证明硬件查询结果一致并计入分格的实时维护成本，才值得试 GPU 版。分析脚本 `artifact/rear-gi/falcor/analyze_shadow_clearance_cells.py`，原始捕获在 `shadow-blocker-coherence`。

## 同一顶点的两次响应与反射半程向量

Falcor 9.0 在 `SpecularMicrofacet` 的同一次反射求值中，让 Fresnel 与 GGX 分布共用反射半程向量。Tileink 原本在 `ti_response` 内为 Fresnel 求 `normalize(v+d)`，反射核函数也写了同样的归一化。本轮在隔离副本直接传递同一中间值，保留离散分支和透射响应。另把原始 RayGen 的直射与续追响应放进同一两次迭代的循环，复用 Tileink 已有的重建分支结构，并保留原始路径的纯玻璃样本权重。两条响应和续追吞吐仍在阴影前结算。此试验与先前跨方向共享视向反照率不同，未增加跨求交活跃数据。Falcor 的着色源码、Eric Heitz（2018）的 GGX VNDF、Pharr、Jakob、Humphreys（2023）的《PBRT 4e》用于核对各项响应；Louis Bavoil（NVIDIA，2025）和 NVIDIA RTX 团队的 2026 实时路径追踪白皮书用于区分共有代码、循环及活跃状态的代价。 [Falcor 反射求值](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/SpecularMicrofacet.slang) · [Heitz](https://jcgt.org/published/0007/04/01/) · [PBRT](https://www.pbr-book.org/4ed/Reflection_Models/Roughness_Using_Microfacet_Theory) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [NVIDIA RTX 白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md#11-shader-optimizations)

基线 `e54c8ccc1` 加本报告保留项，包括阴影前结算续追。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8，同一机位、1080p、1 SPP、6 跳、五候选及 MIS，关闭 RR、SER、轮盘和累积。主场景两轮反序，挡片与玻璃在画外各一轮，预热 60 帧后每轮计 120 帧。第一次试验的临时源码匹配到两处相同权重声明，未进行 GPU 回放即中止，限定到原始 RayGen 后重新执行。路径预算、阴影和可见性逻辑均相同。

| DX12 工况 | 原版均值 / P95 ms | 复用半程向量 | 合并响应循环 | 两项合用 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.681 / 4.696 | 4.682 / 4.700 | 4.696 / 4.712 | 4.697 / 4.713 |
| 粗玻璃、3 ULP 挡片 | 4.666 / 4.681 | 4.666 / 4.683 | 4.686 / 4.699 | 4.685 / 4.700 |
| 玻璃在画外 | 4.299 / 4.310 | 4.295 / 4.310 | 4.359 / 4.373 | 4.355 / 4.379 |

三组各档的 PNG 均与基线逐字节一致。复用半程向量的帧时差约 0.004 ms 以内，不能确认收益。合并响应循环稳定变慢，玻璃在画外也有同样趋势。所有变体撤下，未测 Vulkan、峰值显存或硬件占用率。原始采集在 `artifact/rear-gi/falcor/direction-response`。

## 单介质粗玻璃的能量表按角度查找

Falcor 9.0 在 `StandardBSDF` 的透射波瓣调用 `SpecularMicrofacetBSDF` 的单次散射。Tileink 另用两侧方向损失表补偿粗介质的多重散射，并用同一模型确定续追的残余波瓣。Christopher Kulla 与 Alejandro Conty（2017）的 Imageworks 课程、Emmanuel Turquin（2019）的《Practical multiple scattering compensation for microfacet models》和 Sebastian Herholz 等（Blender，2026）的玻璃炉测试修复用于核对方向反照率和介质能量守恒，不能把省略补偿当成同画质提速。Tileink 独立重排原查表，把材质粗糙度与两个方向的 IOR 在 CPU 上预插值，GPU 只在线性角度坐标取相邻两点。保留相同的积分节点和补偿公式。线性插值的数学结果相同，改变顺序会产生浮点舍入差异。Bistro #339–340 查过不透明材料的二维方向反照率和预排四角，本轮对应的是粗玻璃的三维透射表。 [Falcor `StandardBSDF`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang#L143-L167) · [Falcor `SpecularMicrofacetBSDF`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/SpecularMicrofacet.slang) · [Kulla 与 Conty](https://blog.selfshadow.com/publications/s2017-shading-course/imageworks/s2017_pbs_imageworks_slides.pdf) · [Turquin](https://blog.selfshadow.com/publications/turquin/ms_comp_final.pdf) · [Blender 炉测试](https://projects.blender.org/blender/blender/pulls/159635) · [Bistro #339–340](bistro-rtxpt.md#339340方向反照率复用与连续四角积分表)

以 `e54c8ccc1` 加本报告保留项为基线。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8，粗玻璃 0.20 原机位、原生 1080p、1 SPP、6 跳、五候选、MIS 开，SER、重建、轮盘及累积关。粗玻璃两轮反序，3 ULP 挡片和玻璃在画外各一轮，预热 60 帧后计 120 帧。先分别做动态键验证回退和编译期固定查询，两组各有同组基线。原样 CPU 参数也附上角度表，避免把表传输差异混入着色器对照。单独把命中角度表后的损失减半，输出图发生变化，确认动态验证真正进入新查表。该诊断图只用于验证分支，帧时不参与对比。两个性能变体的图片各与自己的同机位基线逐字节一致。首次生成固定档脚本时临时补丁的上下文不匹配，修正后才执行 GPU 试验。原始资料在 `artifact/rear-gi/falcor/glass-profile-lut` 与 `glass-profile-lut-fixed`。

| 工况 | 动态组原版 / 候选均值 ms | 固定组原版 / 候选均值 ms | 固定组原版 / 候选 P95 ms |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.682 / 4.635 | 4.681 / 4.533 | 4.698 / 4.552 |
| 粗玻璃、3 ULP 挡片 | 4.666 / 4.624 | 4.668 / 4.517 | 4.681 / 4.536 |
| 玻璃在画外 | 4.295 / 4.329 | 4.296 / 4.305 | 4.310 / 4.332 |

动态回退保持通用性，但付出了额外着色成本，未保留。生产候选利用已有单介质证明，只在 DX12 原始单次 RayGen 的标准无贴图实心场景、一个活跃厚介质、空气外部且无色散时启用。入口在现有参数表内用 26 行角度数据替换 2197 行完整表，GPU 读取 2 行替代 8 行，不增加阶段或资源。厚介质 IOR 以及相对 Glass 闭包的空气侧在此范围一致，透明薄片直射、缓存训练、重建、程序材质等用原 LUT。没有增加采样、完整反弹、阴影或可见性查询。独立数值测试对照两侧和四个通道的三线性查表，包含低粗糙度、空气接近匹配及超出表网格的 IOR。

首轮生产对照误用另一条无透射路径的 `features.opaque`，粗玻璃没有进入新分支，测得 4.682 / 4.681 ms，不计入收益。改用场景描述符的透明裁切状态，与生成 `TI_OPAQUE_SCENE` 的判断一致。确认轮在独立性能回放里验证每个候选实际选中角度表，也验证各原版回放始终使用完整表。

正式确认每档两轮反序，每档 240 帧。新增双网格灯对照以覆盖灯光构成改变。粗玻璃的 `Ray transport` 从 4.631 降至 4.483 ms，显示阶段约 0.051 ms。整帧粗玻璃约从 213.6 到 220.6 GPU FPS，距已测 Falcor 的 3.634 ms 还有 0.900 ms。玻璃移到画外的场景仍留玻璃参与间接路径，平均时间增加 0.011 ms，P95 增加 0.018 ms。没有靠可见面积切换估计器。参数表的介质数据从 35,152 字节缩到 416 字节，未测整进程峰值显存。

| DX12 工况 | 原版 GPU 均值 / P95 ms | 角度表 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.682 / 4.697 | 4.534 / 4.556 |
| 粗玻璃、3 ULP 挡片 | 4.667 / 4.685 | 4.518 / 4.535 |
| 粗玻璃、两个网格灯实例 | 4.865 / 4.887 | 4.715 / 4.737 |
| 玻璃在画外 | 4.296 / 4.310 | 4.307 / 4.329 |

粗玻璃、3 ULP 挡片和玻璃在画外的 PNG 逐字节一致。双网格灯两轮结果一致，与原版相比只有一个像素的一个 8 位色通道变化 1 级。首轮未启用的原始产物在 `artifact/rear-gi/falcor/glass-lut-production`，正式确认在 `glass-lut-production-v2`。

DX12 单线程 Release 重跑 `vitrine_clear`、`vitrine_frosted`、`double_shell`、`water_entry_submerged`、`glass_absorption_depth` 的原始 1 / 4 SPP。`vitrine_frosted` 的 1 SPP 日志确认使用角度表，两个像素各有一个 8 位色通道差 1 级，其余九张图逐字节一致。目检毛玻璃灯边、球轮廓、底面和侧边，并沿用 Cycles 8192 SPP 降噪参考。Vulkan 单线程 Release 对 `vitrine_frosted` 与 `double_shell` 的四张图均保持原 Compute 路径和字节一致，产物在 `artifact/rear-gi/falcor/glass-lut-vulkan`。数值单测、`cargo fmt --check` 与 DX12 Release Clippy 通过，Clippy 有 22 项既有警告。保留固定位形的精简查表，不更新已跟踪的回归图。本轮没有采集 Vulkan 帧时、峰值显存或运动序列。

## 粗玻璃查表优化后的阴影消融

重做 [Falcor 与 Tileink 的阴影消融](#单次-raygen-与-falcor-的阴影消融) 中的 Tileink 部分，原因是上一组基线早于材质缓存、阴影前续追权重和粗玻璃角度表。使用 `e54c8ccc1` 加截至上节保留项，与 Falcor 9.0 既有五候选对照同机位、1080p、1 SPP、6 跳、MIS，关闭 SER、轮盘、重建和累积。RTX 4090 / 621.47，Tileink 自动 DXC 1.8.2502.8、DX12 Agility 620 和单次 RayGen，Falcor Agility 717 与 Slang。各档两轮反序，60 帧预热后每轮计 120 帧。关闭 NEE 时发光命中使用 BSDF 的完整估计权重。按 Jim MacArthur、Martin Stich（NVIDIA，2020）的 GPU 计时说明区分整帧消融与实际指令热点，按 Microsoft DXR 规范和 Falcor 的 `traceVisibilityRay` 选择隔离位置。 [NVIDIA DXR 计时](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/) · [DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags) · [Falcor 可见性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330)

| 模式 | 当前 Tileink GPU 均值 / P95 ms | 既有 Falcor GPU 均值 / P95 ms | 均值差 ms |
| --- | ---: | ---: | ---: |
| 原样 | 4.535 / 4.551 | 3.634 / 3.664 | 0.901 |
| 保留选灯，跳过实际阴影查询 | 3.858 / 3.879 | 3.446 / 3.489 | 0.412 |
| 关闭表面 NEE，Tileink 保留反馈准备 | 2.050 / 2.058 | 1.131 / 1.133 | 0.919 |
| 关闭表面 NEE 和 Tileink 反馈准备 | 1.682 / 1.743 | 1.131 / 1.133 | 0.551 |

跳过阴影时，差距缩小 0.489 ms。阴影查询结果参与 Tileink 的灯光反馈，消融也改变着色器编译结果，差额包含这些相互作用。两种关闭 NEE 的 Tileink PNG 一致，与原样图用途不同。本轮仅复用既有 Falcor 消融，Tileink 插入隔离构建的诊断开关，未改生产光路或预算。原始数据在 `artifact/rear-gi/falcor/light-cost-current`。没有重采硬件计数或显存。

## 相同粗糙度的材质共用方向反照率表

在已保留的粗玻璃损失表之外，Tileink 的标准反射仍用 Smith-GGX 方向反照率、Fresnel 积分和余弦平均量求不透明成分。Falcor 9.0 `StandardBSDF` 的反射波瓣采用不同的材质分解方式。Pharr、Jakob、Humphreys（2023）的《PBRT 4e》与 Emmanuel Turquin（2019）的能量补偿分析用于区分微表面分布与多次散射能量。保留 Tileink 现有的积分节点和所有 BSDF 权重，实验仅在已证明无贴图且各向同性的标准材质里固定粗糙度轴，并保留 specular/glossiness 的原材质解码。第一档按材质号存 33 个角度样本，第二档等粗糙度材质共用一条曲线，并把已有材质表中的只在通用有散射介质使用的字段改存该曲线地址。此前 Bistro #339–340 测试的是跨响应复用或四角查询，本次把粗糙度这一维提前到 CPU，浮点插值顺序有变化。 [Falcor StandardBSDF](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang) · [PBRT](https://www.pbr-book.org/4ed/Reflection_Models/Roughness_Using_Microfacet_Theory) · [Turquin](https://blog.selfshadow.com/publications/turquin/ms_comp_final.pdf)

基线为 `e54c8ccc1` 加本报告保留项，包含粗玻璃角度表。配置同当前阴影消融。粗玻璃两轮反序，画外与 3 ULP 挡片各一轮，预热 60 帧后取每轮 120 帧。三组各变体的 PNG 逐字节一致。

| DX12 工况 | 原版均值 / P95 ms | 按材质存曲线 | 按粗糙度共用曲线 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.530 / 4.553 | 4.912 / 4.934 | 4.453 / 4.474 |
| 粗玻璃、3 ULP 挡片 | 4.516 / 4.535 | 4.880 / 4.908 | 4.444 / 4.461 |
| 玻璃在画外 | 4.306 / 4.326 | 4.770 / 4.791 | 4.220 / 4.234 |

直接用材质号寻址的实现变慢，撤下。正式候选按材质版本缓存共用曲线和索引，最多保留 33 条曲线，总长度不超过原表。每个命中的反照率插值读取 2 行，原版读取 4 行。主场景从 1089 行减少到 99 行，现有参数绑定、采样、可见性和完整反弹预算不变。针对 DX12 单次 RayGen 无贴图标准材质，其他配置沿用完整表。确认轮每档两轮反序，并用日志验证候选确实选中曲线。产物在 `artifact/rear-gi/falcor/albedo-profile` 与 `albedo-profile-production`。

| DX12 工况 | 原版 GPU 均值 / P95 ms | 正式候选 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.534 / 4.553 | 4.453 / 4.476 |
| 粗玻璃、3 ULP 挡片 | 4.518 / 4.538 | 4.443 / 4.462 |
| 粗玻璃、两个网格灯实例 | 4.714 / 4.734 | 4.631 / 4.652 |
| 玻璃在画外 | 4.306 / 4.325 | 4.223 / 4.244 |

粗玻璃 `Ray transport` 从 4.483 降至 4.402 ms，整帧约从 220.5 到 224.5 GPU FPS，和此前 Falcor 3.634 ms 的基线仍差 0.819 ms。主场景、贴灯挡片和画外场景 PNG 逐字节一致。双网格灯仅一个像素的一个 8 位色通道差一级，两个回放结果相同。DX12 单线程 Release 对清玻璃、毛玻璃、水下、吸收和双层玻璃的十张 1080p 1 / 4 SPP 原始快照逐字节一致。Vulkan 的毛玻璃和双层玻璃共四张图亦逐字节一致，仍走原 Compute，记录在 `artifact/rear-gi/falcor/albedo-profile-vulkan`。目检清玻璃球轮廓和灯面，复用了既有 Cycles 8192 SPP 降噪参考。数值测试对照双线性值、重复粗糙度合并、specular/glossiness 解码和曲线数量上限，格式检查和 Release Clippy 通过，Clippy 有 22 项既有警告。保留共用曲线，本轮未测 Vulkan 帧时、整进程峰值显存和运动序列。

## Falcor 静态 BLAS 合并的反向对照

Falcor 9.0 `SceneBuilder::createMeshGroups` 将同一静态坐标系中可合并的网格提交为一个多图元 BLAS。通过原来就提供的 `RTDontMergeStatic` 拆出每个静态网格，继续使用相同输入 `common.gltf`、原机位、1080p、1 SPP、6 跳和五个候选。Juha Sjoholm（NVIDIA，2020）的《Creating Optimal Meshes for Ray Tracing》用于判断什么空间条件下合并可能减少 TLAS 遍历，DXR 规范用于区分几何编号与实例编号。NVIDIA 的 RTX 最佳实践和 RTX 路径追踪白皮书用于评估构建与追踪之间的取舍。此处 Falcor 使用已有构建选项，不移植其源码。本轮不改变顶点和样本序列。 [Falcor 场景分组](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/SceneBuilder.cpp#L1832-L1947) · [Sjoholm，2020](https://developer.nvidia.com/blog/creating-optimal-meshes-for-ray-tracing/) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-using-nvidia-rtx-ray-tracing) · [NVIDIA RTX 白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md) · [DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html)

Falcor Agility 717 / Slang、RTX 4090 / 621.47，关闭 SER、轮盘和累积，保留 MIS。使用与阴影消融相同的五候选 MinimalPayload 插件。四档各跑两轮，第二轮反序，预热 60 帧后每轮保留 120 帧。实际日志确认 1 或 11 个 mesh groups。运行前的第一版脚本生成包含嵌套 PowerShell here-string 解析错误，调整后才执行正式回放。Falcor 隔离插件和着色器在运行后复原。

| Falcor DX12 阴影 | 合并 BLAS，整帧均值 / P95 ms | 拆分 BLAS，整帧均值 / P95 ms | 路径阶段均值，合并 / 拆分 ms |
| --- | ---: | ---: | ---: |
| 原样 | 3.650 / 3.722 | 3.716 / 4.103 | 3.343 / 3.414 |
| 跳过阴影查询 | 3.466 / 3.767 | 3.610 / 3.986 | 3.168 / 3.295 |

同一阴影配置的捕获 PNG 逐字节一致，另外采集的六帧计数逐帧一致。含阴影平均约 1,030 万次阴影线、1,111 万次最近命中，跳过阴影时仍有同样的最近命中量。拆分在这组测试增加约 0.066 ms，关掉阴影后增加约 0.144 ms。本轮尾部波动大于前次对照，按同轮均值解释这一项，不将 P95 的全部变化等同于分组开销。数据在 `artifact/rear-gi/falcor/falcor-mesh-groups`。

Tileink 隔离构建沿用已有 DX12 多几何 BLAS 和逻辑图元编号，临时允许相同变换、相同可见性掩码的刚性网格进入分组。只验证标准 TLAS、无不透明度微图和透明裁切的回放。普通组使用既有可更新构建标志，另一组让静态组只使用 `PREFER_FAST_TRACE`。保留同样的模型、材质、逻辑图元编号和完整光线预算。粗玻璃 TLAS 从 11 个物理实例减至 2 个，3 ULP 挡片从 12 减至 3 个。掩码不同的实例保持分开，各图元保留原逻辑材质。Tileink 使用本报告保留的能量曲线等改动，DX12 Agility 620、自动 DXC 1.8.2502.8，每档同样配置。主场景每档两轮，挡片和画外各一轮，每轮 60 帧预热、120 帧计时。

| Tileink DX12 工况 | 原版 GPU 均值 / P95 ms | 合并 GPU 均值 / P95 ms | 静态构建合并 GPU 均值 / P95 ms |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.524 / 4.829 | 4.546 / 4.567 | 4.588 / 4.840 |
| 3 ULP 挡片 | 4.522 / 4.841 | 4.628 / 4.896 | 4.602 / 4.893 |
| 玻璃在画外 | 4.319 / 4.616 | 4.369 / 4.667 | 4.817 / 5.467 |

两种合并每个工况的 PNG 一致，和原版相比粗玻璃的显示域 RGB MAE 为 1.925，约 5.01% 像素至少一个通道差超过 10。3 ULP 挡片的 MAE 为 0.304，均值约 8.939，仍可见真实遮挡。画质与均值结果不支持部署。这里的 Tileink 合并保留原 TLAS 掩码语义及稳健端点检查，与 Falcor 的单组遮挡实现有实质差异，不能套用 Falcor 的加速幅度。产物在 `artifact/rear-gi/falcor/tileink-static-groups`，未测试 Vulkan 或动态更新。

再让原版的每实例单几何 BLAS 也用合并版本的 `InstanceID + GeometryIndex` 读取对象编号，和实际合并采用同一路着色器编号逻辑。粗玻璃两轮的原版、只改读取、实际合并 GPU 均值 / P95 分别为 **4.630 / 4.843**、**4.583 / 4.878**、**4.797 / 5.072 ms**。3 ULP 挡片单轮分别为 **4.687 / 5.058**、**4.570 / 4.826**、**4.658 / 4.908 ms**。这一组尾部波动也较大。只改读取的两组 PNG 与原版逐字节一致，实际合并与前一批的合并 PNG 一致。物理分组变化才触发了当前复现中的图像差异。同组候选次序和命中 `t` 的差异尚未逐射线归因。没有保留这三种分组试验的源码。对照记录在 `artifact/rear-gi/falcor/tileink-group-identities`。

## 阴影候选的区间与出发平面

Falcor 9.0 的 `traceSceneVisibilityRay` 使用 `ACCEPT_FIRST_HIT_AND_END_SEARCH`。普通 opaque 三角形可以在硬件确认命中，着色器只处理仍需验证的候选。Tileink 的实心阴影使用同一终止标志，并暴露候选来识别出发和灯面图元。在 GPU 已经收到 `TMin` 和 `TMax` 后，Tileink 又检查候选返回的 `t`。Microsoft DXR 1.52 规定三角形相交采用开区间 `TMin < t < TMax`，`CandidateTriangleRayT()` 返回 `float`。测试是否能去掉重复判断，需要保留原始 RayDesc、端点身份和折边规则，并核对贴灯挡片。Dirk Gerrit van Antwerpen（NVIDIA，2023）的双端点误差分析用于区分修改光线区间和去掉候选读取后的比较。Tileink 独立实现以下试验。 [Falcor 可见性源码](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330) · [DXR 光线区间](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-extents) · [DXR 候选距离](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-candidatetrianglerayt) · [NVIDIA Connection Rays](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays)

以 `e54c8ccc1` 加截至上节保留项为基线。RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，1920×1080，1 SPP，单次 RayGen，6 跳、五候选、MIS 开，轮盘、SER、重建和累积关。粗玻璃 0.20 原机位每档两轮反序。贴灯 3 ULP 挡片与玻璃移出画面的工况每档各一轮。每轮预热 60 帧并测量 120 帧。第四个候选保留区间比较，在同实例折边判断里复用材质阶段已算好的出发平面，保留共享顶点和朝向检查，平面无效时重新计算。下表均为 GPU 均值 / P95，单位 ms。

| 试验 | 粗玻璃 | 3 ULP 挡片 | 玻璃移出画面 |
| --- | ---: | ---: | ---: |
| 原样 | 4.582 / 4.864 | 4.556 / 4.828 | 4.314 / 4.615 |
| 去掉 `t <= lo` | 4.557 / 4.861 | 4.545 / 4.798 | 4.344 / 4.641 |
| 去掉 `t >= hi` | 4.578 / 4.878 | 4.530 / 4.799 | 4.364 / 4.636 |
| 同时去掉两端比较 | 4.520 / 4.801 | 4.519 / 4.788 | 4.391 / 4.672 |
| 复用出发平面 | 4.506 / 4.776 | 4.504 / 4.777 | 4.382 / 4.671 |

同一工况所有 PNG 逐字节相同。四个候选都没有发射额外光线，均在玻璃移出画面的对照中变慢。当前没有采用这些候选。原始计时和图位于 `artifact/rear-gi/falcor/shadow-candidate-range`。这一组未测 Vulkan 或显存。

逐射线复核使用同一原样构建，在第 130–133 帧每个 64×64 像素区块取其中 8×8，记录原查询终止前实际返回的三角形候选。三组插桩图都与未插桩原样逐字节相同。

| 工况 | 已记录阴影线 | DXR 返回的候选 | 端点所在实例的候选 | `t <= lo` 或 `t >= hi` |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 | 669,779 | 299,859 | 269,864 | 0 |
| 3 ULP 挡片 | 621,644 | 434,095 | 250,308 | 0 |
| 玻璃移出画面 | 594,736 | 233,997 | 193,986 | 0 |

采样中超过 96 万个候选没有一次触发软件区间拒绝。粗玻璃的候选约 90% 来自出发或灯面所在实例。其中 **106,847 条阴影线**经端点规则验证，仍被同实例的其他图元挡住。省事地按实例跳过这些候选会漏掉真实遮挡。该记录没有证明所有模型、位置和驱动上的浮点返回值都能通过区间检查。插桩只用于计数，未计入性能结果。记录在 `artifact/rear-gi/falcor/shadow-range-capture`。

## 网格灯候选的半球判定与立体角密度

Falcor 9.0 的 `LightTileRISHelper` 先评估预生成灯样本的方向、几何项和提议密度，再用接收面和 BSDF 对候选评分。Tileink 的纯网格灯版原先先生成完整候选，包括三角形投影面积和立体角密度，再判断候选方向是否落在能贡献的半球。隔离试验把半球判定前移，尽早排除不会进入储样的候选。第二档再用 `projected/r²` 直接给储样评分，在胜出后才计算最终 MIS 所需的 `r²/projected`。对极小、极大或非有限值使用原密度检查。两版均保留五个样本的位置、原始光线区间、遮挡规则和续追上限。Pharr、Jakob 与 Humphreys（2023）的《PBRT 4e》三角形采样用于核对面积和立体角的 PDF 关系。Louis Bavoil（NVIDIA，2025）的分析用于区分提前拒绝与延长变量生存期的取舍。试验为独立实现。 [Falcor LightTileRIS](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L67) · [PBRT](https://pbr-book.org/4ed/Shapes/Triangle_Meshes) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

以 `e54c8ccc1` 加截至上节保留项为基线，RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。原粗玻璃 0.20 机位，1080p、1 SPP、单次 RayGen、6 跳、五候选、MIS，关 RR、SER、轮盘、累积。粗玻璃各档两轮反序，3 ULP 挡片和玻璃画外对照各一轮。每轮预热 60 帧并测量 120 帧。以下为 GPU 均值 / P95，单位 ms。

| 试验 | 粗玻璃 | 3 ULP 挡片 | 玻璃移出画面 |
| --- | ---: | ---: | ---: |
| 原样 | 4.620 / 4.959 | 4.639 / 5.094 | 4.367 / 4.840 |
| 提前检查半球 | 4.646 / 4.986 | 4.684 / 5.150 | 4.446 / 4.791 |
| 胜出后求完整密度 | 4.734 / 5.096 | 4.721 / 5.079 | 4.544 / 4.882 |

第一档三组 PNG 逐字节相同。第二档三组单帧显示域 RGB MAE 分别为 **0.976、0.303、0.528**（8 位），均值分别变化 **−0.001、−0.002、−0.001**（四舍五入）。该档改变了评分运算的浮点顺序。单张图无法确认时间序列的方差或实际阴影线数量。两档都没有增加阴影或完整路径预算，均因 GPU 均值回退而撤下。未测 Vulkan 和显存。数据及图片在 `artifact/rear-gi/falcor/triangle-early`。

同批原样的嵌套 GPU 时间戳包含粗玻璃两轮各八帧。`nee_clear`、`nee_counts`、`nee_offsets`、`nee_fill`、`nee_neighborhood`、`nee_reduce` 均值依次为 **0.006、0.007、0.003、0.004、0.062、0.102 ms**。六个显式反馈阶段合计约 **0.184 ms**，不含 RayGen 内的选灯和回写。上文消融的 0.368 ms 还包括着色器编译结果和反馈读写的相互影响，不能全归入这六个阶段。以 Jim MacArthur 与 Martin Stich（NVIDIA，2020）的计时方法作为区分细分计时和整帧差值的参考。 [NVIDIA DXR 计时](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/)

## 复用选灯与反馈的随机序列输入

Falcor 9.0 的 `LightTileRISHelper` 分开构造屏幕块选择和候选储样的随机序列。Tileink 的序列来自像素、帧、反弹深度和候选索引，其中 `pcg(frame)` 在全帧相同，`pcg(depth + 常量)` 和反馈事件的键在同一反弹相同。试验沿用仓库已有的 CPU 和 HLSL PCG RXS-M-XS，第一档预计算帧键，第二档还把帧键与每反弹的选灯、直射反馈、发光反馈键在 CPU 做异或后传给 GPU。保留原有每像素、候选和事件的最后一次哈希，因此应生成相同的序列。第一档使用参数表中的一项空闲字段。第二档在 6 跳时附加 8 行、共 128 字节。两档均不增加 GPU 阶段或绑定。Mark Jarzynski 与 Marc Olano（2020）的图形哈希分析及 Louis Bavoil（NVIDIA，2025）的着色器活跃状态分析用于核对移除单线程运算与增加读取之间的取舍。实现独立，继续使用 Tileink 已有哈希。 [Falcor LightTileRIS](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L56) · [Jarzynski、Olano](https://jcgt.org/published/0009/03/02/) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

以 `e54c8ccc1` 加截至上节保留项为基线，RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。原粗玻璃 0.20 机位，1080p、1 SPP、单次 RayGen、6 跳、五候选、MIS，关 RR、SER、轮盘、累积。粗玻璃各档两轮反序，两灯和玻璃画外各一轮。每轮预热 60 帧并测量 120 帧。以下为 GPU 均值 / P95，单位 ms。

| 试验 | 粗玻璃 0.20 | 粗玻璃，两组网格灯 | 玻璃移出画面 |
| --- | ---: | ---: | ---: |
| 原样 | 4.724 / 5.212 | 4.786 / 5.342 | 4.433 / 4.794 |
| 只预计算帧键 | 4.638 / 5.147 | 4.797 / 5.329 | 4.437 / 4.958 |
| 同时预计算反弹键 | 4.639 / 5.004 | 4.824 / 5.280 | 4.454 / 4.788 |

各档同工况 PNG 逐字节相同。查表版本在两个附加工况均值回退，首轮证据不足以采用。原始数据在 `artifact/rear-gi/falcor/nee-hash-hoist`。

第二组将帧键复用拆为只供选灯、只供反馈、两者合用。粗玻璃 0.20 机位四档均测两轮，共各 240 帧，与同次原样比较。其他三个工况只测两者合用，粗玻璃 0.45 每档一轮，其余各两轮。各工况前后图逐字节相同。

| 工况或变体 | 原样 GPU 均值 / P95 ms | 候选 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20，只改选灯 | 4.657 / 5.010 | 4.643 / 5.022 |
| 粗玻璃 0.20，只改反馈 | 4.657 / 5.010 | 4.655 / 5.025 |
| 粗玻璃 0.20，合用 | 4.657 / 5.010 | 4.630 / 5.071 |
| 粗玻璃，两组网格灯 | 4.931 / 5.479 | 4.779 / 5.337 |
| 玻璃移出画面 | 4.445 / 4.889 | 4.398 / 4.798 |
| 粗玻璃 0.45 | 4.953 / 5.381 | 4.916 / 5.406 |

合用版在独立进程对照中平均帧时皆下降，粗玻璃 0.20 和 0.45 的 P95 仍增加。两灯组本次原样的均值比首轮大约 0.145 ms，明显超出预期优化量级，因此继续做同进程交替对照。独立进程数据位于 `artifact/rear-gi/falcor/nee-hash-confirm`。

第三组在同一个 DX12 上下文中用两个独立渲染器和输出纹理。两者各预热 60 帧，再计时 240 帧，每对交换先后顺序。粗玻璃 0.20 有一组两边都用原版的控制，并对合用帧键版重复两次，第二次反转初始出场顺序。玻璃画外和两个网格灯各测一组。全部输出 PNG 逐字节相同。第一版隔离宿主的 `Result` 名称与既有别名重叠，改用完整类型名后通过构建，失败版本未计时。以下为 GPU 整帧结果，单位 ms。

| 工况 | 原样均值 / P95 | 对侧均值 / P95 | 配对差值中位数 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20，两边均用原样 | 4.679 / 5.162 | 4.656 / 5.064 | −0.007 |
| 粗玻璃 0.20，合用帧键 | 4.657 / 5.104 | 4.648 / 5.093 | −0.022 |
| 粗玻璃，两组网格灯 | 4.861 / 5.311 | 4.812 / 5.253 | −0.024 |
| 玻璃移出画面 | 4.420 / 4.863 | 4.395 / 4.779 | −0.015 |

主工况两轮的配对差值中位数均略降，但均值合计只改善 0.009 ms，比原样对原样的 0.023 ms 均值差还小。独立进程显示的主工况收益没有在同进程对照中得到同样幅度。本轮未保留帧键或反弹键改动，未测 Vulkan 和显存。原始记录位于 `artifact/rear-gi/falcor/nee-hash-ab`，包含独立渲染器的逐帧 GPU 时间和最终 PNG。

## 用端点净空选择硬件阴影查询

Falcor 9.0 在网格灯连接的两端处理自交，实心遮挡由硬件确认后结束。直接照用端点偏移会漏掉本报告中的 3 ULP 挡片。此次沿用 Tileink 原阴影线的 `Origin`、`Direction` 和照明几何，只有在两个端点的短区间都通过净空检查时才修改 `TMin`、`TMax`，启用实心首命中。失败的连接继续用原查询。Dirk Gerrit van Antwerpen（NVIDIA，2023）和 Carsten Wächter、Nikolaus Binder（2019）用于核对两端的自交与浮点误差。Microsoft DXR 1.52 用于核对三角形开区间与 opaque 标志，Thiago Ize（2013）用于区分浮点求交误差和实际净空。按 Tomas Akenine-Möller（2001）的分离轴检查独立构建几何证书，未复用 Falcor 着色器。 [Falcor 发光灯样本](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L556) · [Falcor 可见性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330) · [van Antwerpen](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays) · [Wächter、Binder](https://research.nvidia.com/publication/2019-03_fast-and-robust-method-avoiding-self-intersection) · [DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-extents) · [Ize](https://jcgt.org/published/0002/02/02/paper.pdf) · [Akenine-Möller](https://doi.org/10.1080/10867651.2001.10487535)

离线构建每片三角形的 16×16 重心格，检查带保守外扩的局部盒是否和除自身外的任一三角形重叠。每三角形用 32 字节保存位图，另用 16 字节保存平面法线和距离上限。粗玻璃场景整表含 407 个 `uint4`，6,512 字节，作为已有参数表的附表。实际查询用当前命中和灯面采样自带的重心坐标选格，再结合方向与平面的夹角限制可缩减的长度。真实边缘、掠射或未通过净空检查继续走原查询。表只用离线回放提供的世界三角形生成，未测动态更新成本，也未证明给定浮点误差余量适用于所有几何变换和驱动。

以 `e54c8ccc1` 加截至上节保留项为基线。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。粗玻璃 0.20 原机位，1080p、1 SPP、单次 RayGen、6 跳、五候选、MIS，关 RR、SER、轮盘和累积。粗玻璃两轮反序，两个挡片和玻璃画外各一轮。各轮预热 60 帧，计时 120 帧。性能版每条阴影线只发一个查询。计数版在第 130–133 帧每个 64×64 区块的 8×8 子集，用原查询和缩短区间后的硬件查询逐条核对遮挡，仅以原查询生成图像。以下 GPU 均值 / P95 以 ms 计，计数版不计入性能。

| 工况 | 原版 | 独立硬件查询入口 | 捕获的阴影线 | 通过两端检查 | 可见性不一致 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.601 / 5.059 | 4.940 / 5.446 | 669,779 | 207,374 | 0 |
| 3 ULP 挡片 | 4.705 / 5.081 | 4.945 / 5.406 | 621,644 | 102,092 | 0 |
| 256 ULP 挡片 | 4.631 / 5.020 | 4.937 / 5.434 | 621,812 | 179,785 | 0 |
| 玻璃移出画面 | 4.343 / 4.741 | 4.616 / 5.042 | 594,736 | 168,773 | 0 |

四组原版、计数版与独立硬件查询入口的 PNG 各自逐字节相同。带 3 ULP 挡片时，可走硬件查询的线从约 30.96% 降到 16.42%。灯底两个图元收到的 **206,854** 条样本连接全部保留完整端点检查。挡片在 256 ULP 处时，灯底的 **77,677** 条通过净空检查，仍全部判为遮挡。独立入口所有工况均变慢。实测差值包含查表、资格判定和编译器为两个查询入口生成的代码。原始数据与离线表位于 `artifact/rear-gi/falcor/shadow-clearance-cells`。

第二版共用一个 `RayQuery`。在原 `TraceRayInline` 动态设置实心或候选标志，并在选择硬件时读取已确认的状态；保留原查询的候选处理正文。相同粗玻璃工况两轮反序，其他各一轮。三组 PNG 均逐字节相同，粗玻璃另测 669,779 条逐射线记录，其中 207,374 条切换到硬件，零个遮挡差异。

| 工况 | 同组原版 GPU 均值 / P95 ms | 共用入口 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.610 / 5.004 | 4.795 / 5.220 |
| 3 ULP 挡片 | 4.659 / 5.065 | 4.841 / 5.148 |
| 玻璃移出画面 | 4.498 / 4.884 | 4.724 / 5.105 |

第三版隔离区间检查与动态查询标志的成本。同组测试原版、编译保留共用查询但每个实际帧用统一条件绕开查表、执行净空检查且继续用非不透明候选、执行净空检查并按资格切到硬件。粗玻璃各档两轮反序，玻璃画外各一轮。各组 PNG 逐字节相同。

| 试验 | 粗玻璃 GPU 均值 / P95 ms | 玻璃画外 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 原样 | 4.676 / 5.071 | 4.503 / 4.882 |
| 保留共用查询，回放跳过净空检查 | 4.742 / 5.055 | 4.510 / 4.980 |
| 检查净空与缩减区间，原候选标志 | 4.851 / 5.312 | 4.556 / 4.939 |
| 检查净空与缩减区间，可选硬件首命中 | 4.896 / 5.344 | 4.623 / 5.148 |

即便不执行查表，保留这套控制流的粗玻璃均值仍增加约 0.066 ms。执行查表、继续用原候选标志的版本已经回退，切到硬件首命中在此实现又增加了均值。由于这些档也改变编译结果，各差值不能当成单个分支、读取或指令的独立耗时。两种入口都未进入生产，Vulkan、整进程显存和动态几何维护成本未测。共用入口与消融产物分别在 `artifact/rear-gi/falcor/shadow-clearance-cells/shared` 和 `artifact/rear-gi/falcor/shadow-clearance-cells/cost`。

## 无贴图标准材质的紧凑参数表

Falcor 9.0 从材质头读取活跃波瓣，在 `StandardBSDF` 中组织漫反射、透射和镜面响应。Tileink 的单次 RayGen 已从同一个帧参数缓冲读取完整的十二行材质常量。进一步核对 `ti_evaluate`、`ti_material_lobes` 和 `ti_response`，原始无贴图标准路径可以省去清漆、织物、各向异性、薄膜与背面漫透射字段。与 [材质常量搬到帧表](#命中使用的材质常量和网格灯索引) 区分，这次减少帧表占用和实际读取字段。保留金属度、粗糙度、材质标志、IOR、自发光、底色、镜面因子、透射、厚度和方向反照率表的地址。原始浮点按位保存，仍用各自的 metallic-roughness 或 specular-glossiness 解码，并保留介质边界和能量补偿。没有复用 Falcor 的材质实现。

Walter、Marschner、Li、Torrance（2007）、Eric Heitz（2018）及 Pharr、Jakob、Humphreys（2023）用于区分材料中缺失的波瓣和必须保留的玻璃、GGX 权重。Louis Bavoil（NVIDIA，2025）和 Chris Bieneman（Microsoft）的 HLSL Math Modes 提案用于解释活跃状态与严格浮点的取舍。旧 Bistro #80、#221 试过跳过零玻璃贡献的候选评分，本轮的首批试验比较同一反射响应里的菲涅耳共享，以及宿主证明整张材质表无金属后的专用变体。 [Falcor `StandardBSDF`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/BSDFs/StandardBSDF.slang#L143-L191) · [Walter 等](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html) · [Heitz](https://jcgt.org/published/0007/04/01/) · [PBRT](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Bieneman](https://microsoft.github.io/hlsl-specs/proposals/0009-math-modes/) · [Bistro 历史记录](bistro-rtxpt.md)

以 `e54c8ccc1` 加截至上节保留项为基线，RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。同一粗玻璃 0.20 机位，1080p、1 SPP、单次 RayGen、6 跳、五候选、MIS，关 RR、SER、轮盘和累积。粗玻璃每档两轮、第二轮反序，其他工况各一轮。每轮预热 60 帧、计时 120 帧。所有变体未增加完整路径、阴影或可见性查询预算。各表中的同工况 PNG 逐字节一致。下表为 GPU 均值 / P95，单位 ms。

| 第一组 | 粗玻璃 | 3 ULP 挡片 | 玻璃移出画面 |
| --- | ---: | ---: | ---: |
| 原样 | 4.609 / 4.950 | 4.566 / 4.920 | 4.433 / 4.836 |
| 特化无贴图标准波瓣 | 4.589 / 5.039 | 4.519 / 5.052 | 4.321 / 4.820 |
| 复用反射菲涅耳 | 4.663 / 5.119 | 4.620 / 4.960 | 4.460 / 4.858 |
| 去掉无金属调色板的金属响应 | 4.925 / 5.280 | 4.956 / 5.487 | 4.887 / 5.507 |
| 合用上述三项 | 4.849 / 5.335 | 4.869 / 5.335 | 4.743 / 5.194 |

| 第二组 | 粗玻璃 | 3 ULP 挡片 | 玻璃移出画面 | 两组网格灯 |
| --- | ---: | ---: | ---: | ---: |
| 原样 | 4.655 / 5.121 | 4.647 / 5.048 | 4.354 / 4.740 | 4.776 / 5.130 |
| 只特化标准波瓣 | 4.606 / 5.002 | 4.625 / 5.078 | 4.292 / 4.672 | 4.684 / 5.031 |
| 紧凑参数表及标准波瓣 | 4.550 / 5.006 | 4.464 / 4.819 | 4.242 / 4.655 | 4.626 / 4.988 |

反射菲涅耳和去金属试验撤下。紧凑版将每材质从 192 字节缩至 80 字节，粗玻璃的十一份材质记录从 2,112 字节降到 880 字节。用已有 DX12 单次 RayGen 的无贴图标准材质证明启用，继续使用原有帧参数缓冲。初筛产物在 `artifact/rear-gi/falcor/lobe-work` 与 `artifact/rear-gi/falcor/material-compact`。

用正式代码在隔离构建里复测，基线保留此前的方向反照率表，回放日志确认只有紧凑版选择新格式。每个工况各两轮、第二轮反序，均为 240 帧。四组前后 PNG 逐字节一致。

| DX12 工况 | 原样 GPU 均值 / P95 ms | 紧凑版 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.647 / 5.018 | 4.525 / 4.979 |
| 3 ULP 挡片 | 4.698 / 5.098 | 4.559 / 4.934 |
| 玻璃移出画面 | 4.477 / 4.819 | 4.328 / 4.674 |
| 两组网格灯 | 4.891 / 5.271 | 4.745 / 5.159 |

单线程 DX12 Release 重渲 `vitrine_clear`、`vitrine_frosted`、`double_shell`、`rough_mesh_light_grazing`、`near_mesh_light_occlusion` 和 `textured_mesh_light`，关闭 RR 和薄片直射以覆盖该原始路径。清玻璃与毛玻璃的 1 SPP 进入 RayGen，其余进入 Compute。前后共对比 12 张 1080p 的 1 / 4 SPP PNG，均逐字节相同。Vulkan 单线程 Release 重渲 `vitrine_frosted` 和 `double_shell`，四张同配置 PNG 逐字节相同，均走 Compute。查看了毛玻璃的灯边、球和轮廓。打包字段的独立测试、`cargo fmt` 与 DX12 Release Clippy 通过，Clippy 有 22 项既有警告。正式版计时和快照位于 `artifact/rear-gi/falcor/material-compact-production` 与 `material-compact-vulkan`。这一轮未测 Vulkan 帧时、峰值显存或游戏帧率。

再用最终构建按 Tileink、Falcor、Falcor、Tileink 的顺序交替运行粗玻璃 0.20 原机位，各 120 个计时帧。Falcor 为 `759aad033ff610fb0d82c74f7e0a508d0096d5f2` 的独立构建，沿用单组静态 BLAS、MinimalPayload 以及每个合格顶点固定五候选的诊断配置。两套渲染器各用自身的材质和采样实现，保持分辨率、机位、采样、最大反弹、候选数与 SER 开关对齐。GPU 整帧均值 / P95 为 **Tileink 4.536 / 4.936 ms，Falcor 3.838 / 4.320 ms**，差约 **0.698 ms**。两次反序测量的对应均值差为 0.575 和 0.821 ms，可见本机短测有波动。生产验证的 0.122 ms 收益来自上表 Tileink 自身前后版本的交错对照。资料在 `artifact/rear-gi/falcor/material-compact-falcor`。

## 仅有平移的实例省去线性变换

Falcor 9.0 的 `loadShadingData` 通过 `getVertexData` 取得当前三角形的世界位置和法线，再建立着色状态。回查 Tileink 的同一段，着色重建和实体边界候选都读实例变换。线性部分恰好是单位矩阵时，边向量、法线和法线微分在两个空间中相同，世界位置只需加上平移。Tileink 独立使用宿主实例矩阵选择编译变体，继续用顶点和重心坐标重建交点。朝向修正、自命中判定和安全出发区间保留。缩放、旋转、镜像和 GPU 更新的实例仍由通用变换处理。之前预存余因子要多读一张表，本次没有添加 GPU 表。 [Falcor 9.0 `LoadShadingData`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LoadShadingData.slang#L150) · [Falcor 9.0 `Scene::getVertexData`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.slang#L487) · [Pharr、Jakob、Humphreys，PBRT 4e，2023，Applying Transformations](https://pbr-book.org/4ed/Geometry_and_Transformations/Applying_Transformations) · [PBRT 4e，Triangle Meshes](https://pbr-book.org/4ed/Shapes/Triangle_Meshes) · [Dirk Gerrit van Antwerpen，NVIDIA，2023，Solving Self-Intersection Artifacts in DirectX Raytracing](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/)

另核对用硬件正反面代替边界平面计算的可能。DXR 的三角形正反面由对象空间绕序及实例标志决定，Vulkan 对类似实例标志也明确限定对象空间。两者都没有提供当前世界空间折边检查所需的法向量，故未做这一替换。 [Microsoft，DXR Functional Spec 1.52，CandidateTriangleFrontFace](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-candidatetrianglefrontface) · [Khronos，Vulkan，VkGeometryInstanceFlagBitsKHR](https://docs.vulkan.org/refpages/latest/refpages/source/VkGeometryInstanceFlagBitsKHR.html)

基线为 `e54c8ccc1` 加本报告截至紧凑材质表的保留改动。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。同一 1080p 粗玻璃 0.20、1 SPP、单次 RayGen、6 跳、五候选、MIS，关闭 RR、SER、轮盘和累积。每轮预热 60 帧、测 120 帧，粗玻璃跑两轮并反序。工况内的前后 PNG 逐字节一致。未改动发射的完整路径、可见性与阴影查询预算。

| 变体 | 粗玻璃平均 / P95 ms | 3 ULP 挡片平均 / P95 ms | 玻璃画外平均 / P95 ms |
| --- | ---: | ---: | ---: |
| 原样 | 4.365 / 4.787 | 4.370 / 4.793 | 4.151 / 4.337 |
| 只共享交点重建与着色的三角形叉积 | 4.366 / 4.580 | 4.369 / 4.797 | 4.158 / 4.399 |
| 只特化命中着色 | 4.297 / 4.693 | 4.305 / 4.737 | 4.085 / 4.307 |
| 命中着色及三角形读取一起特化 | 4.194 / 4.609 | 4.201 / 4.623 | 4.009 / 4.462 |
| 上项再共享叉积 | 4.194 / 4.618 | 4.200 / 4.624 | 3.993 / 4.234 |

共享叉积在粗玻璃主要工况未带来可复现的均值收益，未接入。几何特化的选择按场景版本缓存，仅限现有 DX12 无贴图标准材质单次 RayGen，且全部绑定实例必须通过检查。已知线性变换保持单位阵时统一走同一变体，非零平移正常计算世界位置。初筛产物在 `artifact/rear-gi/falcor/affine-geometry`。

正式版在同一隔离回放中与仅关闭几何特化的基线对照。前后三种原工况各两轮反序，非零平移和混合变换各一轮。非零平移附在每个场景实例上并同步平移机位，混合组再给一个实例施加反射和非均匀缩放。日志检查确认混合组使用通用代码。各组前后 PNG 逐字节一致。

| DX12 工况 | 基线 GPU 均值 / P95 ms | 正式版 GPU 均值 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.360 / 4.784 | 4.194 / 4.616 |
| 3 ULP 挡片 | 4.361 / 4.776 | 4.203 / 4.638 |
| 玻璃移出画面 | 4.152 / 4.403 | 3.998 / 4.251 |
| 粗玻璃，非零平移 | 4.371 / 4.785 | 4.198 / 4.622 |
| 粗玻璃，混合变换，通用路径 | 4.360 / 4.554 | 4.364 / 4.778 |

混合档两端都执行相同的通用着色器，单轮 P95 差额记录本机短测波动。产物在 `artifact/rear-gi/falcor/translation-only-production`。此次未测 Bistro 游戏帧率或运行峰值显存。

DX12 单线程 Release 重渲清玻璃、毛玻璃、双壳、掠射网格灯、贴近遮挡网格灯和贴图发光体。对照关闭 RR 和薄片直射，清玻璃与毛玻璃的 1 SPP 进入 RayGen，4 SPP 和其余场景走 Compute。12 张 1080p PNG 逐字节一致。Vulkan 单线程 Release 重渲毛玻璃与双壳，四张 PNG 逐字节一致，均走 Compute。Vulkan 用于检查回退，未测帧时。矩阵资格单测、`cargo fmt` 和 DX12 Release Clippy 通过，Clippy 有 22 项既有警告。

对正式版按 Tileink、Falcor、Falcor、Tileink 顺序再跑粗玻璃 0.20，各两轮，每轮 120 个计时帧。Falcor 沿用上一节的独立五候选构建。平均 / P95 GPU 时间为 **Tileink 4.194 / 4.618 ms，Falcor 3.669 / 4.082 ms**。同轮均值仍相差 **0.525 ms**。两次反序对照的均值差分别为 0.526 / 0.525 ms。两边的实现、着色器编译器、DX12 运行时和随机序列各自保留。资料在 `artifact/rear-gi/falcor/translation-only-falcor`。Falcor 的源码和插件已恢复，SHA-256 与测试前一致。

## 几何特化后的剩余差额

此前的五候选阴影消融在紧凑材质和几何特化之前完成。为确定最后约半毫秒应该从哪里查，用正式版本复跑同一个粗玻璃机位，将两套代码中实际发射阴影线的位置各自关闭一次，再关表面 NEE，Tileink 另拆掉自有的 NEE-AT 反馈准备。关闭 NEE 时按只剩 BSDF 提议的估计处理发光命中。所有消融只在隔离构建中运行。沿 NVIDIA GameWorks Falcor 9.0 的 `traceSceneVisibilityRay` 和 Tileink 的 `ti_direct_visibility` 插入开关。按 Jim MacArthur、Martin Stich（NVIDIA，2020）的计时说明，消融差额是整体帧时变化，包含编译器和后续光照反馈的影响。 [Falcor 9.0 `RaytracingInline`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L310) · [NVIDIA，Profiling DXR Shaders with Timer Instrumentation](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/)

同一 RTX 4090、DX12、1080p、1 SPP、6 跳、五候选、MIS。两边各档两轮反序，预热 60 帧并计时 120 帧。Tileink 加载 Agility 620、自动 DXC 1.8.2502.8，Falcor 沿用 Agility 717 和 Slang。跨引擎短测前后各补一轮 Tileink 完整版，GPU 均值分别为 4.189 和 4.193 ms，与 Tileink 消融序列的完整版一致。

| 模式 | Tileink 平均 / P95 ms | Falcor 平均 / P95 ms | GPU 均值差 ms |
| --- | ---: | ---: | ---: |
| 完整光路 | 4.196 / 4.618 | 3.680 / 4.092 | 0.516 |
| 保留选灯，跳过阴影查询 | 3.655 / 3.879 | 3.482 / 3.898 | 0.173 |
| 关闭表面 NEE | 1.867 / 1.944 | 1.139 / 1.139 | 0.728 |
| 关闭表面 NEE，Tileink 同时关闭反馈准备 | 1.538 / 1.606 | 1.139 / 1.139 | 0.399 |

跳过阴影查询后，同组均值差缩小 0.343 ms。选灯和反馈仍存在，差值包含返回可见结果对后续计算的影响。这一轮没有硬件停顿计数，也没有重新统计各自成片发出的阴影射线数量。消融会改变可见性或直接光估计，只用于诊断。Tileink 关闭两档表面 NEE 的 PNG 相同，完整版 PNG 与上一节一致。Falcor 逆向改动和 Tileink 插桩均留在隔离测试脚本。原始时序和输出位于 `artifact/rear-gi/falcor/light-cost-post-geometry` 和 `light-cost-post-geometry-falcor`。

## 阴影候选分类与退出方式

在几何特化后的版本细分现有阴影候选计数。旧记录已区分端点所属实例和第三实例，无法区分精确命中的出发图元、灯面和同实例真实障碍。按 NVIDIA GameWorks Falcor 9.0 的可见性循环与 Microsoft DXR 1.52 的 `Proceed`、`Abort` 及候选提交契约，分别用现有原样直接返回、显式 `Abort` 后返回、提交候选并让首命中标志结束查询。Juha Sjoholm（NVIDIA，2022）的 RTX 指南说明非不透明候选会打断求交，且建议尽量缩短候选工作。本轮没有改原光线区间、候选身份规则或着色公式，也未将阴影图元设为不透明以跳过检查。复测早读图元编号和分别处理两端，是为了验证上一轮几何改动是否改变这两个旧候选的成本。 [Falcor 可见性源码](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L239) · [DXR RayQuery Abort](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-abort) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/#non-opaque-geometries)

RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。同一 1080p 粗玻璃 0.20 机位，1 SPP、6 跳、五候选、MIS，关轮盘、重建、SER 和累积。用第 130–133 帧的每个 64×64 块左上 8×8 像素，记录原查询终止前的三角形。各组计数之和与候选数一致。原图和插桩图逐字节相同，计数轮独立于性能轮。

| 工况 | 阴影线 | 无候选的阴影线 | 候选 | 精确出发图元 | 精确灯面图元 | 同实例真实遮挡 | 第三实例遮挡 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 粗玻璃 | 669,779 | 384,345 | 299,859 | 77,759 | 85,258 | 106,847 | 29,995 |
| 3 ULP 挡片 | 621,644 | 239,994 | 434,095 | 87,760 | 81,175 | 81,373 | 183,787 |
| 玻璃在画外 | 594,736 | 379,556 | 233,997 | 102,500 | 91,486 | 0 | 40,011 |

本采样没有出现需要进入出发面邻接几何读取的近共面候选，也没有发现同灯实例的另一图元成为候选。粗玻璃约 57.4% 的阴影线无候选。剩余 299,859 个候选中，163,017 个只需排除精确端点，仍有 106,847 个被同一出发实例中的其他图元阻挡。此结果不支持把这段差距归给重复读取共享边，也不支持排除整个出发实例。

| DX12 候选处理 | 粗玻璃平均 / P95 ms | 3 ULP 挡片平均 / P95 ms | 玻璃画外平均 / P95 ms |
| --- | ---: | ---: | ---: |
| 原样 | 4.190 / 4.615 | 4.201 / 4.628 | 3.989 / 3.999 |
| 读距离前检查端点身份 | 4.191 / 4.615 | 4.197 / 4.622 | 3.997 / 4.245 |
| 再拆开源折边和灯共享边 | 4.192 / 4.613 | 4.203 / 4.631 | 3.993 / 4.215 |
| 接受真实遮挡后显式 Abort | 4.194 / 4.618 | 4.196 / 4.622 | 3.994 / 4.210 |
| 提交遮挡候选再结束查询 | 4.192 / 4.620 | 4.197 / 4.602 | 4.003 / 4.251 |

粗玻璃两轮反序，其余各一轮。每轮预热 60 帧，测 120 帧。相同工况的图逐字节一致，没有增加完整路径或阴影查询。各候选均无稳定收益，未进入生产。首次脚本的换行符导致运行列表仍只有三个原样工况，修正后才采集计数和正式对照。资料在 `artifact/rear-gi/falcor/shadow-candidate-classes`，未测显存或 Vulkan。

## 在阴影前后做 RayGen 执行重排

粗玻璃的阴影候选处理大多是过滤精确端点，候选几何读取的优化余量有限。Falcor 9.0 在续追命中后用 `HitObject` 提示后续着色的相干性。Tileink 独立比较另一位置，只在原样单次 RayGen 的直接阴影前用 `MaybeReorderThread` 根据阴影方向八分区或源实例编号重排。光线、候选数、随机序列和所有遮挡判据保持原输入。按 Louis Bavoil（NVIDIA，2025）的活跃状态分析，重排收益取决于后续工作节省能否抵消排程和状态迁移。Microsoft DXR 1.52 支持只传相干性提示，本试验不换成传统 hit shader。分别测自动 DXC 1.8.2502.8 的原样和自动 DXC 1.9.2609.5 的 `lib_6_9`，后者有同编译器的无重排对照。日志确认 RTX 4090 支持重排，实际加载 Agility 620。 [Falcor 9.0 局部命中重排](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/TracePassMinimalPayload.rt.slang#L282) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Microsoft DXR 1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#maybereorderthread)

同一 1080p、1 SPP、6 跳和五候选，MIS 开，轮盘、重建与累积关。粗玻璃 0.20 每档两轮反序，贴灯 3 ULP 挡片和玻璃画外各一轮。每轮预热 60、计时 120 帧。

| DX12 模式 | 粗玻璃平均 / P95 ms | 3 ULP 挡片平均 / P95 ms | 玻璃在画外平均 / P95 ms |
| --- | ---: | ---: | ---: |
| DXC 1.8 原样 | 4.194 / 4.613 | 4.203 / 4.625 | 3.999 / 4.261 |
| DXC 1.9，SM 6.9，不重排 | 4.370 / 4.789 | 4.362 / 4.787 | 4.218 / 4.640 |
| SM 6.9，按阴影方向重排 | 8.803 / 9.122 | 10.716 / 11.024 | 8.260 / 8.654 |
| SM 6.9，按源实例重排 | 8.646 / 9.014 | 10.634 / 10.950 | 8.241 / 8.645 |

不重排的两个编译器输出逐字节相同。重排后的粗玻璃两轮图间哈希不一致，与不重排图的显示域 RGB MAE 为 0.976–1.931，像素的最大通道差超过 10 的比例为约 2.14%–5.03%。显示域整图均值变化低于 0.01，不能从单张 1 SPP 图认定存在系统能量偏差。

继续用同一编译器把重排位置放到阴影查询之后，并独立关闭 NEE-AT 反馈。保留反馈时，查询前 / 后重排分别为 **8.801 / 8.832 ms**，两轮均出现图像变化，无重排为 **4.370 ms**。关闭反馈时，无重排、查询前重排、查询后重排分别为 **3.031、12.073、13.393 ms**，各档两轮所得的六张图逐字节相同。关闭反馈仅用于诊断。原始数据位于 `artifact/rear-gi/falcor/raw-shadow-reorder` 和 `raw-shadow-reorder-feedback-check`。

Microsoft DXR 1.52 规定，同一个 dispatch index 在重排点前写入 UAV、重排点后再普通读取时，UAV 必须声明 `reordercoherent`，且写方须在重排前执行 `Barrier(UAV_MEMORY, REORDER_SCOPE)`。试验中的 `ti_at_offer` 跨反弹读取前一次写入的像素票，原始单次 RayGen 没有重排点，因此这里原本不需要该屏障。试验新增重排才引入了这一条件。 [HLSL SER 规范，Memory coherence and visibility](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#reorder-points---memory-coherence-and-visibility)

在方向重排档给 `nee_output` 增加 `reordercoherent`，并在阴影重排前加 `REORDER_SCOPE` 屏障。保留全部反馈和原候选及着色。首次以单方括号声明限定符，DXC 拒绝编译。以最小 RayGen 验证 DXC 1.9.2609.5 接受存储限定词后，在原实验中改用该写法。同一粗玻璃机位两轮反序，无重排 SM 6.9 为 **4.366 / 4.787 ms**，带正确屏障的方向重排为 **12.075 / 12.444 ms**，四张 PNG 与 DXC 1.8 原图逐字节相同。这组复测确认需要跨该重排点保证反馈票可见，也确认补齐一致性后仍无性能收益。该结果只适用于此处每次阴影前的重排点，未验证已存在的 Local 续追重排。没有增加光线，也没有保留试验改动。正确性复测在 `artifact/rear-gi/falcor/raw-shadow-reorder-coherent`，未测 Vulkan、显存或 Nsight 硬件停顿。

## 灯光反馈的块内排序

几何特化后的消融显示两边的阴影差额较大，Tileink 仍有独立的选灯反馈阶段。Falcor 9.0 的 `GenerateLightTiles` 按灯类预采样并按位置写灯样本。Tileink 的 `nee_reduce` 则用同一工作组内 128 个反馈灯号构成排序列表，按合并灯面的编码关联每个条目的重复次数。五候选和 MIS 会消费这份表。为减少阶段本身的工作量，本轮保持灯号、排序、重复次数和采样地址，独立改换列表构造方式。直方图和扫描参考 Nadathur Satish、Mark Harris 与 Michael Garland（2009）的块内整数排序；交换排序沿用 Kenneth Batcher（1968）的比较网络。Microsoft 的 wave 操作契约用于限制跨 lane 数据交换，包含 lane 与工作组编号不对齐时的回退。不复用 Falcor 或论文的代码。 [Falcor 9.0 `GenerateLightTiles`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/GenerateLightTiles.cs.slang) · [Satish、Harris、Garland，2009](https://research.nvidia.com/publication/2009-05_designing-efficient-sorting-algorithms-manycore-gpus) · [Batcher，1968](https://doi.org/10.1145/1468075.1468121) · [Microsoft HLSL `WaveReadLaneAt`](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat) · [Microsoft Shader Model 6.5 `WaveMatch`](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_ShaderModel6_5.html#wavematch)

小灯表的条件是全视图最多 32 个灯条目，因合并区间的编码 `2*first+width` 小于 64。先在工作组内数每个编码的次数，按前缀和还原原来的有序表。前缀档每个 lane 负责固定的两个输出地址，查找其编码和重复次数。散写档每个编码自行写对应的输出区间。波内聚合档把同一波内的相同编码先用 `WaveMatch` 合并，再更新组内计数。另一条路线保留原比较网络，用 wave shuffle 替换同波内交换，跨波交换仍走共享内存。

基线为 `e54c8ccc1` 加截至几何特化及紧凑材质的保留改动。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。同一粗玻璃 0.20 机位，原生 1080p、1 SPP、6 跳、五候选及 MIS，关闭重建、轮盘、SER 和累积。每档两轮反序，每轮预热 60 帧、测 120 帧。阶段另取每轮 8 帧的嵌套时间戳。所有 PNG 逐字节一致，光线预算和遮挡处理不变。

| 方案 | GPU 平均 / P95 ms | `nee_reduce` 阶段均值 ms |
| --- | ---: | ---: |
| 第一组原样 | 4.191 / 4.612 | 0.102 |
| 组内直方图，按地址查前缀 | 4.191 / 4.619 | 0.112 |
| 组内直方图，按编码散写 | 4.283 / 4.707 | 0.196 |
| 第二组原样 | 4.192 / 4.619 | 0.114 |
| 波内交换，同波不走共享内存 | 4.190 / 4.612 | 0.112 |
| 相同编码在波内聚合，再查前缀 | 4.190 / 4.614 | 0.100 |

波内聚合在阶段计时中省约 0.014 ms，整帧均值只差约 0.002 ms。第一组的散写慢 0.092 ms，其他差额不支持改变生产路径。未单采硬件 LDS 争用或波内排序回退率。原始资料位于 `artifact/rear-gi/falcor/nee-count-sort` 和 `nee-wave-sort`。未测 Vulkan 或峰值显存。

再单独聚合阶段中用于全局灯票统计的原子操作。第一档只用 wave 计数汇总总票，第二档也按同一灯号汇总组内桶票。参考 Andy Adinets（NVIDIA，2014）的波内原子合并和 Microsoft `WaveMatch`。同时独立测两个阴影查询变体，验证原样代码已经自行返回真实遮挡时，移除 DXR 首命中终止标志能否改善跨候选调度。另一个变体同时限定三角形候选。两档仍保留所有端点判据及原区间。 [Adinets，2014](https://developer.nvidia.com/blog/cuda-pro-tip-optimized-filtering-with-warp-aggregated-atomics/) · [Microsoft Shader Model 6.5](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_ShaderModel6_5.html) · [DXR 光线标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags)

同一粗玻璃工况每档仍是两轮反序、每轮 60 帧预热和 120 帧计时。原版平均 / P95 为 **4.188 / 4.422 ms**，聚合总票 **4.195 / 4.609 ms**，聚合总票和同灯票 **4.191 / 4.617 ms**，去首命中标志 **4.193 / 4.611 ms**，去标志并限定三角形 **4.208 / 4.615 ms**。三种灯票档的 `nee_reduce` 均在 0.101–0.102 ms，所有同配置 PNG 逐字节相同。原始计时见 `artifact/rear-gi/falcor/feedback-votes-shadow-flags`，以上变体均未进入生产。

## 相机介质回查的保守包围盒

Tileink 原始路径在首交沿视线反向验证初始介质。Bistro #220 曾无条件略过这个步骤，因为不能覆盖相机处于介质内部而撤下。此次用已有的刚性网格包围盒和纯平移证明建立世界空间外包围盒，仅当反向射线确定离开该包围盒或错过它时才直接返回空介质。相交或数值条件不确定时仍执行原 RayQuery。另一种变体补上逐轴区间相交，按 Thiago Ize（2013）的 BVH 舍入分析为端点保守留量。此处只在已经证明为一个刚性介质、无贴图的原始路径中验证。对照 Falcor 9.0 的相机路径与后续介质处理，沿用 Tileink 的初始介质规则及所有透射交点。 [Falcor `GeneratePaths`](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/GeneratePaths.cs.slang#L157) · [Ize，2013，Robust BVH Ray Traversal](https://jcgt.org/published/0002/02/02/paper.pdf) · [PBRT 4e，Basic Shape Interface](https://pbr-book.org/4ed/Shapes/Basic_Shape_Interface)

仍以 `e54c8ccc1` 加保留项为基线。同一 RTX 4090、Agility 620、自动 DXC 1.8.2502.8，1080p、1 SPP、6 跳和五候选，MIS 开，关闭重建、轮盘、SER 与累积。各档两轮反序，60 帧预热、120 帧计时。首次矢量短路表达式被 HLSL 2021 拒绝，改用逐分量逻辑函数后重跑。相同机位的 PNG 逐字节相同。没有增加完整路径或阴影线。相机反向回查只在保守判空时省掉，本轮未采集省下的实际次数。

| DX12 工况 | 原版平均 / P95 ms | 只检查离开方向平均 / P95 ms | 检查逐轴区间平均 / P95 ms |
| --- | ---: | ---: | ---: |
| 粗玻璃 | 4.192 / 4.619 | 4.199 / 4.637 | 4.260 / 4.494 |
| 3 ULP 挡片 | 4.204 / 4.631 | 4.202 / 4.627 | 4.271 / 4.685 |
| 玻璃在画外 | 4.002 / 4.254 | 3.977 / 4.233 | 3.972 / 4.231 |

玻璃画外节省约 0.026–0.031 ms，主要粗玻璃机位没有均值收益，逐轴区间还增加约 0.068 ms。两种证明未接入生产。产物在 `artifact/rear-gi/falcor/camera-medium-bounds`，未测 Vulkan 或峰值显存。

## 单介质的派发常量

沿 Falcor 9.0 的介质状态和介电着色入口核对临界角、出入边界和折射率使用。Tileink 现有单介质变体只保留一个实例及折射率槽，但每条路径仍写这两个字段。既有粗玻璃角度表已经要求当前场景只绑定一个无色散实体介质，且其折射率来自固定材质行。本轮复用同一资格判定，用附在角度表后的派发参数替代其中一个或两个每路径字段。保留绕序深度、相机介质回查、真实进出事件及自交判据。没有从这个条件推断网格只有单层壳。Pharr、Jakob 与 Humphreys（2023）的电介质章节用于核对所保留的相对折射率，Louis Bavoil（NVIDIA，2025）用于界定跨求交活跃状态和派发参数读取的取舍。 [Falcor 9.0 PathTracer](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L846) · [PBRT 4e，Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) · [Bavoil，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

同基线和设备、原生 1080p、1 SPP、6 跳、五候选、MIS，关闭重建、轮盘、SER 与累积。粗玻璃各两轮反序，3 ULP 挡片各一轮，分别预热 60 帧及计时 120 帧。所有模式没有增减阴影线、相机查询或完整路径。

| DX12 工况 | 原版平均 / P95 ms | 固定折射率平均 / P95 ms | 同时固定实例 ID 平均 / P95 ms |
| --- | ---: | ---: | ---: |
| 粗玻璃 | 4.194 / 4.612 | 4.205 / 4.625 | 4.195 / 4.606 |
| 3 ULP 挡片 | 4.191 / 4.380 | 未测 | 4.207 / 4.634 |

同工况的 PNG 逐字节一致，保留同帧的默认版本。派发量省下的逐路径状态在这组编译中未取得均值收益。资料位于 `artifact/rear-gi/falcor/fixed-raw-medium`。未测峰值显存、硬件寄存器计数或 Vulkan。

## 把阴影候选交给 DXR AnyHit

复核 NVIDIA GameWorks Falcor 9.0 的五候选路径。获胜样本在 `LightTileRISHelper.slang` 用偏移后的接收点重算方向。网格灯端在 `Lights.slang` 的 `loadEmissiveLightSample` 沿灯面法线偏移，当前 `kRayEpsilon` 为零。`RaytracingInline` 为可见性查询设置首命中终止，普通不透明三角形由遍历直接接受。Tileink 保持原区间，由 `ti_self` 识别出发图元、灯面和边界接触。3 ULP 薄挡片说明直接复制端点偏移会改变遮挡。两边都使用内联查询。 [Falcor 9.0 LightTileRISHelper](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L105) · [网格灯端点](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/Lights.slang#L228) · [内联可见性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L331)

在 Tileink 隔离构建中独立测试另一种调度。只替换原样 DX12 单次 RayGen 中的二值阴影查询，用 `TraceRay` 的 AnyHit 执行原区间和图元判定，跳过 ClosestHit。命中真实遮挡即终止，其余候选忽略。使用 36 字节 payload，保留同一 TLAS、射线、随机序列、选灯权重和完整路径预算。Microsoft《DXR Functional Spec》1.52 用于核对 AnyHit 的接受与忽略语义。Juha Sjoholm（NVIDIA，2022）的 RTX 指南用于核对非不透明候选和阴影线标志。这个试验验证把端点处理移出内联循环的整体代价。 [DXR AnyHit](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#any-hit-shaders) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/#non-opaque-geometries)

基线为 `e54c8ccc1` 加报告所列的保留项。RTX 4090 / 621.47，DX12 Agility 620，自动 DXC 1.8.2502.8，1080p、1 SPP、6 跳、五候选、MIS 开，关闭重建、累积、轮盘和 SER。每轮预热 60 帧，计时 120 帧。粗玻璃各跑两轮且顺序反转，其余每档一轮。

| 工况 | 内联平均 / P95 ms | AnyHit 平均 / P95 ms |
| --- | ---: | ---: |
| 粗玻璃 0.20 | 4.191 / 4.624 | 7.944 / 8.344 |
| 3 ULP 挡片 | 4.196 / 4.623 | 10.186 / 10.545 |
| 玻璃在画外 | 4.001 / 4.234 | 8.495 / 8.857 |

三组同工况 PNG 的 SHA-256 全部一致，阴影查询总预算相同，AnyHit 的实际调用次数与活跃状态没有单独计数。该调度更慢，未接入生产。未测 Vulkan 或峰值显存。这一轮沿用前面的 Falcor 独立实测作为跨引擎对照，未重新编译 Falcor。脚本、时序和原图保存在本机可视化目录的 `falcor-native-shadow`。

## 展开阴影查询的前几次候选

Falcor 9.0 的 `traceSceneVisibilityRayImpl` 和 Tileink 可见性函数都用 `Proceed` 循环。前面的候选捕获记录了出循环前每条射线收到的候选数。在粗玻璃的 669,779 条阴影线中，384,345 条没有候选，271,009 条只有一个，14,425 条有两个。贴灯 3 ULP 挡片有 2,097 条查询需要处理第三个候选。因此独立测试把前一次或前两次从循环展开，并对较长查询保留原循环。两种版本沿用原射线及每个候选的原判据，完整路径和阴影预算相同。Aila 与 Laine（2009）的 GPU 遍历研究用于区分工作分布和总查询数，Microsoft HLSL 的循环属性与 DXR 1.52 的 `Proceed` 语义用于核对展开不截断遍历。此前展开五次灯候选生成的试验针对的是另一段计算。 [Falcor 9.0 内联查询](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L256) · [Aila 与 Laine](https://research.nvidia.com/publication/2009-08_understanding-efficiency-ray-traversal-gpus) · [HLSL 循环属性](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-for) · [DXR 1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-proceed)

基线 `e54c8ccc1` 加报告保留项，RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8、1080p、1 SPP、6 跳、五候选及 MIS，重建、累积、轮盘和 SER 关。各轮预热 60、计时 120 帧。粗玻璃每档两轮反序，其他场景各一轮。

| 工况 | 原版平均 / P95 ms | 展开一个 | 展开两个 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.191 / 4.606 | 4.192 / 4.610 | 4.191 / 4.605 |
| 3 ULP 挡片 | 4.201 / 4.634 | 4.193 / 4.417 | 4.200 / 4.630 |
| 玻璃在画外 | 3.994 / 4.247 | 4.004 / 4.234 | 3.995 / 4.216 |

同工况全部 PNG 的 SHA-256 一致。粗玻璃没有可重复的帧时收益，两个候选均未保留。单轮挡片 P95 波动不作为优化依据。未测 Vulkan 或显存。脚本、时序和 PNG 在本机可视化目录的 `shadow-candidate-peel`。

## Falcor 粗玻璃的阴影射线出发方向

在 Falcor 9.0 的隔离构建反向加入 Tileink 端点处理中的两项检查。通过 LightCollection 把获胜灯样本换回几何实例和图元编号，仍使用 Falcor 原来的灯样本、阴影区间和着色。强制报告非不透明候选并直接将首个候选视为遮挡、单独比较候选距离、单独排除灯面图元，这三档在粗玻璃上的 PNG 都与 Falcor 原版一致。单独排除出发图元和同时排除两端图元的 PNG 也彼此一致，但均比原版亮。报告记录的是隔离诊断，邻接几何的完整折边判定仍由 Tileink 本身保有。 [Falcor LightCollection](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Lights/LightCollection.slang#L102) · [Falcor 内联可见性](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L256)

Falcor 的五候选 `LightTileRISHelper` 先用默认的 `sd.computeRayOrigin()` 取视线一侧的起点。对连接方向在另一半球的粗糙透射事件，阴影线可以先穿回出发三角形而被算作遮挡。独立对照参照 Falcor 非 LightTileRIS 的 `PathVertex.getRayOrigin`，先按已选灯端与几何法线点乘选择起点一侧，再求光线方向和距离，沿用 Falcor 原硬件遮挡。Dirk Gerrit van Antwerpen（NVIDIA，2023）描述了反射和透射各自应选的出发点，并说明端点偏移仍可能越过邻近几何。粗玻璃原版显示域 RGB 均值为 26.8080，仅排除出发图元后为 30.0622，按方向偏移后为 30.0628。后两者之间的 RGB MAE 为 0.00059（8 bit 量化）。用 PNG 与三帧 PixelStats 核对时，阴影和续追计数相同。这些结果支持视线侧偏移造成了本场景的自遮挡。 [Falcor LightTileRISHelper](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L105) · [Falcor PathVertex](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracerUtils.slang#L78) · [NVIDIA 连接光线出发点](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays)

对贴灯 3 ULP 挡片，单独修正接收端偏移后，灯端的原偏移仍越过挡片。该场景的显示域 RGB 均值为 24.64，两端均使用未偏移位置并验证精确图元的诊断档为 5.27。原版均值 20.64 同时含有出发侧与灯端的差异，不能当成贴灯遮挡基准。只排除图元和改用未偏移区间是作用不同的试验。未在 Falcor 中移植 Tileink 的共享边、折边和介质策略。资料、运行脚本及对照图保留在本机可视化目录的 `falcor-filter-reverse`。生产 Tileink 仍使用现有的原区间及真实挡片验证。

用相同机位、RTX 4090 / 621.47、原生 1080p、1 SPP、6 跳、五候选和 MIS 复测，关闭 SER、轮盘、重建和累积。Falcor 9.0 用附带的 Agility 717 与 Slang。Tileink 为 `e54c8ccc1` 加本报告保留项，加载 Agility 620、自动 DXC 1.8.2502.8。按 Tileink、Falcor 原版、Falcor 修正、Falcor 修正、Falcor 原版、Tileink 顺序，各预热 60 帧，取 120 个 GPU 帧。三种配置各自两张 PNG 的 SHA-256 一致。

| 粗玻璃 0.20 | GPU 平均 ms | GPU P95 ms | Falcor 阴影 / 续追，每像素 |
| --- | ---: | ---: | ---: |
| Falcor 原版 | 3.675 | 3.927 | 4.966 / 5.356 |
| Falcor 按出射侧偏移 | 3.777 | 4.187 | 4.966 / 5.356 |
| Tileink 原区间 | 4.194 | 4.622 | |

按出射侧修正后，Falcor GPU 时间多 0.102 ms，与 Tileink 的均值差从 0.519 ms 缩到 0.417 ms。两边仍有灯端、采样序列、着色和编译器差异。同一 Falcor 初轮反序试验，加入端点 ID 与距离判断为 3.776 / 4.158 ms，原版为 3.676 / 3.886 ms。该差额包含可见性变化，无法用作纯软件候选处理的耗时。只修正方向后再排除出发图元，试验 PNG 与仅修方向逐字节相同。未测 Vulkan 或显存。本轮未修改 Tileink 生产着色器，Falcor 插件和辅助着色器已按原哈希恢复。

## 压缩阴影端点编号与共享查询对象

Falcor 9.0 的 `HitInfo` 由宿主按几何数量确定实例、图元和命中类型的位宽。Louis Bavoil（NVIDIA，2025）分析了缩短跨求交活跃状态的收益。本轮独立测试保留 Tileink 的完整浮点数据，只把两个阴影端点编号打包。第一档用一个 32 位值保存两个端点，每端点含 8 位实例、8 位图元。第二档每端点用一个 32 位值，字段各 16 位。回放先验证三个场景的 ID 范围，保留每档的无效实例值，候选通过实例筛选后解包并应用原规则。这项试验仅用于隔离当前场景的状态代价，未引入生产位宽选择。 [Falcor 9.0 HitInfo](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/HitInfo.slang#L46) · [Bavoil，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

另测试一条路径的阴影与续追共用同一个 DXR RayQuery 对象。两种光线依然调用各自的遍历逻辑，传入原有的遮挡、最近命中及图元标志。接受阴影挡物后显式结束查询，再用于下一段。另编译一档各用独立对象的动态标志对照，以区分对象本身和调用点改写的影响。Microsoft DXR 1.52 用于核对初始化、查询结束和图元身份的语义。生成的 DXIL 中，独立对象档有 5 个 `allocateRayQuery` 调用点，共享档有 4 个，两档均有 5 个 `TraceRayInline` 调用点。这是中间代码计数，实际硬件寄存器和局部存储开销本轮未采。 [DXR TraceRayInline](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-tracerayinline) · [DXR Abort](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-abort)

Tileink 基线 `e54c8ccc1` 加报告保留项。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8、1920×1080、1 SPP、6 跳、五候选、MIS，重建、累积、轮盘和 SER 关。主场景每档两轮反序，3 ULP 挡片及玻璃画外每档各一轮。每轮预热 60 帧并计时 120 帧。首轮端点试验脚本未切到候选档，数据作废。共享对象初次编译引用了已经取消定义的查询宏，以同条件重新声明标志后通过。为复核实际编译分支，把有效版本重新写入独立的着色器缓存并检查 DXIL。

| 工况 | 原版均值 / P95 ms | 两端共一个编号 | 每端一个编号 | 动态标志，独立对象 | 动态标志，共享对象 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.200 / 4.615 | 4.192 / 4.616 | 4.189 / 4.611 | 4.205 / 4.625 | 4.199 / 4.431 |
| 3 ULP 挡片 | 4.200 / 4.631 | 4.195 / 4.616 | 4.188 / 4.359 | 4.213 / 4.634 | 4.203 / 4.385 |
| 玻璃在画外 | 3.991 / 3.986 | 4.000 / 4.466 | 3.992 / 4.243 | 4.007 / 4.263 | 3.995 / 3.988 |

同一工况所有 PNG 的 SHA-256 一致，完整路径与阴影预算相同。编号压缩在粗玻璃仅少 0.008–0.011 ms，画外没有同步收益。共享查询对象减少一个 DXIL 分配点后，GPU 均值仍接近原版。P95 会随各轮的长帧分布波动。本轮所有候选留在隔离试验，未测 Vulkan 或显存。脚本、时序、PNG 和 DXIL 位于本机可视化目录的 `tileink-rayquery-reuse`。

## 静态加速结构的构建标志与小 BLAS 分配

Falcor 9.0 在静态 BLAS 上允许压缩，默认没有遍历偏好标志。静态 TLAS 也没有构建标志。Tileink DX12 的标准 TLAS 使用 `PREFER_FAST_TRACE | ALLOW_UPDATE`，静态 BLAS 使用 `PREFER_FAST_TRACE | ALLOW_COMPACTION`。Microsoft DXR 1.52 说明允许更新可能增加内存或遍历成本。Juha Sjoholm（NVIDIA，2022）讨论静态和动态场景的构建偏好。此前 Bistro #283／286 改过遍历偏好，同时保留 `ALLOW_UPDATE`。较早的粗玻璃 BLAS 分组还改变了物理几何组织。本轮独立改变 Tileink 标志，保持原 BLAS 分组、实例顺序、原始几何和可见性。关闭 TLAS 更新支持的变体只走重建，预分配和实际构建用同一标志。 [Falcor BLAS 构建](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L3055) · [Falcor TLAS 构建](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L3754) · [DXR 构建标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#acceleration-structure-build-flags) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Bistro 历史](bistro-rtxpt.md)

另将符合条件的静态小 BLAS 以 256 字节对齐放在共享的 64 KiB DX12 缓冲，仍分别构建和寻址。静态变体排除动画、OMM 和复合 BLAS，元数据、构建及压缩地址都包含子分配偏移。Falcor 以成组结果缓冲和偏移管理这些地址。Oli Wright（NVIDIA，2021）解释内存页布局和 TLB 的取舍。Peter Morley 与 Jarvis McGee（NVIDIA，2021）区分 BLAS 压缩和缓冲子分配。本轮 Tileink 自行分配，仅试初始小 BLAS 布局，沿用已有压缩流程。另一档用现有的精确容量思路省掉零遮罩的 TLAS 预留槽，保留所有有效实例。 [Falcor BLAS 缓冲分组](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L3111) · [Wright，Managing Memory for Acceleration Structures in DirectX Raytracing](https://developer.nvidia.com/blog/?p=22913) · [Morley 与 McGee，Reducing Acceleration Structure Memory with NVIDIA RTXMU](https://developer.nvidia.com/blog/?p=34563)

Tileink `e54c8ccc1` 加报告保留项。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8、1920×1080、1 SPP、6 跳、五候选、MIS，关闭重建、轮盘、SER 和累积。各轮预热 60、计时 120 帧。主场景每档两轮反序，3 ULP 挡片和玻璃画外各一轮。初次子分配编译因 Rust 对 `unsafe` 块作为加法左值需要括号而失败，修正后复测。下面保留各自同组基线，和前面 Falcor 的配对时序分开使用。

| 构建标志的隔离对照 | 原版平均 / P95 ms | TLAS 关闭更新 | TLAS 取 Falcor 标志 | TLAS 与静态 BLAS 取 Falcor 标志 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.347 / 4.820 | 4.379 / 4.836 | 4.437 / 4.844 | 4.342 / 4.702 |
| 3 ULP 挡片 | 4.412 / 4.874 | 4.350 / 4.698 | 4.332 / 4.700 | 4.309 / 4.666 |
| 玻璃在画外 | 4.130 / 4.616 | 4.151 / 4.661 | 4.159 / 4.528 | 4.183 / 4.643 |

| 布局的隔离对照 | 原版平均 / P95 ms | 池化小 BLAS | 精确 TLAS 槽位 | 两项合用 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.356 / 4.764 | 4.352 / 4.718 | 4.404 / 4.868 | 4.361 / 4.766 |
| 3 ULP 挡片 | 4.453 / 4.899 | 4.415 / 4.826 | 4.380 / 4.826 | 4.395 / 4.846 |
| 玻璃在画外 | 4.221 / 4.784 | 4.137 / 4.663 | 4.106 / 4.529 | 4.197 / 4.691 |

两组中各工况 PNG 的 SHA-256 相同，阴影和完整路径预算相同。粗玻璃的 TLAS 关闭更新后，预分配结果 7,296 → 6,272 B。取 Falcor 标志后为 4,224 B。把槽位从 16 减到 11 后，Tileink 原标志下的 TLAS 结果分配为 4,480 B。11 个独立小 BLAS 占 11 个缓冲，按 64 KiB 对齐计算为 704 KiB，试验共享缓冲为 64 KiB，BLAS 逻辑大小保持 42,240 B。这个数字只统计这组底层结构的分配，未测整进程显存、驻留页或 TLB 计数。帧时对主场景无稳定收益，候选均留在隔离回放。未测 Vulkan 或 BISTRO 的大规模静态网格。原始记录和脚本在本机可视化目录的 `tileink-acceleration-flags` 与 `tileink-blas-pages`。

## 封闭接收面提前排除直射光候选

Falcor 9.0 的 `LightTileRISHelper` 用接收点和 BSDF 波瓣支持的半球筛选候选。最终入选的灯对当前点贡献为正时，`PathTracer` 查询可见性。该路径仍会抽取候选，并没有针对封闭接收面的整组排除。Tileink 使用已有的二值直射可见性语义。在这一语义下，穿过电介质的散射由 BSDF 续追估计。Cyrus 与 Beck（1978）用凸体半空间约束判定线段内点。这里独立使用这个几何原则，并依照 Dirk Gerrit van Antwerpen（NVIDIA，2023）关于端点误差的分析，在出发面边缘和灯端之间保留净空。Pharr、Jakob 与 Humphreys（2023）《PBRT 4e》的电介质模型用于核对散射分工。Juha Sjoholm（NVIDIA，2022）的 RTX 指南用于区分取消查询与缩短查询。 [Falcor LightTileRIS](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L57) · [Falcor PathTracer](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L1057) · [Cyrus 与 Beck，Generalized two- and three-dimensional clipping](https://www.sciencedirect.com/science/article/pii/0097849378900213) · [van Antwerpen，Solving Self-Intersection Artifacts in DirectX Raytracing](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/#connection_rays) · [PBRT 4e，Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)

先前按每根阴影线做软件求交，省掉部分硬件查询，整帧没有稳定收益。复用粗玻璃四帧的 669,779 条阴影线记录，靠相机的整块大面发出 106,405 条，全部被挡。对侧大面发出 99,989 条，全部可见。网格和实际采样的灯位置给出了更直接的判据。对满足条件的起点，线段离开起点后进入盒体的严格内部，灯的整个范围位于对侧面的外部，因此该连线一定再次穿过盒体。边缘和灯端留有数值裕量。继续追迹、MIS 和反馈使用同样的着色路径和随机地址。

隔离回放使用 `e54c8ccc1` 加前文保留项。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8，1920×1080、1 SPP、6 跳、五候选、MIS，关闭重建、轮盘、SER 和累积。每轮预热 60、记录 120 帧，主场景每档两轮反序。晚排除保留候选选取，提前排除同时省去候选生成和最终可见性查询。时间是整个 GPU 帧，三组各自的 PNG SHA-256 完全一致。106,405 是原录制中被定位到该面的阴影线数，未将它计作省掉的整条光路径或重复加到计时结果。

| 1080p GPU 平均 / P95，ms | 原版 | 提前排除 | 晚排除 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.318 / 4.673 | 4.108 / 4.473 | 4.280 / 4.630 |
| 3 ULP 贴灯挡片 | 4.323 / 4.680 | 4.121 / 4.471 | 4.242 / 4.491 |
| 玻璃在画外 | 4.104 / 4.524 | 4.088 / 4.403 | 4.117 / 4.510 |

原始回放、逐帧数据、PNG 与离线判据脚本保存在本机可视化目录的 `tileink-sealed-receivers`。隔离回放在编译期写入由场景输入推导的面范围，用于先测量跳过候选的收益上限。

正式版从网格的原始图元顺序验证六个封闭矩形面，允许角点因 UV 分裂而重复。每面必须由共享对角线的两个三角形完整覆盖。场景准备时再用灯光目录的实际 TLAS 槽位构造灯范围，并计算当前变换下的安全区。DX12 的原始 RayGen 路径只在无裁剪覆盖、无遮挡排除、无环境灯、无解析灯、关闭薄片直射、只有平移且可确认单封闭介质时选择这个变体。曲面、开口、灯在盒内、存在形变或可换 LOD 的情况沿用原路径。测试覆盖开口、重叠面、灯在盒内、灯距出口过近及过窄的安全区。自动计算复测中三个场景前后 PNG 均逐字节一致。

| 自动判定的 1080p GPU 平均 / P95，ms | 原版 | 自动判定 |
| --- | ---: | ---: |
| 粗玻璃 0.20，240 帧 | 4.402 / 4.809 | 4.130 / 4.507 |
| 3 ULP 贴灯挡片，120 帧 | 4.351 / 4.699 | 4.146 / 4.530 |
| 玻璃在画外，120 帧 | 4.148 / 4.518 | 4.168 / 4.531 |

自动判定版再与同一粗玻璃机位的 Falcor 配对。每档预热 60 帧并测两轮，每轮 120 帧。按 Tileink、Falcor 原版、Falcor 出射侧偏移修正、修正、原版、Tileink 执行。原版和修正版都使用配平后的五候选和相同的反弹预算。Falcor 修正版两轮均值分别为 3.799 和 4.119 ms，测量波动大于两种渲染器合计均值之差。另两档两轮的均值差均小于 0.025 ms。各档各自两张 PNG 的 SHA-256 一致。量测保存在 `tileink-sealed-receivers/falcor-paired`。原 Falcor 和按出射侧偏移的 Falcor 在可见性的差异见前文，两个配置的结果都不能用同一张图替代。

| 同组完整 GPU 帧，240 帧 | 平均 ms | P95 ms |
| --- | ---: | ---: |
| Tileink 自动判定 | 4.078 | 4.363 |
| Falcor 原版 | 3.721 | 4.001 |
| Falcor 按出射侧偏移 | 3.959 | 4.735 |

DX12 单线程 Release 重跑 `vitrine_clear`、`vitrine_frosted`、`double_shell`、`rough_mesh_light_grazing`、`near_mesh_light_occlusion` 和 `textured_mesh_light`。Vulkan 复测 `vitrine_frosted` 与 `double_shell`。两端都用相同的原始 1 / 4 SPP 路径，关闭 RR 与薄片直射。16 张 1080p PNG 与各自前次对照逐字节相同，目检玻璃后的球、灯边及挡片场景，沿用已有 Cycles 8192 SPP 降噪参考。两项几何判定单测、`cargo fmt --check` 和 DX12 Release Clippy 通过，Clippy 有 22 项既有警告。保留自动判定，Vulkan 只跑回归图。未测游戏帧率与峰值显存。

## 用发光范围排除无贡献的末次射线

关闭上一节的封闭接收面捷径，单独查两套渲染器原有的帧时差。最新的 DX12 记录中，Tileink 的 `sampling_step` 约 3.962 ms，`nee_neighborhood` 和 `nee_reduce` 合计约 0.161 ms。Falcor 原遮挡的 `tracePass` 两轮均值为 3.437 和 3.415 ms，另有约 0.102 ms 的硬件首交和约 0.006 ms 的灯样本准备。修正出射侧后的 `tracePass` 为 3.506 和 3.782 ms。这些阶段时间来自各自的标记，Tileink `sampling_step` 包含首交，两个积分器均有并行等待和编译差异。以当前同配置数据看，原差距主要仍落在光路着色内。

Falcor 9.0 在达到散射预算后仍保持最后一次命中的自发光。Pharr、Jakob 与 Humphreys（2023）的《PBRT 4e》也在判断最大深度前累加发光。先前将末段移出循环的试验仍发射末次射线。本轮独立验证能否在无天空、无解析面灯、无散射的隔离场景，对必然错过全部发光图元的末次射线省掉遍历。从场景网格导出全部发光几何的保守包围盒，留出浮点裕量。第一档按每一轴排除朝远处走的射线，第二档另检查正向射线是否有公共相交区间，参考 Thiago Ize（2013）关于 BVH 区间舍入的分析。允许碰到包围盒的末段保留原求交、遮挡、MIS 和发光反馈。另有无条件跳过末段的诊断，用于给优化上限提供参考，它会删掉真实光路。
[Falcor 9.0 的命中处理](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L913) · [PBRT 4e，A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Ize，Robust BVH Ray Traversal](https://jcgt.org/published/0002/02/02/)

Tileink `e54c8ccc1` 加前文保留项，封闭接收面捷径关闭。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC、1080p、1 SPP、6 跳、五候选和 MIS，SER、RR、轮盘和累积关闭。每轮预热 60、记录 120 GPU 帧，主机位每档两轮反序，其余每档一轮。未加阴影线，也未改反弹预算。以下各工况的前三档 PNG 逐字节相同。无条件跳过末段的主场景结果为 4.128 / 4.402 ms，其 PNG 有变化。

| DX12 工况，GPU 平均 / P95 ms | 原样 | 只检查朝向 | 正向区间 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.349 / 4.690 | 4.369 / 4.706 | 4.303 / 4.653 |
| 3 ULP 贴灯挡片 | 4.385 / 4.697 | 4.341 / 4.693 | 4.241 / 4.518 |
| 玻璃在画外 | 4.054 / 4.361 | 4.079 / 4.379 | 4.037 / 4.325 |
| 粗玻璃 0.45 | 4.557 / 4.774 | 4.594 / 4.925 | 4.532 / 4.765 |

主机位正向区间收益为 0.046 ms。贴灯挡片额外收益只有单轮证据。试验使用按场景推导的离线包围盒，未验证运行时发光范围维护成本或每帧实际减少的射线数，生产版保留原末段。未测 Vulkan、显存及游戏场景。原始数据位于本机可视化目录的 `tileink-terminal-emitter-bounds`。

## 按发光图元直接读取局部提议概率

Falcor 9.0 的 LightTileRIS 用预生成灯样本保存提议概率，再在当前接收点做 RIS。Tileink 的 NEE-AT 还有上一帧的屏幕块提议。求合并 PDF 时必须查上一个块中的概率，包括从全局提议抽中的灯和 BSDF 续追命中的灯。旧实现按有序灯号查四层位置，再用重复次数及合并组宽计算 PDF。此前 Bistro #148／#378 只复用来自局部表的胜者项。本轮为小灯表独立索引所有灯的概率，从任一提议进入都能读同一个 PDF。Talbot、Cline 与 Egbert（2005）的 RIS 给出提议概率和权重的关系，Nikolay Sakharnykh（NVIDIA，2015）的 GPU 直方图文章用于核对共享计数的取舍。沿用 Tileink 的有序灯表、128 次票、原选样地址和原归一化。 [Falcor 9.0 LightTileRIS](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang) · [Importance Resampling for Global Illumination](https://diglib.eg.org/items/7b8d7c38-ee96-4415-acdd-3dd164fa8fad) · [Fast Histograms Using Shared Atomics](https://developer.nvidia.com/blog/gpu-pro-tip-fast-histograms-using-shared-atomics-maxwell/) · [Bistro 历史](bistro-rtxpt.md#378379局部候选带回概率与累计复核)

最多 128 个灯条目时，有序灯号及其频数合计占 16 位。每字的上半剩余 16 位按实际发光图元下标保存局部概率。合并组宽是 2 的整数幂，`重复次数 / (128 × 组宽)` 可用 1/16384 的单位精确保存。查表包括概率为零的条目和同组里与首图元不同的成员。原来的 128 个采样槽位和缓冲大小均保持。测试两种生成方式。第一种在现有排序时用共享直方图统计每个灯号的频数。第二种从有序列表按区间首项计算频数。大灯表保持原有的有序搜索和生产布局。

基线为 `e54c8ccc1` 加此前保留项，关封闭接收面捷径。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC、原生 1080p、1 SPP、6 跳、五候选和 MIS，关闭 SER、RR、轮盘和累积。每轮预热 60 并取 120 个 GPU 帧，粗玻璃 0.20 各档两轮反序，另外三个场景各一轮。各工况所有档 PNG 逐字节一致。方案不增加可见性查询、阴影线、完整路径或光源缓冲分配。

| 工况，GPU 平均 / P95 ms | 原版 | 共享直方图 | 区间首项 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.326 / 4.667 | 4.257 / 4.619 | 4.276 / 4.623 |
| 3 ULP 贴灯挡片 | 4.274 / 4.545 | 4.216 / 4.488 | 4.277 / 4.625 |
| 玻璃在画外 | 4.084 / 4.374 | 3.985 / 4.294 | 4.054 / 4.303 |
| 粗玻璃 0.45 | 4.523 / 4.756 | 4.460 / 4.717 | 4.547 / 4.868 |

隔离测量保存在本机可视化目录的 `tileink-tile-inverse-mass`。区间首项版本仅作对照。

正式版让 GPU 在小灯表生成原有排序和频数，再写入精确的反向索引。灯表重映射后重建索引。写入内核按容量选择，超过 128 个条目时不分配共享直方图。旧光路通过相同 PDF 的比较继续处理全局、局部、空间三个提议，既有灯库不增加存储。下表关闭封闭接收面捷径，按原样、索引、索引、原样顺序运行主场景，其余场景各一轮。首次 A/B 辅助开关在共用布局头未定义时导致 DXC 编译失败；改为预处理条件后重跑。生产着色器与快照独立通过编译，表内仅用改正后的结果。

| 正式版，GPU 平均 / P95 ms | 旧有序查找 | 小灯表索引 |
| --- | ---: | ---: |
| DX12 粗玻璃 0.20 | 4.386 / 4.807 | 4.284 / 4.627 |
| DX12 3 ULP 贴灯挡片 | 4.291 / 4.646 | 4.317 / 4.656 |
| DX12 玻璃在画外 | 4.089 / 4.471 | 4.063 / 4.438 |
| Vulkan 粗玻璃 0.20 | 5.424 / 5.834 | 5.333 / 5.659 |

各工况的 PNG 与其原版逐字节一致。DX12 单线程 Release 复测清玻璃、毛玻璃、双壳、掠射网格灯、贴近遮挡网格灯及带贴图的发光体，Vulkan 复测毛玻璃与双壳。16 张 1080p 原始 1 / 4 SPP 图保持逐字节相同，并沿用现有 Cycles 8192 SPP 降噪参考。两个后端的八项灯光反馈测试通过。`cargo fmt --check`、Release Clippy 与 diff 检查通过，Clippy 为 22 条既有警告。贴灯挡片的正式 DX12 单轮出现 0.026 ms 均值回退，隔离轮相反，未据单轮判断稳定回退。未测整进程峰值显存和游戏帧率。确认资料保存在 `tileink-tile-inverse-mass/confirmed` 与 `production`。

同一机位再与 Falcor 的原遮挡、出射侧修正交错复测，均关闭封闭接收面捷径。每档 240 帧，配置继续保持原生 1080p、1 SPP、6 跳、五候选与 MIS，重建、累积、轮盘和 SER 关。Falcor 修正版本的两轮均值分别为 4.028 与 3.807 ms，跨引擎差额按本组均值单列。Tileink 逐档两张 PNG 的 SHA-256 全相同。配对后的 `sampling_step` 独立标记平均约 4.101 → 3.953 ms，标记用的是 8 帧样本，整帧结论取各档 240 帧。原始资料位于 `tileink-tile-inverse-mass/falcor-paired`。

| 同组 DX12 GPU 帧 | 平均 ms | P95 ms |
| --- | ---: | ---: |
| Tileink，旧有序查找 | 4.281 | 4.619 |
| Tileink，小灯表索引 | 4.221 | 4.604 |
| Falcor，原遮挡 | 3.776 | 4.176 |
| Falcor，修正出射侧 | 3.918 | 4.360 |

当前改动在这组对照中减少约 0.061 ms，与修正后的 Falcor 仍相差约 0.303 ms。大灯表继续使用有序查找。保留小灯表的索引版。

灯表编辑回归再覆盖从 129 个条目切到 5 个条目。沿用同一重映射流程检查原有票、天空键和新索引的总概率，DX12 与 Vulkan 单线程 Release 均通过。

## 法线与位置从共享几何缓冲读取

Falcor 9.0 的 `Scene::getIndices` 从共享索引缓冲按网格偏移取值，再加顶点偏移，`getVertex` 从共享顶点缓冲读取。Tileink 采取逐网格、逐流的 SRV，并对异质命中的索引使用 `NonUniformResourceIndex`。本用例的几何分配已经共享一张 64 KiB GPU 页，所以将位置与索引集中分配本身无法解释两边差距。本轮独立验证的是着色阶段使用一个描述符时的收益。Microsoft 的 HLSL 资源绑定规范说明动态且非一致描述符索引的语义。Juha Sjoholm（NVIDIA，2022）的 RTX 最佳实践用于区分几何、着色与加速结构。此前 Bistro #390–392 改过顶点展开和步长，此处另测试对已经合池的几何改用固定描述符。 [Falcor 9.0，Scene.slang](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.slang#L275) · [Microsoft，Resource Binding in HLSL](https://learn.microsoft.com/en-us/windows/win32/direct3d12/resource-binding-in-hlsl) · [NVIDIA RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Bistro #390–392](bistro-rtxpt.md#390392连续三角形属性与顶点步长分开验证)

第一组把原始顶点和索引按原始字节复制到现有 `raw_data` 的附表，并保留原 BLAS。上传对照只附带同一份数据，着色仍读逐网格资源。共享索引档用同一个固定 SRV 取索引和顶点。连续三角形档利用回放一开始就使用连续索引的条件，移除该索引读取。第二组使用场景已经持有的几何页，在几何表预留槽绑定整页 SRV，参数只携带各跨度的字节偏移。验证必须有实际共页、无姿态变形，以及足够的描述符槽位。两个原型都保持原始顶点、浮点插值、可见性、自交规则、材质和光路预算。首次复制对照中，临时脚本假定索引读取的文本唯一，匹配到两个调用点后退出。改用具体函数内的表达式后完成。这个失败未进入 GPU 测量。

Tileink `e54c8ccc1` 加此前保留项，包括小灯表索引，关闭封闭接收面捷径。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8、1080p、1 SPP、6 跳、五候选、MIS，关闭 SER、RR、轮盘和累积。各轮预热 60、计时 120 帧。粗玻璃 0.20 各档两轮反序，其他各一轮。以下时间是 GPU 整帧，所有同工况 PNG SHA-256 一致。

| 复制到现有固定 SRV，GPU 平均 / P95 ms | 原样 | 只上传附表 | 共享索引 | 连续三角形 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.268 / 4.615 | 4.283 / 4.605 | 4.331 / 4.675 | 4.298 / 4.610 |
| 3 ULP 贴灯挡片 | 4.290 / 4.508 | | 4.307 / 4.555 | 4.385 / 4.744 |
| 玻璃在画外 | 4.082 / 4.444 | | 4.110 / 4.491 | 4.080 / 4.375 |
| 粗玻璃 0.45 | 4.562 / 4.989 | | 4.527 / 4.882 | 4.508 / 4.766 |

| 直接绑定原有几何页，GPU 平均 / P95 ms | 原样 | 共享索引 | 连续三角形 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.228 / 4.598 | 4.299 / 4.639 | 4.429 / 4.830 |
| 3 ULP 贴灯挡片 | 4.223 / 4.516 | 4.286 / 4.607 | 4.379 / 4.699 |
| 玻璃在画外 | 4.027 / 4.414 | 4.106 / 4.642 | 4.162 / 4.517 |
| 粗玻璃 0.45 | 4.536 / 4.874 | 4.539 / 4.837 | 4.598 / 4.868 |

直接绑定原有几何页省去了复制，但在主场景仍慢约 0.071 ms。测量支持保留当前逐网格的视图；未采硬件计数，无法将变化单独归给缓存、着色器活跃状态或地址计算。原型都留在隔离副本，未测 Vulkan 或进程峰值显存。原始资料在本机可视化目录的 `tileink-geometry-buffer` 与 `tileink-geometry-page`。

## 对齐回放的在途帧数

Falcor 9.0 的 `Device::endFrame` 提交当帧并维持三个在途帧，待较早的围栏完成后复用资源。Tileink 原回放在提交当帧后立即等待各 GPU 任务。按 Microsoft 的 DX12 队列时间戳和围栏说明，独立测量主机实际经过时间与 GPU 任务时间之和。Tileink 使用同一个输出纹理、同一个方向顺序和历史更新，在隔离回放中延后到第三个帧提交后再领取最早的完成结果。正式引擎的提交方式和等待接口保持原样。 [Falcor 9.0，Device::endFrame](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Core/API/Device.cpp#L1201) · [Microsoft，D3D12 Timing](https://learn.microsoft.com/en-us/windows/win32/direct3d12/timing) · [Microsoft，Fence-Based Resource Management](https://learn.microsoft.com/en-us/windows/win32/direct3d12/fence-based-resource-management)

配置与共享几何实验相同，封闭接收面捷径关闭。每轮在 60 帧预热后清空队列，记录 120 帧和最终读回。主工况两轮反序，贴灯挡片各一轮。GPU 时间仍由每帧的 Ray transport 和 Ray display 队列时间戳相加，经过时间另含 CPU 调用、等待和最终领取批次的成本。两组各自 PNG SHA-256 一致。

| DX12 工况 | 一帧在途 GPU 平均 / P95 ms | 三帧在途 GPU 平均 / P95 ms | 经过时间 ms/帧，一帧 / 三帧 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.187 / 4.471 | 4.232 / 4.495 | 4.441 / 4.248 |
| 3 ULP 贴灯挡片 | 4.248 / 4.491 | 4.313 / 4.654 | 4.479 / 4.329 |

维持三个在途帧改善主机回放吞吐。主工况的 GPU 时间增加约 0.045 ms，所以该提交差异不能解释 Tileink 与 Falcor 的剩余 GPU 差额。试验未修改生产渲染器，未测峰值显存、Vulkan 或真实窗口呈现。原始记录在 `tileink-frame-flight`。

## 保留小灯表索引后的阴影消融

前一次对照在小灯表索引接入前完成。此处用保留索引的生产计算再测剩余差距。Falcor 9.0 使用按出射侧修正的 LightTileRIS，Tileink 用原端点区间并继续关闭封闭接收面捷径。消融在隔离构建中将现有胜出样本的可见性直接返回为 1。仍执行五候选、材质响应与 MIS。另一档关闭表面 NEE，Tileink 同时去掉 NEE-AT 反馈准备并按只剩 BSDF 提议的权重累计发光。消融有意改变画面，用于界定性能差距；各个档位在两轮内的 PNG SHA-256 分别一致。Falcor PixelStats 另取三帧，验证阴影查询在消融档为零。 [Falcor 9.0 的遮挡调用](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L1057) · [Microsoft，D3D12 Timing](https://learn.microsoft.com/en-us/windows/win32/direct3d12/timing)

RTX 4090 / 621.47、DX12、原生 1080p、1 SPP、6 跳、粗玻璃 0.20 原机位。轮盘、SER、RR 和累积关。Tileink DX12 Agility 620 和自动 DXC 1.8.2502.8，Falcor DX12 Agility 717 与 Slang。两套程序每档 240 帧，各两轮反序，每轮预热 60 帧。保持各自的队列提交方式。下表是本轮 GPU 整帧的配对值。

| 同一机位 | Tileink 平均 / P95 ms | Falcor 平均 / P95 ms | 均值差 ms |
| --- | ---: | ---: | ---: |
| 完整光路 | 4.241 / 4.556 | 3.856 / 4.176 | 0.385 |
| 仍选灯，跳过阴影查询 | 3.644 / 3.921 | 3.558 / 3.897 | 0.086 |
| 关闭表面 NEE，Tileink 同时关闭反馈准备 | 1.565 / 1.856 | 1.194 / 1.374 | 0.370 |

同组差额在保留选灯、跳过阴影查询后缩小约 0.299 ms。Tileink 的 `sampling_step` 从 3.955 到 3.509 ms，Falcor 的 `tracePass` 从 3.550 到 3.261 ms。Tileink 的阶段样本每轮 8 帧，整帧结果使用完整计时帧。关闭整套表面 NEE 后的余量说明续追、材质、反馈和编译开销有交互，三个数字不能相加为单项成本。未重新计 Tileink 的阴影射线数或硬件候选。没有接入渲染代码。Falcor 的源码及运行时着色器恢复，插件哈希与此前的原始插件一致。原始记录在 `tileink-residual-ablation/matched`，未测试 Vulkan 或整进程显存。

## 单独回放同一批阴影线

上一轮整帧消融包含直接光结果变化、反馈写入和路径着色的影响。本轮从同一个 Tileink 单次 RayGen 捕获阴影线，把起点、方向、原始区间、两个图元编号及出发平面写入回放缓冲。单独派发 RayGen，只读取记录、测试可见性并输出一像素的核对结果。原查询与捕获的可见性逐条相同，粗玻璃及 3 ULP 挡片的捕获成片分别与原整帧基准逐字节相同。闭盒接收面提前排除仍关闭。

使用 DXR 1.52 候选和首命中规则测试三档。完整档执行 Tileink 原有两端判定并在需要时继续遍历。诊断一将第一个非不透明候选直接视为挡物，诊断二在同一射线区间上用 `FORCE_OPAQUE` 硬件首命中。两档都省略端点检查，会误挡光。Falcor 9.0 仍按原源码偏移端点后运行自己的查询，这里使用相同的 Tileink 射线来隔离查询行为。另参考 Aila 与 Laine 的遍历工作分配研究，用 CPU 按出发实例及粗分方向排序，测量射线更相干时的查询时间。随机重排作为控制。排序耗时单独留在计时范围外。 [DXR 首命中标志](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#ray-flags) · [Falcor 9.0 的可见性查询](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang#L330) · [Aila、Laine，2009](https://research.nvidia.com/publication/2009-08_understanding-efficiency-ray-traversal-gpus) · [NVIDIA RTX 团队，实时路径追踪性能白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md)

基线为 `e54c8ccc1` 加本报告保留项。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。原始光线来自 1080p、1 SPP、6 跳、五候选与 MIS，关闭重建、SER、累积和轮盘。取帧 130–133，每 64×64 块记录 8×8 像素的阴影线。单次回放用 1080p 派发，每线程一条光线，循环读取捕获序列补足 2,073,600 条射线。缓冲首帧上传，每档两轮反序。独立计时预热 16 帧，每轮 120 个 GPU 阶段样本。表中错误数按捕获的独立光线统计。

| 场景与顺序 | 完整判定均值 / P95 ms | 首个候选均值 / P95 ms | 硬件首命中均值 / P95 ms | 两个诊断档的误挡 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20，捕获顺序 | 0.1757 / 0.1774 | 0.1281 / 0.1314 | 0.1284 / 0.1315 | 148,592 / 669,779 |
| 粗玻璃 0.20，按实例和方向排序 | 0.1648 / 0.1671 | | 0.1297 / 0.1324 | 148,592 / 669,779 |
| 粗玻璃 0.20，随机重排 | 0.1761 / 0.1780 | | | |
| 3 ULP 挡片，捕获顺序 | 0.1980 / 0.1997 | 0.1413 / 0.1425 | 0.1414 / 0.1431 | 116,490 / 621,644 |

两种首命中在回放中几乎同耗时。粗玻璃中多出的约 0.047 ms 来自执行正确的端点检查及其后续遍历所产生的合计工作。离线排序只节省约 0.011 ms，连同实时排序成本的整帧效果尚未测量。随机重排几乎持平。实际整帧约有五条阴影线每像素，回放每线程执行一条且没有材质着色，两个数字不能直接按比例换算。完整回放零误挡、零漏挡。首命中诊断没有漏挡，但分别误挡约 22.19% 和 18.74% 的光线。原有查询保留。脚本、逐光线数据和诊断 PNG 位于本机可视化目录 `tileink-shadow-replay`。初版脚本修正了 HLSL 局部变量重名、查询标志的宏作用域和 PNG 解码工具后才取得完整测量。未测 Vulkan、整进程显存或硬件停顿计数。

## 阴影端点判定单独编译为 DXIL 函数

回放确认保留正确端点的开销高于直接接受首个命中。为验证能否保留完整判定并减轻主着色器的活跃状态，在隔离的 DX12 单次 RayGen 加 `[noinline]`。第一组分别把两端识别函数和整条阴影查询留为函数。第二组保留常用判断在调用处，仅把近共面折边、灯面共享边的几何读取各自或一起留为函数。沿用同一条射线、所有端点规则与实际反弹预算。Louis Bavoil（NVIDIA，2025）的 GPU 活跃状态分析和 NVIDIA RTX 团队的路径追踪性能白皮书用于界定试验动机。先用相同 DXC 版本的最小 RayGen 验证 `lib_6_5` 的 DXIL 汇编显式保留调用与 `noinline` 属性。整帧结果不区分驱动最后的机器代码内联决策。 [Bavoil，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [NVIDIA RTX 性能白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md) · [Microsoft DXC 属性测试](https://github.com/microsoft/DirectXShaderCompiler/issues/6124)

基线为 `e54c8ccc1` 加本报告保留项，关闭闭盒接收面优化。RTX 4090 / 621.47、Agility 620、自动 DXC 1.8.2502.8。同一粗玻璃 0.20 机位、1080p、1 SPP、6 跳、五候选、MIS。关闭 SER、轮盘、重建与累积。每档两轮反序，每轮预热 60 帧，测 120 个整帧 GPU 时间。两组各有同轮原版。

| DX12 整帧试验 | 原版均值 / P95 ms | 候选均值 / P95 ms |
| --- | ---: | ---: |
| 留出两端识别函数 | 4.275 / 4.616 | 4.649 / 4.975 |
| 留出整条阴影查询 | 4.275 / 4.616 | 4.484 / 4.743 |
| 仅留出近共面折边几何读取 | 4.304 / 4.638 | 4.558 / 4.889 |
| 仅留出共享边几何读取 | 4.304 / 4.638 | 4.446 / 4.772 |
| 两段罕见的几何读取均留为函数 | 4.304 / 4.638 | 4.495 / 4.726 |

各档原图的 SHA-256 均以 `688e7777ec70` 开头，实际画面逐字节一致。阴影射线和候选设置相同。最接近基线的档仍慢约 0.142 ms，五档均撤下。未测 Vulkan、整进程显存和驱动寄存器数。脚本、编译探针和 GPU 记录保存在本机可视化目录 `tileink-shadow-calls`。

## 分散 NEE-AT 全视图灯票的原子更新

这轮继续关闭封闭接收面的提前排除。此前块内统计压低了单个线程组的重复投票，每个线程组仍会给相同的全局总票和常见亮灯追加计数。Falcor 9.0 的 `GenerateLightTiles` 用按灯类预采样构造灯表，Tileink 保留自己的逐帧反馈分布。参考 Nikolay Sakharnykh（NVIDIA，2015）的分区直方图及 Andy Adinets（NVIDIA，2014）的原子操作聚合。每个线程组将总票和每盏灯的票写进 32 个分区之一。下一帧用整数相加还原原始计数，再按原公式更新提议。选灯顺序、亮度权重、MIS、实际阴影与完整路径预算保持相同。 [Falcor 9.0 灯表](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/GenerateLightTiles.cs.slang) · [Sakharnykh，2015](https://developer.nvidia.com/blog/gpu-pro-tip-fast-histograms-using-shared-atomics-maxwell/) · [Adinets，2014](https://developer.nvidia.com/blog/cuda-pro-tip-optimized-filtering-with-warp-aggregated-atomics/)

另试两种保持灯槽顺序的排序变体。都基于共享直方图和波内整数前缀和。一种按排序后的槽位二分查找累计票数，另一种按位图查找最近的灯槽边界。此前 #362 在 Bistro 测过允许驱动切分三角形的 BLAS 标志。由于 Falcor 普通 BLAS 只设 `Opaque`，也在同一个粗玻璃工况核对了这项独立差异。保持原始几何、透明度和端点查询，用图像逐字节验证该夹具。 [Satish、Harris、Garland，2009](https://research.nvidia.com/publication/2009-05_designing-efficient-sorting-algorithms-manycore-gpus) · [Microsoft，WavePrefixSum](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/waveprefixsum) · [Microsoft DXR 几何标志](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_raytracing_geometry_flags) · [Intel，实时光追开发指南](https://www.intel.com/content/www/us/en/developer/articles/guide/real-time-ray-tracing-in-games.html) · [Falcor 9.0 场景几何标志](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/Scene.cpp#L2875)

Tileink `e54c8ccc1` 加本报告保留项。RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。固定 1080p 机位，1 SPP、6 跳、五候选及 MIS。轮盘、重建、SER 和累积关闭。每档两轮反序，每轮预热 60，计时 120。阶段时间来自每轮另取的 8 帧。第一组粗玻璃 0.20 的 GPU 均值 / P95 原样为 4.189 / 4.472 ms，前缀查找 4.172 / 4.470，位图 4.227 / 4.633，放宽 BLAS 去重 4.174 / 4.463。排序和 BLAS 候选均未进入渲染器。

| 原型，DX12 GPU 均值 / P95 ms | 原样 | 仅分散总票 | 分散总票和各灯票 | 分散总票和各灯票并改排序 |
| --- | ---: | ---: | ---: | ---: |
| 粗玻璃 0.20 | 4.231 / 4.474 | 4.225 / 4.476 | 4.158 / 4.450 | 4.183 / 4.447 |
| 粗玻璃 0.45 | 4.512 / 4.853 | | 4.436 / 4.686 | |
| 3 ULP 贴灯挡片 | 4.318 / 4.640 | | 4.257 / 4.611 | |
| 256 ULP 贴灯挡片 | 4.276 / 4.626 | | 4.212 / 4.644 | |
| 玻璃在画外 | 4.013 / 4.292 | | 4.005 / 4.396 | |

0.20 原型的 `nee_reduce` 均值由 0.164 降到 0.078 ms，`nee_counts` 约 0.0072 到 0.0077 ms。画外对照的缓解幅度落在测量波动内。同一工况 PNG 均逐字节相同。另将分区计数放进队列用完后的奇数列缓存，再测粗玻璃 0.20，原样 4.304 / 4.631 ms，附加内存档 4.219 / 4.603 ms，复用档 4.225 / 4.621 ms。保留复用方案，继续用原排序和 BLAS。灯数最多 128、且半分辨率邻域派发有足够线程清空这些计数时才编译分区路径。方案没有额外缓冲。原型脚本首次修正了隔离构建的源文件清单和补丁锚点。本机可视化目录 `tileink-rank-mask` 保存原始时序和图片。

正式接入复测沿用原始光线路径的同一配置。DX12 粗玻璃两轮反序，挡片和画外各一轮。Vulkan 粗玻璃两轮反序，使用原后端派发方式。每轮均 60 帧预热、120 GPU 帧计时。两轮组的 `nee_reduce` 阶段各取 16 帧，DX12 为 0.102 → 0.077 ms，Vulkan 为 0.088 → 0.081 ms。整帧统计也包含其他阶段的波动。

| 正式接入，GPU 平均 / P95 ms | 原样 | 复用奇数列队列字段 |
| --- | ---: | ---: |
| DX12 粗玻璃 0.20 | 4.215 / 4.474 | 4.158 / 4.451 |
| DX12 3 ULP 贴灯挡片 | 4.212 / 4.487 | 4.138 / 4.435 |
| DX12 玻璃在画外 | 3.983 / 4.273 | 3.960 / 4.259 |
| Vulkan 粗玻璃 0.20 | 5.380 / 5.812 | 5.263 / 5.511 |

两端正式回放的原样与分区版 PNG 均逐字节相同。两端 Release 单线程各通过 8 项 NEE-AT 测试，检查跨 64 槽重复、帧偏移、全局专用票、128／129 灯及分区清空宽高边界。DX12 的 `vitrine_frosted`、`rough_mesh_light_grazing`、`near_mesh_light_occlusion` 和 Vulkan 的 `vitrine_frosted`、`double_shell` 共 10 张原生 1080p 的 1／4 SPP 快照与上次未开启分区的同设置快照逐字节相同。沿用各场景已有的 Cycles 8192 SPP 参考。格式检查和 DX12 Release Clippy 通过，Clippy 有 22 条工作树已有警告。程序未增加反馈缓冲，未测整进程峰值显存。

用相同粗玻璃 0.20 机位、相同五候选和六跳配置，与 Falcor 9.0 按出射侧修正的版本配对重测。DX12 两轮反序，每个配对 240 个计时帧，轮盘、SER、重建和累积关闭。Falcor 保留 Agility 717 与 Slang，Tileink 实际加载 Agility 620 和自动 DXC 1.8.2502.8。Falcor 的四次输出和 Tileink 的四次输出各自哈希相同。Falcor 的逐像素阴影／续追计数为 4.966／5.356。配对结果在 `tileink-rank-mask/matched`。

| 粗玻璃 0.20 配对 | Tileink 平均 / P95 ms | Falcor 平均 / P95 ms | 整帧均值差 ms |
| --- | ---: | ---: | ---: |
| 原计数 | 4.220 / 4.476 | 3.815 / 4.190 | 0.405 |
| 分区计数 | 4.132 / 4.439 | 3.821 / 4.175 | 0.311 |

Tileink 本组平均 GPU 帧率由 237.0 升到 242.0。该收益来自反馈计数阶段及其对整帧的影响，仍有约 0.31 ms 的差额需要从原光路中追回。闭盒接收面捷径不计入这组结果。

## 用静态几何界限判定实体续追的出发点

现有出发面保护在着色器按命中的三角形估计折边净空。试验从独立回放的世界坐标三角形离线求保守界限，用整个视图的最大位置长度、三角形边长平方的上界和叉积长度的下界，换算最小重心坐标的安全下界。只在已有纯平移证明的 DX12 单次 RayGen 使用。着色器仍检查位置量级，留出平方运算下溢余量。第一种先检查界限，失败继续算原平方判定。第二种未通过界限时直接走现有精确出发点修正。核对档保持原判定，若安全界限接受了原判定拒绝的命中，就将该像素标成洋红。保留全部光路、阴影、端点和出发点规则。参考 Dirk Gerrit van Antwerpen（NVIDIA，2023）、Carsten Wächter 与 Nikolaus Binder（2019）的浮点出发点分析，以及 Microsoft DXR 的候选语义。Tileink 独立计算几何界限。 [van Antwerpen](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/) · [Wächter、Binder](https://research.nvidia.com/publication/2019-03_fast-and-robust-method-avoiding-self-intersection) · [Microsoft DXR 候选语义](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-candidatetrianglerayt)

RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8，`e54c8ccc1` 加灯票分区等保留项，闭盒捷径关闭。1080p、1 SPP、6 跳、五候选和 MIS。无 SER、轮盘、重建或累积。两档场景各两轮反序，每轮预热 60 帧后计时 120。场景上界由 132 或 134 个三角形计算，两档重心阈值均约 0.0002774。以下均为整帧 GPU 平均 / P95。

| 出发面判定 | 粗玻璃 0.20 ms | 3 ULP 贴灯挡片 ms |
| --- | ---: | ---: |
| 原版 | 4.234 / 4.603 | 4.233 / 4.594 |
| 界限提示，失败继续原平方判定 | 4.346 / 4.655 | 4.208 / 4.480 |
| 仅界限，失败进入原修正函数 | 4.230 / 4.594 | |
| 保留原判定并核对接受条件 | 4.202 / 4.587 | 4.162 / 4.447 |

相同工况的 PNG 逐字节相同，核对档没有标出拒绝错误。直接界限在主机位只省约 0.004 ms，带回退的界限慢约 0.112 ms。核对档保留完整原运算，其帧时受编译和波动影响。两种方案均未进入生产。未测 Vulkan、位移更新成本或峰值显存。脚本、界限和计时在本机可视化目录 `tileink-launch-bound-proof`。

## 合并小灯表的准备派发

在隔离实现中用一个 8×8 线程组处理最多 64 盏灯。清空各阶段输入后用组同步和设备内存屏障发布清零结果。线程组就地生成现有整数票数和前缀偏移，再按原槽位顺序构造提议表。另测分开清空、单次派发使用散射填表、保留四次派发但缩窄宽度。参考 Mark Harris、Shubhabrata Sengupta、John D. Owens（2007）的并行前缀和、Microsoft HLSL 的设备内存屏障和 Falcor 9.0 的 `GenerateLightTiles`。Tileink 保留自己的票数和动态提议权重，独立实现试验。 [GPU Gems 3](https://developer.nvidia.com/gpugems/gpugems3/part-vi-gpu-computing/chapter-39-parallel-prefix-sum-scan-cuda) · [DeviceMemoryBarrierWithGroupSync](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/devicememorybarrierwithgroupsync) · [Falcor 9.0 灯表](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Modules/LightTileResampling/GenerateLightTiles.cs.slang)

RTX 4090 / 621.47、DX12 Agility 620、自动 DXC 1.8.2502.8，`e54c8ccc1` 加灯票分区等保留项。闭盒捷径关闭。1080p 粗玻璃 0.20 原机位，1 SPP、6 跳、五候选和 MIS。无 SER、轮盘、重建和累积。两轮反序，每轮预热 60 帧并测量 120 帧。灯表列只统计原来四个准备阶段对应的 GPU 工作。

| 小灯表方案 | GPU 平均 / P95 ms | 灯表准备 ms |
| --- | ---: | ---: |
| 原样 | 4.193 / 4.463 | 0.0210 |
| 四阶段缩窄 | 4.225 / 4.594 | 0.0209 |
| 清空独立，两次派发 | 4.210 / 4.591 | 0.0144 |
| 单次派发收集填表 | 4.134 / 4.435 | 0.0103 |
| 单次派发散射填表 | 4.192 / 4.576 | 0.0101 |

各档 PNG 逐字节相同。阶段计时确认融合省约 0.011 ms，整帧均值的变化大于阶段收益。原型暂不接入。需要再次评估时应先用动态灯票、64／65 灯和同进程交替对照重复。未测 Vulkan 或峰值显存。原始计时位于 `tileink-small-light-build`。

## 单采样 RayGen 复用每次反弹的 Sobol 键

Tileink 的单次 RayGen 原来在每个像素重复生成四个顶点维度的采样键。沿用已有 RTXPT 命中队列的键构建方法，把只依赖种子、反弹和维度的哈希前缀以及帧的 Sobol 第二坐标放进现有参数缓冲。仍使用相同的像素哈希与 Owen 扰乱。只在原本可用单次 RayGen 的 DX12 分层 1 SPP 路径启用。对六次反弹附加 128 字节参数，包含末次发光命中的采样键。局部渲染窗口仍按完整画面的像素地址采样。相机、轮盘、其他路径与光线预算照常。参考 Brent Burley（2020）的按需 Owen 扰乱和 Mark Jarzynski、Marc Olano（2020）的图形哈希分析。Falcor 9.0 的默认轻量随机数发生器 (`TinyUniformSampleGenerator`) 使用自己的状态。本实现复用 Tileink 已有序列及 CPU 辅助函数。 [Burley，Practical Hash-based Owen Scrambling](https://www.jcgt.org/published/0009/04/01/) · [Jarzynski、Olano，Hash Functions for GPU Rendering](https://jcgt.org/published/0009/03/02/) · [Falcor 9.0 的随机数发生器设置](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.h#L161)

第一组隔离原型在分区灯票版上测试帧坐标单独预计算、运行时选择键表、编译期使用键表和逐样本核对。沿用上节配置及闭盒控制，保持 RTX 4090 / 621.47、DX12 Agility 620 和自动 DXC 1.8.2502.8。每档两轮反序、各 240 个计时帧。核对档继续使用原始采样结果，并在任一生成值的比特不同时将像素标为洋红。第一次编译使用了 HLSL 保留字，改名后重跑。

| 粗玻璃 0.20 原型 | GPU 平均 / P95 ms |
| --- | ---: |
| 原样 | 4.173 / 4.451 |
| 只预计算帧坐标 | 4.137 / 4.404 |
| 运行时选择键表 | 4.102 / 4.461 |
| 编译期使用键表 | 3.996 / 4.344 |
| 核对每个值的比特 | 4.385 / 4.718 |

粗玻璃 0.20／0.45、3 ULP 挡片和玻璃画外的同工况 PNG 在各原型档均逐字节相同。原型运行器要求单次派发，测试 `open` 时因该工况按设计使用队列而停止，正式复测加入这个回退对照。原始记录在 `tileink-raw-vertex-keys`。

正式接入版补齐末跳键，保留窗口原点，再单独重测。0.20 主机位两轮反序，其他三个 DX12 工况各一轮。每轮均预热 60 帧、测量 120 帧。四个 DX12 工况和 Vulkan 主机位的前后 PNG 分别逐字节相同。主机位的 `sampling_step` 从 3.943 降到 3.660 ms，阶段样本为每轮 8 帧。`open` 和 Vulkan 均使用原有队列，上下浮动用作本批次计时的控制，不能归因于键表。

| 正式接入，GPU 平均 / P95 ms | 原样 | 复用键表 |
| --- | ---: | ---: |
| DX12 粗玻璃 0.20 | 4.199 / 4.603 | 3.876 / 4.189 |
| DX12 3 ULP 贴灯挡片 | 4.236 / 4.568 | 3.968 / 4.346 |
| DX12 玻璃在画外 | 4.038 / 4.404 | 3.742 / 4.026 |
| DX12 空窗队列控制 | 4.400 / 4.678 | 4.306 / 4.559 |
| Vulkan 粗玻璃 0.20 队列控制 | 5.371 / 5.793 | 5.265 / 5.513 |

两端独立通过 GPU 采样序列测试，逐比特校验四个维度、含终点在内的八个顶点、不同帧号和窗口偏移。DX12 `vitrine_frosted`、`rough_mesh_light_grazing`、`near_mesh_light_occlusion` 和 Vulkan `vitrine_frosted` 各取 1／4 SPP，共八张 1080p 图，与同设置的上轮基线逐字节一致。继续用现有 Cycles 8192 SPP 参考。格式检查和 Release DX12 Clippy 通过，Clippy 有 22 条工作树已有警告。该改动复用已有绑定与缓冲，未测进程峰值显存。完整验证记录保存在 `tileink-raw-vertex-keys/production-final`。

用正式接入版和重新编译的 Falcor 9.0 同机配对，保持 0.20 粗玻璃、五候选、MIS 和六跳。Falcor 沿用出射侧修正、Agility 717 和 Slang。Tileink 加载 Agility 620 和自动 DXC 1.8.2502.8，闭盒捷径关闭。两轮反序，每档每引擎 240 个计时帧。Falcor 各轮 PNG 相同，每像素阴影／续追为 4.966／5.356。Tileink 各轮 PNG 也相同。计时后还原 Falcor 源码、运行时着色器和插件，插件 SHA-256 与实验前一致。

| 粗玻璃 0.20 配对 | Tileink 平均 / P95 ms | Falcor 平均 / P95 ms | 整帧均值差 ms |
| --- | ---: | ---: | ---: |
| 原逐像素生成 | 4.136 / 4.438 | 3.770 / 4.062 | 0.367 |
| 复用键表 | 3.936 / 4.343 | 3.772 / 4.071 | 0.164 |

Tileink 配对帧率约 242 → 254 GPU FPS，Falcor 约 265 GPU FPS。两轮配对的剩余差分别约 0.145、0.183 ms。阶段抽样中，Tileink 的主派发含首交，优化后约 3.778 ms。Falcor 把首交与续追放在两个阶段，分别约 0.102、3.474 ms。阶段计时窗口和整帧统计分开。两边保留各自的随机序列、BSDF 与端点规则，配对工况可以比较整帧成本，优化前后因果归因来自 Tileink 自身的开关。原始配对数据在 `tileink-raw-vertex-keys/matched`。

## 在续追前生成散射方向随机数

已有的键表让采样可以在实际使用处读取。试验将单次 RayGen 的散射方向随机数延后到相函数或 BSDF 真正使用时生成，缩短它跨直接光计算的活跃区间。另一档同时用一次表读取各取两个相邻键，分别用于直射和 BSDF。地址与采样值完全相同。参考 Louis Bavoil（NVIDIA，2025）的活跃状态分析和 Falcor 9.0 `generateScatterRay` 在续追阶段读取随机数的顺序。Tileink 自己的采样方式是可按地址求值的 Sobol 序列，本试验独立调整其求值位置。 [Bavoil，2025](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Falcor 9.0 PathTracer](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang#L378)

基线 `e54c8ccc1` 加已保留项，使用前一节的键表。闭盒捷径关闭。同一 RTX 4090／621.47，DX12 Agility 620，自动 DXC 1.8.2502.8。各工况每档两轮反序，每轮预热 60 帧后计时 120 帧。1080p、1 SPP、6 跳、五候选和 MIS，关重建、累积、SER 和轮盘。所有工况的前后 PNG 各自逐字节相同。

| 散射随机数求值，GPU 平均 / P95 ms | 原样 | 延后求值 | 另合并相邻键读取 |
| --- | ---: | ---: | ---: |
| 粗玻璃 0.20 | 3.901 / 4.189 | 3.823 / 4.119 | 3.838 / 4.123 |
| 3 ULP 贴灯挡片 | 3.907 / 4.192 | 3.834 / 4.121 | |
| 玻璃在画外 | 3.763 / 4.035 | 3.737 / 4.130 | |
| 粗玻璃 0.45 | 4.166 / 4.556 | 4.067 / 4.348 | |

保留延后求值，合并相邻键读取在主工况没有进一步收益。玻璃画外首轮 P95 复测留在正式版验证中。用 Falcor 9.0 的同一 0.20 工况配对重测。Falcor 仍用五候选及出射侧修正、Agility 717 和 Slang。每种配置每引擎 240 个计时帧。Tileink 和 Falcor 各自的 PNG 哈希与前一节相同。

| 粗玻璃 0.20 配对原型 | Tileink 平均 / P95 ms | Falcor 平均 / P95 ms | 均值差 ms |
| --- | ---: | ---: | ---: |
| 在顶点开头生成方向随机数 | 3.887 / 4.187 | 3.808 / 4.087 | 0.079 |
| 在散射时生成 | 3.854 / 4.124 | 3.853 / 4.205 | 0.001 |

延后求值的两轮差为 +0.030 与 −0.028 ms，合并后平均帧时约 260 GPU FPS。Falcor 的两组完整光追使用同一实现，其组间均值也浮动约 0.045 ms。阶段抽样中，Tileink `sampling_step` 由 3.709 降至 3.626 ms，Falcor 本批优化组的 `tracePass`、`Primary` 分别约 3.548、0.101 ms。该对照的阴影端点规则和光线预算与键表试验相同，未测整进程显存。原型和原始记录位于 `tileink-vertex-live`。

正式版 DX12 玻璃画外对照中，GPU 均值 / P95 从 3.740 / 4.041 降到 3.665 / 3.977 ms，两张图逐字节相同。Vulkan 路径继续使用原来的队列。其主机位两组 P95 为 5.673、5.690 ms，PNG 一致。DX12 和 Vulkan 的单线程 Release 采样测试通过，重跑上一节相同的八张 1080p 快照并逐字节对照，结果一致。DX12 Release Clippy 通过，仍报告 22 条既有警告。原始记录在 `tileink-vertex-live/production-late`。

正式版再与重新编译的同一 Falcor 配对，双方各档 240 个 GPU 帧。闭盒捷径关闭，各引擎 PNG 分别与原型相同。两轮正式版的差额是 0.050、0.044 ms。按本轮均值，Tileink 约 261.7 GPU FPS、Falcor 约 264.9 GPU FPS，仍有约 1.2% 的帧时差。正式版比原型的两套程序都略快，保留每批当场配对的结果。原始记录在 `tileink-vertex-live/matched-production`。

| 粗玻璃 0.20 正式版配对 | Tileink 平均 / P95 ms | Falcor 平均 / P95 ms | 均值差 ms |
| --- | ---: | ---: | ---: |
| 在顶点开头生成方向随机数 | 3.927 / 4.356 | 3.776 / 4.062 | 0.151 |
| 在散射时生成 | 3.822 / 4.119 | 3.775 / 4.052 | 0.047 |

另在最终着色调度上重测小灯表融合，用同一 Falcor 配对检查阶段收益能否进一步缩小全帧差。灯表准备从约 0.021 降到 0.010 ms。Tileink 整帧均值 / P95 为 3.908 / 4.292 → 3.799 / 4.106 ms，Falcor 的同组值为 3.800 / 4.104、3.810 / 4.083 ms。融合在两轮对 Tileink 的均值变化分别为 −0.235 和 +0.018 ms，阶段外波动明显。Tileink 各档 PNG 完全相同。融合未进入这次提交，后续评估仍以灯表阶段收益和灯数边界为准。原始配对数据在 `tileink-late-light-build/matched`。

## 来源与范围

- Jim MacArthur、Martin Stich（NVIDIA，2020）《Profiling DXR Shaders with Timer Instrumentation》用于隔离构建的 GPU 全局计时器。诊断调用 NVIDIA NVAPI 头文件及 Windows 线程内扩展槽，未将外部头文件加入 Tileink。 [NVIDIA](https://developer.nvidia.com/blog/profiling-dxr-shaders-with-timer-instrumentation/)
- NVIDIA《Nsight Graphics Shader Profiler》及 Louis Bavoil（NVIDIA，2024）的《Powerful Shader Insights: Using Shader Debug Info with NVIDIA Nsight Graphics》用于界定阶段计时、每线程等待和机器指令热点的区别。本轮没有 Nsight 硬件停顿计数。 [Profiler 手册](https://docs.nvidia.com/nsight-graphics/UserGuide/shader-profiler.html) · [Bavoil](https://developer.nvidia.com/blog/harness-powerful-shader-insights-using-shader-debug-info-with-nvidia-nsight-graphics/)
- NVIDIA GameWorks Falcor 9.0（`759aad033ff610fb0d82c74f7e0a508d0096d5f2`）的官方 PathTracer 用于核对首交分工、灯光半球筛选、介质开关、BSDF 先于遮挡及 PixelStats 的查询类别。使用 Falcor 自己的构建与计数，Tileink 没有采用其着色器源码。 [使用文档](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/docs/usage/path-tracer.md) · [PathTracer.slang](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/PathTracer.slang)
- Microsoft《DirectX Raytracing Functional Spec》和 Juha Sjoholm（NVIDIA，2022）《Best Practices for Using NVIDIA RTX Ray Tracing (Updated)》用于核对候选、提交和提前结束。Tileink 扩展已有二值返回分支，沿用已有端点容差和材质证明。 [DXR 规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-commitnonopaquetrianglehit) · [NVIDIA](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/#non-opaque-geometries)
