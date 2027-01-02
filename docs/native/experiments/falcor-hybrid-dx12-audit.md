# 灯桥镇 DX12 混合光追与 Falcor 全管线对照

## 固定工况

RTX 4090／621.47，灯桥镇相同的有窗和空窗捕获，原生 1920 × 1080，固定机位、曝光和反弹配置。关闭 NRD、抗锯齿和自动画质，只测试混合光追。Tileink 为 `94b54a25d` 加已验证的面积采样、场景级 BLAS、共用命中读取及光学二值裁切，实载 Agility 620，自动发现 DXC 1.8.2502.8。Falcor 为 9.0 的 `759aad033ff610fb0d82c74f7e0a508d0096d5f2`、随附 Agility 717 和 Slang，使用本地 `TileinkTownHybrid` RTXDI 插件和已对齐界面、染色及低粗糙度材质的输入。官方 Falcor 的内联求交和 RTXDI 用于该原型。本地漫射储样与光学阶段独立实现，对照未启用官方 PathTracer。

每次先预热 72 帧，再采集 120 帧。Tileink 取整帧 GPU 提交区间之和，Falcor 取 Mogwai GPU 帧区间，均包括最终输出，区间边界不同。P95 为单次序列的第 114 小项。使用干净成片着色器做主表，另跑本地保留了可选调试输出的同一插件，复查量级。有窗 5.5008／5.8276 ms，空窗 4.2222／4.5937 ms。主表为采用此次 GTAO 修正前的 Tileink。

| DX12 | Falcor 平均／P95 ms | Tileink 平均／P95 ms | GPU FPS，Falcor／Tileink | Tileink 多用 |
| --- | ---: | ---: | ---: | ---: |
| 有窗 | 5.4933／5.8143 | 9.7914／10.3875 | 182.0／102.1 | 4.2981 ms |
| 空窗 | 4.2250／4.5681 | 5.5513／5.8481 | 236.7／180.1 | 1.3263 ms |

## 按执行区间分账

下表使用互斥区间。Falcor 最终着色融合了直接光可见性与 BSDF、GI 解析和光学。Tileink 的直接光行包含自己独立派发里的最终直接光。因此第一行和第三行的边界不能用于比较单项直接光算法，完整列加总与上表一致。输出与其他包含显示、帧内外计时空隙及零散阶段。

| GPU 区间 | 有窗 Falcor／Tileink ms | 有窗差额 ms | 空窗 Falcor／Tileink ms | 空窗差额 ms |
| --- | ---: | ---: | ---: | ---: |
| 首交与直接光相关区间 | 1.1403／1.1405 | +0.0002 | 1.5371／1.1349 | −0.4022 |
| 漫射 GI 候选 | 0.4419／0.5890 | +0.1471 | 1.6077／1.8796 | +0.2719 |
| 最终着色与光学相关区间 | 3.6754／7.6790 | +4.0036 | 0.8512／2.2193 | +1.3681 |
| 显示及其他 | 0.2357／0.3829 | +0.1472 | 0.2290／0.3175 | +0.0885 |

Tileink 第三行细分如下。Falcor 用一个 Compute 合并相应工作，第一项 GTAO 不在其图中。两套图的直接光数据流不同，不能从阶段边界直接推算假设融合后的节省量。

| Tileink GPU 阶段 | 有窗 ms | 空窗 ms |
| --- | ---: | ---: |
| 环境遮挡与光学任务准备 | 0.2707 | 0.5678 |
| ReSTIR GI 储样及解析 | 0.3351 | 0.6336 |
| 基础光照 | 0.2465 | 0.2794 |
| 光学续追 | 6.5743 | 0.5232 |
| 光学 Resolve | 0.0389 | 0.0239 |
| 合成 | 0.2135 | 0.1914 |

## 源码差异与独立验证

| 区域 | 当前 Tileink | 本地 Falcor 混合原型 | 证据与结论 |
| --- | --- | --- | --- |
| 窗后漫射与光学终点 | 玻璃之后保留本地直接光和最多两段普通漫射续追，某些末端 delta 再连接发光体。按材质保留薄片、开放界面与闭合介质等处理。 | 光学着色在非透射或发光命中计算一次次级直射，再追加一段漫射续追。中间透射界面选择光学波瓣，没有 Tileink 相同的每个可达界面的着色。 | 给 Falcor 的光学结束点追加第二段漫射续追，完整有窗帧增加 2.0160 ms，融合区间多 2.0119 ms。Tileink 旧基线反向少一段约省 2.159 ms，但右侧窗后墙平均线性亮度约少 4.6%。当前有窗差距约一半可用这项工作量解释，从两边所得的数字不可相加。 [Tileink 光学 walker](../../../src/shaders/hybrid/optics.hlsli) · [此前反向消融](rough-glass-path-profile.md#falcor-混合管线的窗后续追和三角形灯采样) |
| 次级选灯与阴影 | 主方向灯与光源池分别作估计，各自可以发阴影线。两侧次级网格灯都已按面积取样。 | 本地 `hybridSecondaryDirect` 把各类光候选放入一次 RTXDI RIS，验证一个胜出连接，然后求非 delta 波瓣响应。 | 原始面积版对同场景的独立计数，有窗每像素 3.302 对 2.026 条光学阴影，最近命中却是 3.478 对 3.600 条。当前 Tileink 重新计数仍约 3.30 条光学阴影。有窗粘近阴影下，过去提前只选一个灯组的候选省约 0.38 ms，但原始帧的时域噪声加大，未采用。已查明存在额外阴影工作，其耗时与反弹量和求交方式有重叠。 [双方计数与面积采样](rough-glass-path-profile.md#采用面积采样后的同机位复测) · [选灯消融](rough-glass-path-profile.md#硬方向灯和次级光源提前选择) |
| 求交端点、裁切、材质 | 续追通过图元身份和折边处理拒绝自交。次级选灯保留原区间、发光终点和分数覆盖。部分原生点采样二值裁切允许提前返回，纯平移和材质行采用已验证的特化。 | `hybridHit` 用法线偏移，`hybridVisibility` 还给灯端留 0.001 的裕量。由几何标记决定何时走 alpha-test 回调，裁切仍启用。本次 Falcor 实测 905 个几何段中 57 个标记为 opaque。次级材质固定 Explicit LOD 0。 | 两者的遮挡语义不同。已有 3 ULP 贴灯薄片验证表明不能直接换点偏移和缩短策略。未测得当前灯桥镇每条查询的机器周期，无法把剩余毫秒精确分到求交和着色。Tileink 主要命中属性共用已采用，对应像素未变。 [DXR 规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html) · [Falcor Inline Ray Query](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Scene/RaytracingInline.slang) · [近挡片与候选对照](rough-glass-path-profile.md#阴影候选分类与退出方式) |
| 普通 ReSTIR GI | 使用 NVIDIA RTXDI GI 储样重采样，读取运动矢量、历史深度和法线，验证场景历史身份、几何支撑与最终跨点连接。新鲜样本的已有可见性可用。 | 本地原型固定机位，使用同像素历史和当帧一个邻居，检查材质、几何法线与接收平面，最后测试到选中点的阴影。两者普通候选均可取两段漫射。 | 空窗候选本身只差约 0.27 ms。Tileink 的 GI 解析另有 0.63 ms，Falcor 则与直接和光学融合。少了动态重投影这一实现差异确实存在，无法把全部 0.63 ms 算作可删除开销。 [Tileink GI 着色](../../../src/shaders/hybrid/restir_gi.hlsli) · [NVIDIA RTXDI GI](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [Ouyang 等，2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) |
| 成片 GTAO | 原版算标量 GTAO 并保存 AO 通道。该 ReSTIR GI 合成使用 GI 的辐亮度和自己的遮挡，Beauty 读取基础光照的 RGB。 | 此对照图只连接 Primary、RTXDI Hybrid 和 ToneMapper，没有 GTAO。Falcor 通用引擎能力与启用的图分开。 | 逐像素对照确认这是当前实现的冗余工作。有窗两个相关阶段合计少 0.18 ms，整帧短测方向不一致。空窗整帧稳定少 0.42 ms，P95 少 0.32–0.38 ms。AO 诊断图也逐字节相同。 [Tileink AO 与队列](../../../src/shaders/hybrid/occlusion.hlsli) · [GI 解析入口](../../../src/shaders/hybrid/restir_gi_resolve.hlsli) · [实际 Falcor 图](../../../tests/falcor/lumenfold_hybrid_dx12.py) |
| BLAS 与调度 | 保留区块增量维护、逻辑物体及精确端点。场景级组织已合并静态块。活跃路径的光学优先 RayGen，仍用内联 RayQuery，DX12 GI 候选走 Compute。 | 同场景实测 4 个 BLAS、905 个几何段。V-buffer 首交后，Compute 生成候选，再融合最终着色、GI 和光学。 | Falcor 自己关闭 BLAS 合并，有窗慢 0.65 ms，空窗慢约 0.97 ms。Tileink 已保留场景级组织。不同加速结构、材质和 dispatch 模式对当前剩余差额未拆到单项。Falcor 有更多 GI 暂存纹理，缓冲分配量不支持把这组差距简单归给 Tileink 的 GI 储样更大。 [Falcor 分组反向消融](rough-glass-path-profile.md#灯桥镇混合光追的静态-blas-分组反向对照) · [Tileink 场景级组织](rough-glass-path-profile.md#tileink-dx12-场景级-blas-组织) |
| 直接光、光源与重建边界 | 单独估计主方向灯，五个 ReSTIR DI 候选负责其他来源，固定半径和历史。光源和天空是 Tileink 的运行时表示。 | RTXDI 每像素按 4 个局部、1 个无限远、1 个环境候选分池，原型用导出 HDR 环境贴图。 | 原生首交与直接光准备合计没有形成主差额。双方都关闭 NRD、AA 和自动画质。这些对照不能外推已开启重建的速度，也不能等同为完全一致的光照估计。 [Falcor 原型设置](../../../tests/falcor/lumenfold_hybrid_dx12.py) |

Falcor 消融保持 GI 候选代码和用户配置，用单独的临时着色器切换，随后恢复运行环境。移除光学的版本会让玻璃缺失，用来测一个区间的边际成本。追加一段普通漫射只改光学结束点，不改变光学预算、普通 GI 和选灯规则，也未重建 Tileink 完整的终止与材料语义。耗时受编译与调度影响，不能当作光追核心周期。

| Falcor 变体 | 有窗完整帧平均／P95 ms | 有窗融合阶段 ms | 空窗完整帧平均／P95 ms | 空窗融合阶段 ms |
| --- | ---: | ---: | ---: | ---: |
| 常用本地原型 | 5.4933／5.8143 | 3.6754 | 4.2250／4.5681 | 0.8512 |
| 光学估计移除，诊断 | 2.1729／2.6112 | 0.3943 | 3.8182／4.1011 | 0.5772 |
| 光学结束点多一段漫射，诊断 | 7.5093／8.1132 | 5.6873 | 4.3774／4.7288 | 1.0204 |

主灯的保守遮挡格可以在有窗诊断帧免去近 171 万条主灯阴影查询，当前的查询替换仍使该阶段回退。少发射线不能直接等价为同等比例的 GPU 提速。拆解结果支持优先减少窗后独立续追的重复工作，并继续检查每个次级顶点的直接光和可见性。候选需要验证保留窗后照明与原光路支撑。 [方向灯遮挡格试验](rough-glass-path-profile.md#方向灯光平面上的保守遮挡格)

## 成片 GTAO 复测

沿用上述 Tileink 配置，两轮顺序相反。修改只在有效 ReSTIR GI 的 Beauty 视图将半径传零，复用已用于 NRC 的控制路径。GTAO 诊断照常计算。联系 Jorge Jimenez、Xian-Chun Wu、Angelo Pesce、Adrian Jarabo（2016）的 GTAO 工作，屏幕空间 AO 是对近场遮挡的近似。本更改只按合成输入是否消费该通道决定跳过，不改变 GTAO 算法、主灯和接触遮挡或 GI 可见性。 [Activision ATVI-TR-16-01](https://research.activision.com/publications/archives/atvi-tr-16-01practical-realtime-strategies-for-accurate-indirect-occlusion) · [Tileink 帧配置](../../../src/native/scene3d/sampling/scene/hybrid/frame.rs)

| Tileink DX12 回放 | 整帧平均／P95 ms，基线 → 候选 | 环境与队列 ms | 基础光照 ms |
| --- | ---: | ---: | ---: |
| 有窗，基线先跑 | 9.6997／10.0874 → 9.7981／10.2451 | 0.2705 → 0.1315 | 0.2470 → 0.2052 |
| 有窗，候选先跑 | 9.8219／10.2400 → 9.6889／10.0854 | 0.2806 → 0.1319 | 0.2425 → 0.2077 |
| 空窗，基线先跑 | 5.4723／5.6955 → 5.0462／5.3750 | 0.5557 → 0.1452 | 0.2801 → 0.2049 |
| 空窗，候选先跑 | 5.4917／5.7856 → 5.0751／5.4088 | 0.5588 → 0.1461 | 0.3035 → 0.2052 |

同一工况的线性末帧逐字节一致，设备显存读回均为 1647 MiB。空窗由约 182.4 升到 197.6 GPU FPS，按两轮平均时间换算。有窗仅确认阶段减少，整帧差异受运行波动影响。空窗 AO 视图的两个线性末帧同样逐字节一致，且与成片输出不同。

正式版用 DX12 Agility 620、Release 单线程复测 `glass_open_diffuse_bounce`、`vitrine_clear`、`omm_leaf_reflection`。三个 ReSTIR GI 原始 PNG 与前一轮指定基线逐字节一致。Release Clippy 通过，沿用 22 条既有警告。

原始数据在本机可视化工作区的 `tileink-glass-release/minecraft/falcor-goal-optimize/full-falcor-audit`。本轮未测游戏窗口呈现时间、Vulkan、运动画面、重建开启或显存峰值。Falcor 记录的场景资源分配量和 Tileink 设备显存读回口径不同。

## 移除 GTAO

应用户要求，从混合光追删除屏幕空间地平线积分、AO 重建、AO 诊断与设置。ReSTIR GI、ORCA + SHaRC 和 NRC 的当前漫射解析读取各自产出的辐亮度与距离。原本读取 AO 的位置只重建标量供诊断，成片和两路光学使用基础光照 RGB。短距接触阴影、主灯可见性和光学任务准备仍有实际消费者，因此保留着色阶段。移除漫射打包对原 AO 贴图的绑定，紧凑 G-buffer 仍从首交资源获取几何法线。历史设计参考 Jorge Jimenez 等（2016）的屏幕空间遮挡估计，本轮未引入新 AO 算法。 [Activision ATVI-TR-16-01](https://research.activision.com/publications/archives/atvi-tr-16-01practical-realtime-strategies-for-accurate-indirect-occlusion)

Lumenfold F7 删除 GTAO 诊断项、半径及四项 AO 重建控件。已有设置里过时的 AO 视图编号按 Beauty 读取。RTXDI、接触阴影和反射的诊断编号、设置包长度及后续字段偏移沿用原值，旧客户端留下的五个 AO 设置值不会进入渲染。新版本不会在游戏设置里保存这些旧选项。

基线是上节已在 ReSTIR GI Beauty 跳过计算、仍保留完整 GTAO 代码的版本。沿用相同的灯桥镇 DX12 1080p 固定画质和机位，RTX 4090／621.47、实际 Agility 620、自动 DXC 1.8.2502.8。72 帧预热，120 帧 GPU 计时，两轮反序。同工况各档落盘的线性帧逐字节一致。显存读回均为 1647 MiB。

| DX12 灯桥镇 | GPU 平均／P95 ms，基线 → 删除 | 接触及队列 ms | 基础光照 ms |
| --- | ---: | ---: | ---: |
| 有窗，删除版先跑 | 9.6763／10.1407 → 9.6215／9.9994 | 0.1316 → 0.1084 | 0.2060 → 0.1596 |
| 有窗，基线先跑 | 9.5954／9.9994 → 9.6458／10.2871 | 0.1316 → 0.1082 | 0.2056 → 0.1591 |
| 空窗，删除版先跑 | 5.0189／5.3576 → 4.8856／5.1517 | 0.1452 → 0.1001 | 0.2052 → 0.1617 |
| 空窗，基线先跑 | 5.0470／5.3699 → 4.8744／5.1579 | 0.1455 → 0.0998 | 0.2047 → 0.1623 |

有窗两段局部时间合计少约 0.07 ms，整帧短测方向不一致。空窗两轮整帧少 0.13 及 0.17 ms，P95 均少约 0.21 ms，按两轮平均计时约 198.7 → 204.9 GPU FPS。初次构建用于回放的 Lumenfold 仍引用原 AO 字段，同步原生设置后通过。第一次执行发现紧凑表面解码仍需首交资源，恢复该绑定后再计时。迁移测试首次编译用未导入的模块名引用视图类型，补全限定路径后通过。原始数据在 `falcor-goal-optimize/hybrid-gtao-removed`。

删除版的 DX12 ReSTIR GI 原始快照 `glass_open_diffuse_bounce`、`vitrine_clear`、`omm_leaf_reflection` 与上节基线逐字节一致。实际加载 NRD ABI 7 后，面灯场景的接触阴影检查通过。灯桥镇另做两次有窗回放，确认漫射与镜面都启用 REBLUR，关闭抗锯齿。跨版本的显示 RGB 平均绝对差为 0.011–0.017 个 8 位色阶，与同版本重复之间的 0.011–0.016 个色阶相近，四组跨版本比较的 P99 都是 1 个色阶，整图对照未见可辨变化。旧 ABI 1 桥无法启用 NRD，标准重建快照也因当前进程未启用 DLAA 而退出，以上 REBLUR 对照使用独立回放。Lumenfold 的 Java 编译、资源处理和两项 Rust 设置兼容检查通过。Vulkan、DLAA 及游戏窗口呈现耗时本轮未复测。

## 次级直接光的可见性与求值顺序

沿用删除 GTAO 后的同一工作树、1080p 灯桥镇机位、RTX 4090／621.47、实载 Agility 620 与自动 DXC 1.8.2502.8。固定 DI、GI 和光学预算，关闭 NRD、抗锯齿和自动画质。每个工况按基线、候选、候选、基线测四次，每次预热 72 帧后计时 120 帧。

此前只把主方向灯的可见性移到次级材质响应之前，有窗回退。此前的光路计数还显示光源池出的是另一批数量相近、遮挡率更高的连接，因此在新基线上对照主灯与已经确定端点的光源池样本。球形灯若还要按响应重新选样，维持原顺序。主灯和光源池各使用原随机量、原可见性和原权重。光学、GI 的次级反弹次数不变。第二档单独测试三角形灯，把自发光纹理、发光面的裁切和接收材质响应一起延到可见性之后。发阴影线之前仍传原目标图元、相同的面积样本端点和距离。局部灯组估计及其他类型沿用旧次序。两档可能对部分最终能量为零的样本额外发射一次阴影线，本轮未计这些额外查询，未改变完整路径预算。首次构建回放宿主仍引用已删除的 GTAO 设置，给隔离副本同步两个 Lumenfold Rust 设置文件后通过。 [旧主灯实验](rough-glass-path-profile.md#混合续追的共用阴影循环与纯平移特化) · [此前光路计数](rough-glass-path-profile.md#复查灯桥镇次级阴影与命中解码)

Pharr、Jakob、Humphreys（2023）的直接光算式用于确认全遮挡的连接无需计算最终响应。NVIDIA RTXPT 的灯连接与既往 Tileink Bistro 可见性前移试验用于核对拆开光源端点与发光求值的工程取舍。Laine、Karras、Aila（2013）和 Bavoil（2025）说明宽着色器分歧和跨求交活跃状态可抵消减少算术的收益。这里只按 GPU 时间戳解释结果，未测机器寄存器或波活动率。两档均为 Tileink 独立调整。 [PBRT 4e](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [RTXPT](https://github.com/NVIDIA-RTX/RTXPT/blob/303b408ab81790a5051abd7573830b7a4112eb8e/Rtxpt/Shaders/PathTracer/PathTracerNEE.hlsli#L145-L246) · [Bistro 实验](bistro-rtxpt.md) · [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

| DX12 变体 | 有窗平均／P95 ms，基线 → 候选 | 有窗光学 ms | 空窗平均／P95 ms，基线 → 候选 | 空窗光学 ms |
| --- | ---: | ---: | ---: | ---: |
| 主灯及光源池提前可见性，基线先跑 | 9.6045／10.3209 → 9.6106／10.3004 | 6.6836 → 6.6873 | 4.9263／5.2634 → 4.8934／5.1732 | 0.5924 → 0.5721 |
| 主灯及光源池提前可见性，候选先跑 | 9.8142／10.4632 → 9.5670／10.0936 | 6.8248 → 6.6520 | 4.8932／5.1528 → 4.8902／5.1722 | 0.5760 → 0.5689 |
| 三角形灯延后发光求值，基线先跑 | 9.7019／10.1786 → 9.6323／10.1202 | 6.7432 → 6.6999 | 5.0191／5.3811 → 4.9944／5.3187 | 0.6044 → 0.5922 |
| 三角形灯延后发光求值，候选先跑 | 9.5954／10.0444 → 9.6970／10.2011 | 6.6610 → 6.7364 | 4.8935／5.1569 → 4.9023／5.1651 | 0.5676 → 0.5715 |

同一工况所有线性末帧逐字节一致，设备显存读回均为 1647 MiB。第一档的有窗节省随顺序变动，空窗光学收益约 0.007–0.020 ms。第二档两个工况均无可重复的整帧收益。两档只保留隔离试验，生产着色器原样。原始数据分别在 `falcor-goal-optimize/optics-shadow-before-bsdf` 和 `falcor-goal-optimize/optics-deferred-emitter-texture`。空窗仍检查以避免只按有窗判断。本轮未测试 Vulkan 或重建开启。

## Falcor 开 NRD 后的灯边墙面与窗缝

复查灯桥镇的历史 Falcor DX12 混合原型回放。它在同一固定机位记录了 NRD 开启和关闭各四个连续 1080p 帧（192–195），可以检查短时闪动。使用随附 NRD 3.1，前景使用 REBLUR，带有效接收面引导的透射单独使用 RELAX。此次分析既有帧，未重新渲染 182 FPS 的对照版本。场景右灯与左灯采用下列各自独立的墙面区域，排除灯芯、窗框和书架边缘。显示亮度以 RGB8 按 Rec.709 权重求和。逐像素差与 16 × 16 块平均差都使用三对相邻帧的绝对值。块平均差用来观察多像素亮斑的波动。 [历史开关 NRD 回放](rough-glass-path-profile.md#灯桥镇-falcor-与-tileink-混合光追对照) · [Falcor 9.0 NRD 示例](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/scripts/PathTracerNRD.py) · [NVIDIA NRD](https://github.com/NVIDIA-RTX/NRD#interaction-with-primary-surface-replacements)

| 有窗区域（像素坐标，半开区间） | 逐像素平均帧差，关闭 → 开启 | 16 × 16 块帧差 P95，关闭 → 开启 |
| --- | ---: | ---: |
| 左灯旁墙，x319–399、y389–485 | 48.92 → 0.09 | 9.39 → 0.17 |
| 右灯旁墙，x1154–1202、y394–490 | 49.19 → 0.17 | 6.29 → 0.48 |
| 窗缝下方右墙，x1224–1352、y682–842 | 62.56 → 0.07 | 9.72 → 0.17 |
| 右侧窗缝，x1232–1424、y558–622 | 80.39 → 10.20 | 15.52 → 5.65 |

两盏灯旁的墙在短静止序列里基本稳定，空窗时两侧块帧差 P95 分别为 0.21、0.34 个色阶。NRD 有窗图仍有窗缝亮带和窗底蓝色颗粒，窗缝区域的时域变化也明显较大。左、右灯墙面开启 NRD 后的显示均值从 55.66、54.79 到 78.69、74.14，稳定性数据不能单独证明照度正确。这批图只覆盖室内窗前固定机位。此前单独红墙灯笼场景和相机运动未在 Falcor 的该序列验证。数值在本机回放目录 `falcor-goal-optimize/nrd-wall-check/wall-frame-deltas.json`。

### 窗前机位灯旁墙面的直射与降噪引导

复用上面的 Falcor 序列和同几何的 Tileink 原始回放，并用当前 Tileink 在两份捕获上重跑开启漫射和镜面 REBLUR 的四帧。Tileink 实载 DX12 Agility 620 与本机 NRD 4.18 桥 ABI 7，Falcor 为先前的 NRD 3.1。两边均原生 1080p，关闭 AA 与自动画质，相机和光源静止。最初选中的旧 DLL 导出 ABI 2，在启动前被检查拒绝。实际回放切换到 ABI 7，两个报告都确认漫射和镜面已启用 NRD。以下为 16 × 16 平均显示亮度帧差 P95，单位为 8 位色阶。四帧样本反映这个机位的短时波动。

| 区域 | Falcor 原始 → 降噪 | Tileink 原始 → 降噪 |
| --- | ---: | ---: |
| 有窗左灯墙 | 9.39 → 0.17 | 9.19 → 0.99 |
| 有窗右灯墙 | 6.29 → 0.48 | 10.26 → 1.46 |
| 空窗左灯墙 | 9.07 → 0.21 | 13.18 → 1.03 |
| 空窗右灯墙 | 7.42 → 0.34 | 10.11 → 0.69 |

隔离的合成读回写入基础光照、反射、剩余透射和主接收面原始 DI 的线性亮度。按相同块计算，有窗两面灯墙的总 RMS 分别为 0.001085 和 0.001563，扣除基础光照后为 0.000121 和 0.000183。剩余透射在两区为零。空窗两墙同样由基础光照主导。随后在同一组 NRD 输入保留几何引导、遮挡、原始采样和历史逻辑，分别只送直射或只送间接。16 帧诊断中只送直射基本保留墙面波动，移除漫射直射后两灯墙的绝对 RMS 下降约 68%–75%。这是信号消融，会改变均值，不作为画质候选。基线诊断与另一进程首帧有局部浮点差异，比较使用各自 16 帧的块统计。

空窗记录 48 帧主接收面最终 DI 网格灯样本的实际世界落点、可见性和漫射贡献。左、右墙的主要光源分别位于捕获局部格 `(15,14,3)` 与 `(15,14,7)` 的近灯。它们贡献各自墙面约 71% 和 68% 的网格灯直射能量，进入可见性查询后分别只有 43% 和 45% 可见，分别占该墙最亮 1% 样本的 99% 和 97%。最亮 1% 样本承担约 29% 和 33% 的网格灯直射。相邻帧都选中对应近灯时，约 32% 和 63% 的样本仍落在同一灯面位置，判定容差为 10⁻⁵ 局部世界单位。这说明近灯贡献既有长尾，也有时域相关性。记录由 Tileink 独立实现，首次插桩变量名 `point` 与 HLSL 修饰符冲突，改名后采集成功。上述统计不测无偏性，同地图另一个红墙灯笼有独立多帧面积积分对照。 [红墙灯笼直射均值](lumenfold-hybrid-noise.md#灯笼直射均值验证) · [Bitterli 等，2020，ReSTIR DI](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [Sawhney 等，2024，储样去相关](https://research.nvidia.com/labs/prl/publication/sawhney2024decorrelating/)

本地 Falcor 原型的前景漫射以胜出且可见的光源距离作 `hitT`，遮挡时保留 10000 的远距值，加上 GI 时不混合另一个距离。Tileink 的 [直接光](../../../src/shaders/hybrid/reservoir.hlsli) 对遮挡样本保存近挡物距离，[漫射打包](../../../src/shaders/hybrid/resolve.hlsli) 随后混合直接与间接距离。只切换这两个规则，保持送入 REBLUR 的 RGB 与实际遮挡原样，16 帧空窗左右墙 RMS 下降约 52% 和 44%，均值也低约 19%。有窗灯边有类似变暗。再拆开两个规则，空窗只改遮挡样本的距离，左右墙 RMS 降约 22% 和 24%，均值分别升 1.7% 和 2.9%；只停止混合 GI 距离，RMS 升约 5% 和 6%。局部引导确实解释部分差距，整套替换会损失亮度。当前证据仅覆盖固定机位，没有验证移动、阴影接触和其他场景，于是仅保留诊断。NRD 4.18 的 hit-distance 说明用于界定需要真实波瓣距离及接触尺度的生产验收。 [NVIDIA NRD 4.18.0，Noisy Inputs](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#noisy-inputs)

原始读回、图像和统计在 `falcor-goal-optimize/nrd-lantern-wall-compare`。本轮独立诊断未改生产默认，也没有重跑性能。

#### 修正被完全遮挡的网格灯引导

此实验已撤回。它的量化改善来自窗前两盏灯，用户报告的贴墙吊灯仍有明显闪斑。下方保留试验数据与不采用的原因，生产着色器恢复原来的距离处理。

恢复后重新跑过 Vulkan Release 的面灯接触阴影、窗后队列调度及 Lumenfold JNI 队列范围检查，均通过。安装到本机游戏实例的 DLL 也换回保留优化的版本。

基于上述单项对照，在 `94b54a25d` 加当前工作树上先尝试把 Beauty 合成漫射中完全被遮挡的网格灯样本距离标为无效。最终版继续携带遮挡距离。只有当前存在实际贡献的有限距离 GI 命中时，才用 GI 的距离描述合成波瓣。没有该命中时保留遮挡距离。沿用原有直射 RGB、采样权重、部分遮挡、独立直射视图、主光和折射输入。采用 Tileink 的原有信号布局独立实现，参考 NVIDIA NRD 4.18.0 的波瓣距离约定及上述本地 Falcor 原型的遮挡标记。 [NVIDIA NRD 4.18.0，Noisy Inputs](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#noisy-inputs)

第一版在 RTX 4090、DX12 Agility 620、NRD 4.18 ABI 7 上用灯桥镇同机位的有窗与空窗捕获，原生 1080p 固定画质，关闭 AA 和自动画质。按基线、候选、候选、基线顺序交叉测试，每轮最后 120 帧统计 GPU 帧时，性能测试不读回图像。两轮分别取均值后如下。

| 机位 | 平均 GPU 帧时 ms | P95 ms | 对应 FPS | 显存 MiB |
| --- | ---: | ---: | ---: | ---: |
| 有窗 | 11.9077 → 11.9051 | 11.9552 → 11.9604 | 84.0 → 84.0 | 约 2158 → 2158 |
| 空窗 | 6.3941 → 6.3949 | 6.4236 → 6.4266 | 156.4 → 156.4 | 约 2158 → 2158 |

第一版有窗的直接光阶段约 0.589 ms，未增加阴影射线。每轮另取 16 帧计算 16 × 16 块线性亮度波动 RMS。有窗左、右灯墙分别下降约 10% 和 30%，空窗分别下降约 17% 和 21%。这些灯墙的滤波后线性亮度均值增加约 2%–5%。透过玻璃的接缝下方波动基本持平。逐帧原始数据和散列归档在本机 `F:/tileink-lantern-review-20270102/dx12-verified-readbacks.zip` 与 `dx12-readback-manifest.json`。

第一版未采用。Vulkan NRD 的 `hybrid_area_light_keeps_contact_shadow_after_diffuse_filtering` 在软件遍历档检出半影内漏光，完全阴影线性值 0.4082，亮区 0.5215。同工作树去掉上述改动后检查通过。修正版也通过该检查。`hybrid_cutout_light_segments_reject_only_the_departure` 在第一版通过。现有 `near_mesh_light_occlusion` 用 Vulkan、REBLUR、原生 DLAA 和 ReSTIR GI 复测后，红墙与木台形状可辨，灯座投在木台上的暗影仍比 Cycles 浅。比较已存的旧混合 PNG，木台暗影裁区的显示亮度均值增加约 2 个色阶，台面亮区下降约 2 个色阶。连续 16 帧及 PNG 保存在同一归档目录下的 `tileink/artifact` 与 `tileink/tests`。

修正版与相同工作树的基线用 Vulkan 1.4.357、RTX 4090 驱动 621.47 和 NRD 4.18 ABI 7 回放。沿用上述两个原生 1080p 捕获，ReSTIR GI、漫射与镜面 REBLUR 生效，关闭 AA 和自动画质。两轮反序测试，每轮 193 帧内测最后 120 帧。表中显存为进程末帧的用量，FPS 为平均 GPU 帧时倒数。

| Vulkan | 平均 GPU 帧时 ms | P95 ms | 对应 FPS | 显存 MiB |
| --- | ---: | ---: | ---: | ---: |
| 有窗 | 16.1769 → 16.2090 | 16.2354 → 16.2717 | 61.82 → 61.69 | 2253 → 2253 |
| 空窗 | 7.6285 → 7.6387 | 7.6667 → 7.6817 | 131.09 → 130.91 | 2253 → 2253 |

另用独立进程读回连续 16 帧。有窗两面灯墙的 16 × 16 块亮度帧差 RMS 分别下降 14% 和 16%，空窗下降 17% 和 21%。这些区域的滤波后平均亮度增加 2%–5%。修正版继续保持原光照与阴影射线预算，近灯采样产生的剩余闪斑仍可见。性能与画质记录在 `F:/tileink-lantern-review-20270102/vulkan-*.log`、`final-wall-metrics.json`、`glass-*.png`、`open-*.png`。这轮未跑修正版 DX12 或客户端移动轨迹。

#### 灯桥镇贴墙吊灯的 Falcor 同机位预览

窗前两灯并非用户报告的目标。按用户退出时的存档机位 `(27.77, -45.99, 9.68)` 从灯桥镇副本导出场景、光源与相机。导出的首人称玩家模型携带 Tileink 的逐类射线可见性，glTF 转换未保留此标记，其头部挡住了 Falcor 相机。预览只移除本地玩家模型的 168 个三角形，场景其余 613080 个三角形均保留。修正了辅助脚本使用索引访问 Falcor `float3` 触发的弹窗。Mogwai 9.0 在 RTX 4090 上用 DX12 实时显示既有 Falcor 混合光追原型与 REBLUR。使用 Mogwai 的 Python 渲染图与连续帧抓取接口。 [NVIDIA Falcor 团队，Falcor 9.0 Python 脚本](https://github.com/NVIDIAGameWorks/Falcor/blob/9.0/docs/falcor-in-python.md)

原生 1920 × 1080，固定曝光，中心取样，72 帧预热后采 16 帧。同时读回 Falcor 的原始输出和 REBLUR 合成输出。16 × 16 块相邻帧显示亮度差 P95 在左木墙从 4.60 降到 0.15 个色阶，右木柱从 6.38 降到 0.51 个色阶。两区显示均值也改变，分别为 22.29 → 26.52 和 31.05 → 45.01。木墙上的明显闪斑在这段静止 Falcor 成片中很少见，灯链有残余颗粒。这个取样只对比了 Falcor 两个输出。当前没有在这个新机位把 Tileink 和 Falcor 的连续帧做同配置量化。本机记录在 `F:/tileink-lantern-review-20270102/falcor-lamp/lamp-live-frames`。

## 窗后接收面终点单独派发

先前 Bistro 只按相机入口任务区分玻璃与其他光学像素，两组仍在各自的着色器内完成末端漫射。此次切在真正命中窗后不透明漫射接收面之后，仅在原路径已结束、接收面属于开放界面后的原透射分支、没有共享照度链接和待处理侧路时入队。保存首个接收点的精确坐标、图元、法线、原透射吞吐、当前和先前的光照。第二个 RayGen 从同一终点、同一种子执行原有两段漫射与末端发光连接，把结果写回原透射像素。保留原加法顺序以及未入队分支。此拆分没有增加或减少完整路径、可见性或阴影查询预算。依据 Samuli Laine、Tero Karras、Timo Aila（2013）关于波前派发与活跃状态的研究，以及 Pharr、Jakob、Humphreys（2023）《PBRT 4e》的波前实现，独立调整 Tileink 的执行位置。本轮没有测硬件占用率或寄存器，不能将阶段加速全归到其中一项。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [PBRT 4e 波前](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation) · [Bistro 的入口分组](bistro-render-graph-timing.md#光学续追按任务分组与分支前缀)

基线仍是移除 GTAO 后的同一工作树。RTX 4090／621.47，实际 Agility 620，自动 DXC 1.8.2502.8。同一灯桥镇有窗、空窗 1080p 固定画质，NRD、抗锯齿和自动画质关闭。每次预热 72 帧，采 120 帧，两次反序。首档每条记录 144 字节，最多每像素一条；紧凑档先装入原漫射底色和第一顶点权重，每条 112 字节，容量上限 128 MiB，溢出的像素在原着色器完成全部工作。独立诊断的第 72 帧有窗尝试入队 1,255,891 项、空窗 111,344 项，容量均为 1,198,372 项。有窗时超额 57,519 项继续原路径，计数回放未纳入计时。首个隔离构建误用显示模式标志限制分流，未执行 GPU 计时即修正。

| DX12，基线 → 候选 | 有窗整帧平均／P95 ms | 有窗光学合计 ms | 空窗整帧平均／P95 ms | 显存 MiB |
| --- | ---: | ---: | ---: | ---: |
| 144 字节，基线先跑 | 9.6295／10.0198 → 7.1567／7.4906 | 6.6845 → 4.2568 | 4.9218／5.1599 → 4.9981／5.3340 | 1647 → 1932 |
| 144 字节，候选先跑 | 9.6372／10.0342 → 7.1066／7.3677 | 6.6915 → 4.2173 | 5.1894／5.4927 → 4.9897／5.3371 | 1647 → 1932 |
| 112 字节，基线先跑 | 9.6621／10.2420 → 7.1314／7.4516 | 6.6931 → 4.1895 | 4.9789／5.2777 → 4.8724／5.2193 | 1647 → 1775 |
| 112 字节，候选先跑 | 9.9039／10.4499 → 7.0932／7.4230 | 6.8969 → 4.1668 | 5.0162／5.3053 → 4.8609／5.1272 | 1647 → 1775 |

两个原型同工况的线性末帧和四张显示帧逐字节一致。有窗的主要收益落在光学域；紧凑档两个光学派发合计约 4.18 ms。紧凑档保留原始画质并把额外分配从 285 MiB 压到 128 MiB，作为正式候选。最初正式接入漏去第二派发不写的反射输出，DX12 拒绝提交；移除该绑定时又漏掉公共材质解码声明引用的接收面输入，补回输入后重新验证。原始记录在 `falcor-goal-optimize/optics-deferred-matte-queue` 与 `falcor-goal-optimize/optics-deferred-matte-compact-128m`。

正式接入的 DX12 有窗分别从 9.7404／10.2103 和 9.5985／9.9645 ms 降为 7.1312／7.4783 和 7.1039／7.4220 ms，光学两次派发合计约 4.18 ms。空窗分别为 4.9989／5.3094 → 4.9502／5.2849 和 4.9482／5.2705 → 4.9746／5.2777 ms。线性末帧和四张连续显示帧逐字节一致。Release 容量边界测试及 Clippy 通过。DX12 Agility 620 重跑 `glass_open_diffuse_bounce`、`vitrine_clear`、`omm_leaf_reflection`，三个原始 PNG 与上一版逐字节一致，32 个 OMM 三角形仍启用。原始帧及散列清单在 `falcor-goal-optimize/optics-deferred-matte-final-release`，两个隔离原型的重复帧按 SHA-256 验证后清理，保留各自时序。

开放 0–128 MiB 用户范围后的正确性对照固定 72 帧，核对 0、1、128 MiB 的线性末帧及四张显示帧。DX12 有窗与空窗分别逐字节一致。Vulkan 首次在三个工况检出不同像素，有窗 1 MiB 的末帧有 289 个像素与 0 MiB 不同，差异均为亮度损失，固定同档重复仍变化。改为每调用一次原子分配的隔离复测仍可重现，因此不足以将差异归到 Vulkan subgroup 重汇合。诊断中把原派发成功写入队列的像素标红，1 MiB 容量对应 9362 个像素，末帧这些像素仍保留标记。 [Khronos Vulkan 子组统一控制流](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_shader_subgroup_uniform_control_flow.html)

Vulkan 的第二次 RayGen 可以读到总计数、容量和首条记录，仍未覆盖所有入队像素。改为 Compute 消费同一队列后，有窗和空窗各测 1、128 MiB，四次标记诊断均无未写回任务。Vulkan 1 MiB 的四张显示帧在两个工况均与 0 MiB 逐字节一致，线性末帧逐通道最大差分别为 7.45 × 10⁻⁹ 和 9.32 × 10⁻⁹。128 MiB 在有窗、空窗末张显示帧分别有 10、6 个像素不同，逐通道 8 位平均绝对差为 0.0000643、0.00000482。GPU 输出与标记仍未证明这几个孤立像素的精确差异来源。DX12 保留两个 RayGen。两套后端分开构建，因为 Tileink Cargo 后端特性互斥。本轮 Vulkan 只验光路完成和输出，未用于性能对照。对照散列与 Lumenfold 编译记录在 `falcor-goal-optimize/optics-matte-user-correctness`。

Tileink 通过 `hybrid::Settings::rear_matte_queue_mib` 接受 0–128 MiB，默认 128 MiB。调整该值沿用当前画面的时域历史。Lumenfold 把滑块放在 F7 → 高级 → 反射与透射，设置也通过 JNI 传至渲染器。以前的游戏配置在没有该项时读默认值；JNI ABI 升为 28，既有字段索引和 v7 路径捕获格式保留。原生设置测试覆盖 0、1、64、128 及拒绝越界，Java 编译与中英文资源处理通过。

## ReSTIR GI 历史接收面读取

RTXDI 3.2 在供样选择和基本归一化阶段会重复请求历史表面。Tileink 生成候选时已经把有效接收面的深度和世界坐标写入历史银行，无效接收面写零深度。DX12 的分阶段重采样候选使用这份判定，直接读取历史表面的着色法线和材质标识，几何法线沿用各 G-Buffer 格式原来的读取位置。SDK 选择、权重计算、时间和空间校验及最终可见性全部按原流程执行。Falcor 原型使用不同的静态历史复用，不能直接等价套用。Tileink 只修改自身的桥接层，依据 Ouyang 等（2021）及 NVIDIA RTXDI 团队的 GI 表面接口区分接收面读取与复用。 [ReSTIR GI](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI 3.2 Shader API](https://github.com/NVIDIA-RTX/RTXDI/blob/v3.2.0/Doc/ShaderAPI-RestirGI.md)

使用上一节的 128 MiB 接入作为基线，工作树基于 `94b54a25d`，保持灯桥镇 1080p 固定画质、NRD、抗锯齿和自动画质关闭，两跳 ReSTIR GI、8 帧历史、1 个空间邻居和 12 像素范围。RTX 4090／621.47，DX12 Agility 620，自动 DXC 1.8.2502.8。各工况 72 帧预热，120 帧计时，按基线、候选、候选、基线的顺序交叉。没有增加阴影或最终连接查询，显存四次均为 1775 MiB。

| DX12，基线 → 候选 | 整帧平均／P95 ms | GI 候选平均 ms | GI 重采样平均 ms |
| --- | ---: | ---: | ---: |
| 有窗，基线先跑 | 7.1208／7.5520 → 7.0838／7.3667 | 0.5920 → 0.5918 | 0.3250 → 0.3097 |
| 有窗，候选先跑 | 7.0627／7.4220 → 7.0697／7.3431 | 0.5916 → 0.5901 | 0.3141 → 0.2969 |
| 空窗，基线先跑 | 4.9808／5.3033 → 4.7883／5.0545 | 1.8013 → 1.7649 | 0.6711 → 0.5741 |
| 空窗，候选先跑 | 4.8611／5.1282 → 4.8554／5.1814 | 1.7638 → 1.7920 | 0.6585 → 0.5754 |

空窗两轮均缩短重采样约 0.08–0.10 ms。有窗约省 0.02 ms 的重采样，整帧差小于两轮间的波动。两组的四张连续显示帧和线性末帧在各自全部运行间逐字节一致。原始 GPU 时间戳、散列清单和预览在 `falcor-goal-optimize/gi-resample-previous-receiver`。首次启动指向已有输出目录，宿主拒绝写入，未产生 GPU 计时。Vulkan 和软件后端继续走原表面读取。

保留 DX12 的读取优化。Release 快照复测 `glass_open_diffuse_bounce`、`glass_refracted_receiver_motion`、`omm_leaf_reflection`。三张 PNG 逐字节等于基线，仍使用 32 个 OMM 三角形。运动场景覆盖相机移动，实际游戏操作和 NRD 开启状态这轮未复测。快照和日志在 `falcor-goal-optimize/gi-resample-previous-receiver-release`。性能回放仅保留每个工况一组完整的逐字节相同帧，另保留所有运行的计时和散列清单。

## 同一光学任务的首段命中复用

Falcor 9.0 本地混合原型在分别估计主反射和透射之后，每条路径继续抽一个介质波瓣；Tileink 会拆开部分次级界面，从原始相机接收点重放子分支。同一主波瓣内的所有子分支在第一次查询后才可能分叉。隔离候选在命中的第一个界面能拆分时，保存完整精度的 `TiHit`，在同一次着色器调用内重用这一个确认命中。仍计算原射线方向、光锥、材质、介质、种子和后续查询；不改太阳、局部灯或真实反射。作用域限 DX12 硬件、带光源池的分支，色散和点程序保留原逻辑。与 Bistro 旧实验相比，本次不用每像素显存，也不跨派发持久化。依据 Samuli Laine、Tero Karras、Timo Aila（2013）的 GPU 执行分析、Louis Bavoil（NVIDIA，2025）的活跃状态分析及 Pharr、Jakob、Humphreys（2023）的波前状态传递，独立修改 Tileink。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [PBRT 4e 波前](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation) · [Bistro 命中复用](bistro-render-graph-timing.md#光学续追复用已确认命中)

基线为 `94b54a25d` 加已保留的工作树，包括窗后续追队列 128 MiB 和 GI 历史接收面读取。灯桥镇有窗、空窗各自 1080p 固定机位，RTX 4090／621.47、DX12 Agility 620，自动 DXC，NRD、抗锯齿和自动画质关闭。72 帧预热，120 帧计时，运行顺序基线、候选、候选、基线。两次脚本定位错把相同参数行当成唯一锚点，修正为绑定 `hy_follow_one` 后才开始构建，这两次没有 GPU 数据。

| DX12，基线 → 候选 | 整帧平均／P95 ms | 光学主派发平均 ms |
| --- | ---: | ---: |
| 有窗，基线先跑 | 6.9714／7.2745 → 6.9606／7.2622 | 3.1366 → 3.1233 |
| 有窗，候选先跑 | 7.0261／7.3370 → 7.0245／7.3626 | 3.1606 → 3.1576 |
| 空窗，基线先跑 | 4.7457／5.0156 → 4.7640／5.0381 | 0.3156 → 0.3196 |
| 空窗，候选先跑 | 4.8249／5.2091 → 4.8806／5.2296 | 0.3163 → 0.3194 |

两种工况的四张连续显示帧和线性末帧在各自四次运行间逐字节一致，设备显存均为 1775 MiB。后续核对发现灯桥镇日志没有 `Hybrid light proposals` 阶段，这个候选以 `HY_SAMPLES` 为前提，实际未启用。表中差值是基线波动，不能用来衡量命中复用。原始着色器、计时和散列清单在 `falcor-goal-optimize/optics-replay-first-hit`，重复帧按 SHA-256 核对后只保留每工况一组。

按这轮两次基线的平均值，Tileink 有窗 6.9988 ms（约 143 GPU FPS），空窗 4.7853 ms（约 209 GPU FPS）；前面同机位的 Falcor 混合原型为 5.4933 ms（182 FPS）和 4.2250 ms（237 FPS）。整帧差分别为 1.5054 ms 和 0.5603 ms。两套程序从空窗到有窗的帧时分别增加 2.2135 ms 和 1.2683 ms，差约 0.95 ms。Falcor 数字来自此前相同设置的回放，计时边界也略有不同。当前 Tileink 有窗光学主和窗后两个派发共约 4.12 ms。反弹数、独立的主灯与光源池阴影，以及几何端点规则仍有差别；旧消融不宜按毫秒直接加总估计当前差距。

## 玻璃光路中已排除的灯池分量

Tileink 的光学着色在反射光路已负责网格灯和天空时，原有 `hy_emitter_lobes` 排除对应的显式镜面估计。若本次又无任何漫射响应，仍可能先访问灯池并重放该零贡献连接。隔离候选沿用主灯和四维随机数推进，在全零漫射且反射分支已负责这类光源时，提前结束网格灯或天空的灯池求值。没有解析灯时直接跳过灯池，否则读取实际抽中的光源。局部灯分层版与球灯采样保持原路径，额外阴影查询为零。依据 Pharr、Jakob、Humphreys（2023）《PBRT 4e》与 NVIDIA RTXDI 3.2 的显式采光和可见性分工，独立修改 Tileink，光能分配采用原估计器。 [PBRT 4e](https://www.pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [NVIDIA RTXDI 3.2](https://github.com/NVIDIA-RTX/RTXDI/blob/v3.2.0/Doc/Integration.md)

使用上一节同一基线、硬件、1080p 固定画质、DX12 Agility 620 和自动 DXC。各 72 帧预热加 120 帧，顺序基线、候选、候选、基线。

| DX12，基线 → 候选 | 整帧平均／P95 ms | 主光学派发平均 ms |
| --- | ---: | ---: |
| 有窗，基线先跑 | 7.0503／7.3124 → 7.0540／7.3062 | 3.1697 → 3.1712 |
| 有窗，候选先跑 | 7.0365／7.3236 → 7.1248／7.4168 | 3.1710 → 3.2311 |
| 空窗，基线先跑 | 4.8072／5.0432 → 4.8233／5.1497 | 0.3160 → 0.3150 |
| 空窗，候选先跑 | 4.9137／5.2132 → 4.8295／5.1917 | 0.3164 → 0.3160 |

两个工况的线性末帧和四张连续显示帧分别逐字节一致，显存均为 1775 MiB。回看阶段日志确认两个工况都没有灯池预生成阶段，因此这版分支未启用，数据只反映基线波动。下一版改用本场景实际启用的直接选灯入口。数据与校验清单位于 `falcor-goal-optimize/optics-zero-lobe-emitter`。

另试在灯池原有的两个天空数据面存放正值网格灯样本的覆盖率与贴图发光结果。采样的接收点仍按自己的位置计算方向、方向 PDF 和阴影。Falcor 9.0 的 LightTileRIS 将灯面采样值与接收面求值分开，作为设计对照。Tileink 独立复用已有纹理布局，未采用额外灯表或外部着色器代码。DX12 隔离构建成功，但灯桥镇的同机位回放未启用这条路径，两组的四张显示帧和线性末帧与基线逐字节一致。没有在实际启用灯池的场景验证画质或性能，候选只留在 `falcor-goal-optimize/pool-prepared-emissive-texel`。 [Falcor LightTileRISHelper](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/PathTracer/LightTileRISHelper.slang#L67)

### 直接选灯入口的零贡献跳过

随后改走灯桥镇实际使用的不预生成灯池的次级采样入口。沿用同样的波瓣排除，保留原选灯、灯面随机数进位和解析灯。如果本次无解析灯且调用不使用特定发光或残余分布，可在抽灯前结束；否则判定抽到的光源是否属于解析灯前缀。方案只作用于 DX12 光学着色器，保持二次阴影与完整路径预算。

| DX12，基线 → 候选 | 整帧平均／P95 ms | 主光学派发平均 ms |
| --- | ---: | ---: |
| 有窗，基线先跑 | 7.0693／7.4066 → 7.1458／7.4578 | 3.1778 → 3.2447 |
| 有窗，候选先跑 | 7.1119／7.4752 → 7.2224／7.5899 | 3.2042 → 3.2817 |
| 空窗，基线先跑 | 4.8382／5.2060 → 4.9232／5.2736 | 0.3179 → 0.3213 |
| 空窗，候选先跑 | 4.8002／5.0606 → 4.9309／5.2460 | 0.3155 → 0.3189 |

有窗主光学两轮均多 0.067–0.078 ms，空窗整帧也回退。各工况的线性末帧和四张连续显示帧分别逐字节相同，显存仍为 1775 MiB。候选未进入渲染器，原始结果在 `falcor-goal-optimize/optics-direct-zero-lobe`。重复帧按散列核对后清理，计时和校验清单保留。未测计数器，无法区分控制流、寄存器和实际分支触发率对回退的贡献。

编译了允许不用灯池的首段命中复用候选 `optics-direct-replay-first-hit` 后，核对回放使用地形材质表，两种有折射率的材质均标记为开放界面。Tileink 只在材质表含闭合体积时为此光学派发启用 `HY_ENCLOSED`。它是候选所需的 `HY_SPLIT_GLASS` 前提，因此这版在灯桥镇也不会运行。没有开始计时。灯桥镇的实际开销应继续从开放界面的原路径及其命中后的有效选灯、阴影和漫射续追查起。 [光学派发类型](../../../src/native/scene3d/sampling/scene/hybrid/frame.rs) · [分叉条件](../../../src/shaders/hybrid/optics.hlsli)

## 窗后阴影遍历

仍以 `4e944f8aa` 和本报告上一节的 1080p DX12 配置为准。灯桥镇的透射材质在捕获中全部为开放界面。对通往面灯的直线可见性查询，普通表面按覆盖率挡光，能够保持方向并且带色透射的薄片才需要额外的材质求值。Tileink 独立利用已求值材质表和宿主点程序契约，证明不会遇到后一类表面时复用现有的普通可见性查询。只在 DX12 窗后接收面派发开启，保持端点、裁切和有限厚度表面的折射。存在可编程材质、闭合的透射行或未声明约束的点程序时继续用原光路。未增加阴影查询或完整路径。依据 Microsoft 的 DXR 区间与首命中规则、NVIDIA 的遍历建议及 PBRT 的薄片透射模型。 [DXR 1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html) · [Juha Sjoholm，2022](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Pharr、Jakob、Humphreys，2023](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF#ThinDielectricBSDF)

| 最终交错复测 | 基线整帧平均／P95 ms | 普通可见性整帧平均／P95 ms | 窗后派发平均 ms |
| --- | ---: | ---: | ---: |
| 有窗，第 1 轮 | 12.2603／12.7519 | 11.5531／12.1047 | 5.1158 → 4.3437 |
| 有窗，第 2 轮 | 12.2398／12.7304 | 11.5828／12.1334 | 5.1013 → 4.3298 |
| 空窗，第 1 轮 | 6.5331／6.7901 | 6.4503／6.6898 | 0.4771 → 0.3946 |
| 空窗，第 2 轮 | 6.5312／6.7850 | 6.4455／6.7031 | 0.4688 → 0.3930 |

显存由 2158 MiB 到 2016–2017 MiB。没有细分驱动内存，不能把差值归因于某种缓冲区。有窗显示读回的 RGB8 通道平均绝对差为 0.011–0.014 级，P99 为 1 级；空窗为 0.0025–0.0031 级，P99 为 0。另将仅有二值覆盖的间接阴影也改用提前退出，两轮整帧分别为 11.6248／12.0668 和 11.5194／11.9634 ms，普通可见性预试分别为 11.5731／12.1938 和 11.5823／12.0443 ms。联合变体收益未稳定超过简单方案，因此仅保留后者。原始日志在 `F:/tileink-lantern-review-20270102/rear-shadow-20270102`。

DX12 单线程 ReSTIR GI 快照 `glass_transmission_receiver_layers`、`glass_refracted_receiver_motion`、`glass_open_diffuse_bounce` 成功，优化前后 PNG 逐像素一致。三个场景分别检查薄片、未声明约束的点程序、无点程序的开放界面，灯桥镇覆盖已声明约束的点程序。隔离目录的旧测试列表缺少第三例，第一次选择场景失败；用当前仓库的测试源码重新构建后完整通过。Lumenfold 原生 `cargo check --release` 通过。未测 Vulkan 成片，改动条件仅覆盖 DX12。

## 折射底色引导与纹理颗粒

沿用 `4e944f8aa` 加已验证的窗后阴影可见性优化、RTX 4090／621.47、DX12 Agility 620、自动 DXC 1.8.2502.8。原生 1920 × 1080、固定曝光、两次 ReSTIR GI 漫射反弹、六次光学事件、粗糙度上限 0.80，开启 NRD，关闭抗锯齿和自动画质。各轮 73 帧预热、120 帧计时。采样结束后，用左书架的 `[298,537) × [618,785)` 裁区独立抓 12 帧。参照 Alexey Panteleev（NVIDIA，2020）的折射主表面替换，以及 Bokšanský、Crassin、Akenine-Möller（2021）的折射纹理足迹。NRD 4.18 的资料约束信号拆分。PBRT 第四版的图像贴图和 Pharr 等（2024）的着色后纹理滤波解释为什么仅滤底色会改变结果。Tileink 独立实现以下引导，未调用额外光线查询，未更改采样、遮挡、玻璃前反射或 NRD 参数。 [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [折射光线锥](https://research.nvidia.com/publication/2021-08_refraction-ray-cones-texture-level-detail) · [NRD 4.18](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#material-demodulation) · [PBRT 图像贴图](https://pbr-book.org/4ed/Textures_and_Materials/Image_Texture#ImageMapFiltering) · [Pharr 等](https://research.nvidia.com/labs/rtr/publication/pharr2024stochtex/)

窗前的随机反射和穿过玻璃的实际折射保持同一采样。点纹理窗后重建另外解析传播折射中心方向，只借用已命中的各玻璃面继续传播。中心线投影落在真实接收三角形时，从同一三角形的对应纹素计算底色引导；着色仍用原随机命中并将原采样辐亮度除以该引导，然后由原合成乘回。中心线落到三角形外或实际发生内部反射时回退到原有底色。重建仍有近似，灯桥镇裁区的平均显示亮度上升约 5 个 8 位亮度级。相隔 8 像素的平均 RGB 通道差为 22.71 → 26.39，书脊可辨。代码未将折射当做理想透明，也未开启新滤波器。 [后接收面源码](../../../src/shaders/hybrid/transmission_receivers.hlsli)

| 有窗候选 | GPU 平均 ms，两轮 | GPU P95 ms，两轮 | 窗后派发平均 ms，两轮 | 书架 12 帧相邻亮度差，平均 / P95 |
| --- | ---: | ---: | ---: | ---: |
| 原逐帧底色 | 11.6730 / 11.5390 | 12.2573 / 12.0750 | 4.3840 / 4.3377 | 8.73 / 54.50 |
| 折射中心底色 | 11.7110 / 11.8524 | 12.3095 / 12.3525 | 4.5246 / 4.5524 | 1.68 / 3.58–3.71 |
| 覆盖过滤 | 11.8765 / 11.9002 | 12.3689 / 12.3996 | 4.5707 / 4.6070 | 7.60 / 32.84 |
| 省首个面投影及一次等价向量项 | 11.7639 / 11.9281 | 12.3505 / 12.6126 | 4.5312 / 4.6235 | 1.68 / 3.66 |

中心底色的显存读回 2016–2017 MiB，原档 2017 MiB。空窗单次复测 6.5451／6.8516 → 6.6469／7.0011 ms，空窗画面仍有外侧玻璃。覆盖版第一轮误以发光强度为零作为过滤条件，默认强度为 1 使书架未启用，结果 8.73；按实际发光颜色修正条件后如表。仅允许首面开放界面投影的候选仍为 8.73。扩展到同一个三角形的 UV 包围盒外推只能把残余降到 1.47，且缺少相邻几何证明，因此未采用。计算简化相对中心底色的交错复测（11.7511 和 11.7074 ms）没有收益。前两项计时的台阶与变体无关的部分未做硬件计数，不将差值外推到其他显卡。残差诊断显示，约 6.0% 的相邻像素对有至少一帧没通过中心投影，其亮度差占总残差约 64%。投影两帧均有效时平均变化 0.64 级，仍包含光照和折射边缘变化。现有测量不支持 99% 的书架颗粒降幅。原始计时和诊断在 `F:/tileink-lantern-review-20270102/rear-coverage-20270102`。

新增 `glass_receiver_point_texture`，一半色条隔着清玻璃、一半敞开，沿水平相机轨迹推进。Blender 5.3.1 / OptiX / OIDN 在 RTX 4090 烘焙一次 1920 × 1080、8192 SPP 参考。DX12 和 Vulkan 各跑修前、修后，以及 `glass_refracted_receiver_motion`、`glass_transmission_receiver_layers`。相邻旧场景在各自后端的修前和修后 PNG 逐像素一致。新场景条纹边缘在玻璃后更稳定，固定 Cycles 参考仍复用。 [3D 快照](../../../tests/transport_quality/glass_receiver_point_texture)

## 当前安装版混合光追帧时对照

用灯桥镇固定机位的有窗和空窗采集建立新的性能基线。空窗移除了正面的窗，仍保留侧面玻璃。两边在 RTX 4090／621.47 上离屏运行 DX12 混合光追，原生 1920 × 1080，关闭抗锯齿和自动画质。Tileink 从游戏已安装版对应的 `31614a476` 构建独立回放，核对已安装 DLL 和关键源码哈希。实载 Agility 620，自动选择 DXC，环境可用版本 1.8.2502.8。首轮回放宿主缺少 D3D12 延迟加载链接，检测到系统 616 后退出。补齐宿主链接后重跑全部工况。Falcor 仍为本文开头的 9.0 混合光追原型，保留已验证的玻璃导入与着色补丁，使用随附 Agility 717 和 Slang。

Tileink 使用 5 个 ReSTIR DI 候选、两次漫射 GI 反弹、光学上限 6、反射粗糙度上限 0.80，开启 NRD 时使用 4.18 REBLUR。Falcor 使用 RTXDI 的 4 个局部、1 个无限、1 个环境候选，搭配原型的漫射 GI。随附 NRD 3.1 使用前景 REBLUR 和窗后 RELAX，NRD 开关同时切换 GBufferRT 与 VBufferRT。两边共享场景、视角和测试条件，各自的 GI、光学与降噪实现有差异。有窗和空窗分别包含 614,316 和 613,418 个实例化三角形。

每档预热 72–73 帧后计时 120 帧。Tileink 取每帧 GPU 提交时长之和，Falcor 取 Mogwai 的 `onFrameRender` GPU 时间，均包含成片输出。GPU FPS 为 1000 除以平均帧时，P95 取 120 个样本中的第 114 小值。

| 工况 | Tileink 平均／P95 ms | Falcor 平均／P95 ms | GPU FPS，Tileink／Falcor |
| --- | ---: | ---: | ---: |
| NRD 开，有窗 | 12.5531／13.0519 | 8.4432／8.7972 | 79.7／118.4 |
| NRD 开，空窗 | 6.5475／6.7983 | 5.8406／6.0908 | 152.7／171.2 |
| NRD 关，有窗 | 6.9593／7.2622 | 6.7345／7.1608 | 143.7／148.5 |
| NRD 关，空窗 | 4.9007／5.3545 | 4.3012／4.6295 | 204.1／232.5 |

有窗时开启 NRD 的整条成片路径，Tileink 增加 5.59 ms，Falcor 增加 1.71 ms。Tileink 的窗后接收面阶段在有窗／空窗分别用 5.4387／0.4786 ms。有窗的两路滤波 GPU 时间合计 1.0857 ms，另有漫射信号打包 0.1566 ms。关 NRD 时使用不同的光学任务分配，包括 0.9601 ms 的延后着色。Falcor 有窗的前景／窗后 NRD 分别为 1.0164／0.6335 ms，最终着色与光学融合区间为 4.9660 ms。当前最大的 Tileink 阶段是窗后接收面追踪与着色。

Tileink 设备显存读回为 NRD 开 2161 MiB、关 1775 MiB，两种窗工况结果相同。Falcor 未采集同口径的设备显存。未测窗口呈现、移动或 Vulkan。源码校验、完整阶段计时、120 帧样本及末帧在 `F:/tileink-lantern-review-20270102/tileink-falcor-installed-31614-20270102`。本轮未改生产渲染器。

## 开启 NRD 时单独派发窗后漫射续追

Falcor 9.0 本地混合原型在 `FinalShading.cs.slang` 的 `hybridOpticalLobe` 命中不透明接收面时调用 `hybridSecondaryDirect`，随后由 `hybridContinuation` 追加一次漫射求交和次级直射。Tileink 的 `hy_shade_transmission_receiver` 原本把玻璃界面遍历、接收面直射和最多两段普通漫射续追都放在同一个 RayGen。此前两边做过反向消融，Falcor 增加第二段约多 2 ms，Tileink 缩短为一段会少算原来的间接光。基线中带引导的透射没有使用关闭 NRD 时已验证有效的窗后漫射队列。 [Falcor 回放入口](../../../tests/falcor/lumenfold_hybrid_dx12.py) · [Tileink 窗后着色](../../../src/shaders/hybrid/transmission_receivers.hlsli) · [反向消融](rough-glass-path-profile.md#falcor-混合管线的窗后续追和三角形灯采样)

参考 Laine、Karras、Aila（2013）和 Pharr、Jakob、Humphreys（2023）按光路阶段分派，Tileink 将普通漫射续追从带 NRD 引导的折射 RayGen 拆到第二个 RayGen。生产者保留原透射吞吐、真实接收点、直射、材质解调因子、虚像深度、法线及运动。消费者沿用同一光照提议、随机序列、遮挡查询、反弹上限及加权合成，完成后才打包到 REBLUR。按 NVIDIA NRD 4.18 文档与 Panteleev（2020）保留窗后接收面引导与窗前反射的分工。队列复用 112 字节记录及 0–128 MiB 设置。容量不足的像素继续在原派发执行同一光路。该变体用于固定预算、无色散的开放场景 DX12 RayGen 与 ReSTIR GI，闭合介质、窗后预算自适应、其他 GI 和 Vulkan 沿用其原有调度。仅改变 Tileink 自身的工作分配，未移植 Falcor 着色器代码。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [PBRT 4e](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation) · [NRD 4.18](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)

基于 `bd4bdeafc`，沿用灯桥镇机位和 RTX 4090／621.47，实际 DX12 Agility 620，自动 DXC。原生 1080p、NRD 开，关闭抗锯齿和自动画质，两次漫射 GI、六次光学事件、粗糙度上限 0.80。以同一构建的 0 MiB 保留原调度，128 MiB 启用分离，按基线／候选／候选／基线完成有窗两轮。每档预热 73 帧后计 120 帧。第一次构建缺少新字段初始化，补全后着色器及八帧冒烟通过。冒烟含冷启动，排除在计时表外。

| DX12 NRD | 整帧平均／P95 ms | 接收面与分离的续追合计 ms | Tileink 显存 MiB |
| --- | ---: | ---: | ---: |
| 有窗 0 MiB，第一轮 | 11.8148／12.3720 | 4.5267 | 2016 |
| 有窗 128 MiB，第一轮 | 9.7425／10.2533 | 2.4896 | 2145 |
| 有窗 128 MiB，反序 | 9.8011／10.2892 | 2.5086 | 2145 |
| 有窗 0 MiB，反序 | 11.7143／12.3105 | 4.5314 | 2017 |
| 空窗 0 MiB | 6.5289／6.7533 | 0.4059 | 2017 |
| 空窗 128 MiB | 6.5637／6.8342 | 0.3733 | 2145 |
| 有窗 1 MiB，过量回退 | 11.8424／12.2941 | 4.6048 | 2018 |

有窗两轮整帧均值省 1.99 ms，等效 GPU 帧率 85.0 → 102.3 FPS。此前同机位 Falcor 为 118.4 FPS（8.4432 ms），实现、运行库与计时边界沿用上节记录。空窗仍含侧面玻璃，帧时多 0.035 ms。两档有窗末帧的 RGB8 通道平均绝对差为 0.031 级，P99 为 1 级，线性 RGB 均值 0.368544 → 0.368541。两轮同档显示帧本身也有 0.005–0.007 级差异。对照图中的灯、书脊、窗后照度与玻璃倒影保持可辨。独立光线计数未启用，任务拆分保留原有估计和查询，不能从毫秒反推发射数或硬件占用率。数据及候选源文件快照在 `F:/tileink-lantern-review-20270102/rear-guided-split-20270102`。

1 MiB 有窗工况与 0 MiB 的 RGB8 通道平均绝对差为 0.0055 级，P99 为 0。Release Clippy 通过，保留 22 条已有警告。DXIL 和 SPIR-V 的窗后着色器编译检查通过。DX12 开启 NRD + DLAA，将 0 与 128 MiB 配对复测 `glass_open_diffuse_bounce`、`glass_refracted_receiver_motion`、`glass_transmission_receiver_layers`，三组 PNG 分别逐字节一致。相同的区块明暗和窄灯边与 Cycles 参考的差异在两档都可见。Vulkan 的 `glass_open_diffuse_bounce` 原始和 NRD + DLAA 两档均通过，用于检查共用队列与透射信号的出图，未计 Vulkan 性能。继续使用现有的 Cycles 8192 SPP 参考图。

## 窗后求交和材质读取的现有特化

基线 `ae102365e`。沿用上节灯桥镇原机位、RTX 4090／621.47、实际加载 DX12 Agility 620 与自动 DXC、原生 1080p、NRD、128 MiB 队列、两次漫射反弹、六次光学事件、粗糙度上限 0.80，关闭 AA 和自动画质。同一工况预热 73 帧，计时 120 帧。有窗两轮反序，空窗各跑一轮。只用各轮同构建的基线衡量收益。本轮基线快于前次会话。

先按 Laine、Karras、Aila（2013）与 Bavoil（2025）的着色器分组思路，验证能否把透射已重建的玻璃像素交给独立反射 RayGen。两个派发扫描同一光学队列，按真实接收面标记划分任务，反射用原微表面和随机序列。保持现有场景的方向、几何、遮挡与完整光路。独立反射阶段约 1.31 ms，剩余光学约 1.67 ms，合计比原派发约多 0.51 ms。有窗两轮整帧平均／P95 为 9.2893／9.3286 → 9.8135／9.8529 ms、9.2921／9.3307 → 9.7969／9.8396 ms。空窗为 6.3094／6.3437 → 6.3315／6.3949 ms，显存 2145 → 2149 MiB。有窗末帧 RGB8 平均通道差 0.0097 级，P99 为 0。候选保留在隔离回放。 [Laine 等](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)

第二项将光学与 ReSTIR GI 已有的纯平移几何和材质行范围校验接到窗后接收面及漫射续追。宿主验证刚性几何只用平移后，边向量无需走一般仿射变换。验证实例材质行都在表内后，省掉每次命中读取表长的分支。两项各自沿用既有的资格证明和回退。没有新增或移除阴影查询、可见性查询或反弹，NRD 引导不变。参考 PBRT 4e 的几何变换、Microsoft DXR 1.52 的命中属性以及 Sjoholm（NVIDIA，2022）的遍历和着色器建议，复用 Tileink 自有代码。 [已有特化](rough-glass-path-profile.md#混合续追的共用阴影循环与纯平移特化) · [PBRT 4e](https://pbr-book.org/4ed/Geometry_and_Transformations/Applying_Transformations) · [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html) · [Sjoholm](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)

| DX12 NRD | GPU 平均／P95 ms | 窗后接收面加续追 ms |
| --- | ---: | ---: |
| 有窗，第一轮 | 9.3020／9.3440 → 9.0576／9.0972 | 2.4031 → 2.1492 |
| 有窗，反序 | 9.2858／9.3235 → 9.0539／9.0880 | 2.3979 → 2.1522 |
| 空窗 | 6.3197／6.3498 → 6.2947／6.3263 | 0.3701 → 0.3511 |

窗后两段计时合计少 0.250 ms，整帧平均少 0.238 ms，GPU FPS 107.6 → 110.4，显存均为 2145 MiB。有窗／空窗末帧 RGB8 平均绝对通道差 0.0058／0.0063 级，P99 均为 0。有窗线性 RGB 均值 0.368539 → 0.368538。未测硬件计数器，不能将差值在矩阵与材质行两个特化之间分账。报告、隔离源码和末帧读回在 `F:/tileink-lantern-review-20270102/guided-reflection-20270102`。

清除隔离试验的开关及独立反射派发后，正式候选同一有窗工况复跑为平均／P95 9.0741／9.1228 ms，设备报告 2146 MiB。正式候选和测试基线的整图 RGB8 平均通道差 0.0051 级，P99 为 0。Release Clippy 保留 22 条既有警告，DXIL 与 SPIR-V 接收面着色器编译检查通过。以已推送 128 MiB 版为对照，DX12 NRD + DLAA 的 `glass_open_diffuse_bounce`、`glass_refracted_receiver_motion` 和 `glass_transmission_receiver_layers` 三张快照逐字节一致，继续使用各场景的 Cycles 参考。Vulkan 运行时沿用原特化资格，本轮未重新计时或输出 Vulkan 快照。

## 白墙方块和镜中叶片投影

DX12 Agility 620、RTX 4090、1920 × 1080、ReSTIR GI、快照默认机位和光学事件上限 6。以 `57ce6f163` 为基线，反射排队优化前后的两张 NRD + DLAA PNG 分别逐字节一致。与原 Cycles 8192 SPP 对照，白墙的反弹光有矩形台阶，镜中叶片在背板上的投影消失。快照测试验证出图和功能启用，未验证这两处画质。关闭重建时镜中有投影，白墙的窗后反弹光有明显方差；仅启用 DLAA 没有两处异常；仅启用 NRD 已复现两处。OMM 和普通 Alpha 裁切输出都保留叶片孔洞，同样复现阴影丢失。首次诊断漏设 RTXDI Include、随后使用了不能激活 NRD 的旧桥，两个测试按报告失败。重跑使用本机 RTXDI 头文件与 ABI 7 桥。

保留 NRD + DLAA，仅在隔离版本绕过 `hy_follow_one` 里将接收面的直射辐照度和间接光写入世界空间格子并回读平均的分支。镜中叶片的背板投影恢复，说明点灯的逐点可见性在送进 REBLUR 前已被格子平均。窗后白墙的矩形消失，但同侧的红色反弹也几乎全黑。这个单方向光场景不启动漫射 NRD，因而没有后接收面分流；原始路径的逐点漫射续追又受 `HY_REUSE_SLOTS==0` 限制。NRD 模式仍分配格子时，只跳过写入会让这个场景失去窗后反弹路径。试验已还原，未改生产逻辑或测性能。图及日志在 `F:/tileink-lantern-review-20270102/optical-lobes-20270102`。依据 NVIDIA RTX 团队 NRD 4.18 的输入协议与 Alexey Panteleev（NVIDIA，2020）的主表面替换，区分接收点着色、引导和滤波。 [NRD 4.18](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements-psrs) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)

### 保留逐点可见性和窗后漫射

光学接收面的亮度输入仍包含原有的直接照明估计。请求用于格子复用的单位反射率辐照度时，排除半径为零的主方向灯，以及光源采样密度为零的点灯等离散光源。它们的阴影可见性在各自原始接收点上保留。天空、面光和原有的间接光统计继续复用，光源提议、权重、可见性查询与随机尺寸沿用。通过开放折射界面并在 NRD 接收面分流之外到达漫射接收点时，使用已有的逐点漫射续追。这个分支按实际光路选择，与场景是否分配格子无关。参考 Pharr、Jakob、Humphreys（2023）对表面顶点直接光和续追估计的分解，及 NVIDIA 的实际接收点着色约定，沿用 Tileink 已有估计器。 [PBRT 4e](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [NRD 4.18](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements-psrs) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)

在 DX12 与 Vulkan 的 NRD + DLAA 快照里，白墙的矩形台阶消失，红色间接光保留，镜中背板的阴影恢复。两端都实际使用 32 个 OMM 三角形。与固定的 Cycles 8192 SPP 参考相比，DX12 全图 RGB8 平均绝对通道差由 3.6702 降至 2.8995（白墙），由 5.0853 降至 1.8578（叶片）。Vulkan 分别为 3.6775 → 2.8995 和 5.0855 → 1.8579。白墙仍能看到弱颗粒和亮度差。参考图沿用已有文件。

在独立低层测试中启用 NRD 路径，用 SDK 的分屏模式检查滤波前的亮度。修复前，同一格子里的镜中亮区和阴影都为 0.53027，窗后靠近和远离红地板的白墙采样都为 0.19323，两项均失败。使用修复后，DX12 和 Vulkan 的两条测试均通过，原有 DX12 镜面辐照度复用的均值与方差测试也通过。Release 格式检查与 Clippy 通过。Clippy 保留 22 条库警告和一条测试模块位置警告，均来自未修改的代码。首轮运行将物理显卡筛选误填为 `1`，初始化失败，移除筛选后重跑。

相邻的 `vitrine_clear` 与 `glass_refracted_receiver_motion` 在 DX12 同配置前后 PNG 分别逐字节一致。Vulkan 重跑了两例，并检查了与 Cycles 的对照。`glass_open_diffuse_bounce` 和 `omm_leaf_reflection` 的双后端结果随用例保存，叶片同时保存普通 Alpha 裁切对照。

灯桥镇有窗回放沿用 1080p、ReSTIR DI 五候选、ReSTIR GI 两段、最多六次光学事件、反射粗糙度上限 0.80、128 MiB、漫射和镜面 REBLUR。关闭 AA 和自适应画质。两版采用相同的本地反射排队优化作为共用基线，实际加载 DX12 Agility 620，分别指定 DXC 1.8.2502 与续追编译器 1.9.2609。RTX 4090 上每轮预热 73 帧，计时 120 帧，第二轮倒序。

| 灯桥镇 DX12 | GPU 平均／P95 ms，第一轮 | GPU 平均／P95 ms，反序 | 主光学平均 ms，两轮 |
| --- | ---: | ---: | ---: |
| 修复前 | 9.5017／9.9369 | 9.3388／9.6829 | 2.6466／2.6304 |
| 修复后 | 9.7637／10.2113 | 10.1824／10.7633 | 2.9458／3.1117 |

两轮 GPU 平均 9.4203 → 9.9731 ms，约 106.2 → 100.3 GPU FPS，两轮 P95 的均值 9.8099 → 10.4873 ms。单轮增量 0.26–0.84 ms，其中主光学阶段增加 0.30–0.48 ms。恢复逐点续追的工作量与未进入接收面分流的像素有关，本轮未计射线条数。两版显存均为 2145 MiB。显示末帧 RGB8 平均绝对通道差为 0.1034 和 0.1153 级，P99 都是 2 级。Vulkan 验证画质，未测帧时。计时表和原始画面在 `F:/tileink-lantern-review-20270102/optical-lobes-20270102` 的 `receiver-town-*` 路径。
