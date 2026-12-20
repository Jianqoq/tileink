# 风动森林的单次光追调度与 SER

在风动森林短测中，Vulkan 把 Hybrid 光照合成一次光追调度后节省了 1.505 ms，帧末观测显存少了 27.3 MiB。DX12 保留 Local 计算队列。两端的正式版本均未保留 HitObject 和 SER。

后续的[光线遍历和材质着色对照](hybrid-traversal.md)沿用这里的正式版本作为基线，同时复核了 RR 对柱面阴影边缘的影响。[后续的光照调度](hybrid-cutout-scheduling.md)把 Vulkan 融合执行扩展到 RAW 和 NRD，并调整了 DX12 的路径队列。

## 交付版本

基线为 `be42584c`。在 Windows、RTX 4090、NVIDIA 621.47、DX12 Agility SDK 1.620.1 上，重放 [Maple-Court 风动森林](hybrid-filtered-local.md) 的 20 帧 Blender 输入，316 个实例。原生 1920 × 1080，Hybrid Deferred，用户请求 Local，RR F，1 SPP，6 次反弹。保留叶片裁剪和漫透射、阴影、反射、间接光与两组运动矢量。关闭轮盘、缓存、引导、ReSTIR、超分和插帧。

| 后端及版本 | 平均 ms | P95 ms | 渲染 FPS | Hybrid 光照 ms | 滤镜 ms | 帧末显存 MiB |
|---|---:|---:|---:|---:|---:|---:|
| DX12 原 Local | 11.344 | 11.706 | 88.2 | 7.286 | 2.327 | 1195.7 |
| DX12 正式版 | 11.402 | 11.691 | 87.7 | 7.329 | 2.346 | 1195.7 |
| Vulkan 原 Local | 13.726 | 14.136 | 72.9 | 9.679 | 2.335 | 1275.4 |
| Vulkan 正式版 | 12.220 | 12.521 | 81.8 | 8.136 | 2.366 | 1248.1 |

Vulkan 的 19 个配对帧全部缩短，吞吐提高 12.3%。DX12 平均多 0.058 ms，配对差值的样本标准差为 0.190 ms，未观察到明确收益。两端平均帧时差从 2.382 ms 缩至 0.818 ms。120 FPS 需要 8.333 ms，当前 DX12 和 Vulkan 还需分别节省约 3.07 和 3.89 ms。

[分组数据](hybrid-ser.csv) 中 `release` 为正式对比。每个版本先预热 20 帧，第二遍统计第 1 至 19 帧。相邻帧交换版本执行顺序，同一时刻只有一个工作进程在渲染。两遍都从历史索引零开始，中途不重置。计时版只回读第一遍第 1、10 帧和第二遍第 20 帧。与[上轮](hybrid-rr-surface.md)一致，采用 [Blender 工作进程](../../examples/reference_trace/blender.rs) 的 `render_ms`，含 GPU 完成等待，排除 Blender 求值、数据传输到进程、图像回读、编码和窗口呈现。FPS 为 1000 除以平均耗时。显存为计时帧结束时观察到的本地显存用量最大值，不能代表帧内瞬时峰值。正式计时的 SM 频率为 2655 至 2670 MHz。短测用于比较当前输入，不评估长期卡顿。

## 去掉切换后还有哪些开销

这里说的切换是光照首段在计算管线运行，存活路径换到光追管线继续。原始 Local 的两段都是计算着色器。它用 40 × 40 像素的区域收集存活路径，用波内前缀计数给每条路径分配槽位。当前输入中 DX12 在首次散射命中后入队，Vulkan 多完成一次间接散射才入队。这样能让后续一组线程里有更多线程在实际工作，代价是计数和全精度路径状态的写入与读取。

本次使用的 DXR 和 Vulkan 重排指令要求光线生成着色器，无法直接插入 Local 计算着色器。参见 [Microsoft HLSL SER 规范](https://microsoft.github.io/hlsl-specs/proposals/0027-shader-execution-reordering/) 和 [Khronos SPIR-V 重排扩展](https://github.khronos.org/SPIRV-Registry/extensions/EXT/SPV_EXT_shader_invocation_reorder.html)。原型保留内联 RayQuery 的自相交排除和叶片覆盖测试，将已提交的间接命中转换为 HitObject，按是否需要裁剪提供一位重排提示，然后内联着色。阴影和末段可见性不参与重排。关闭重排的对照保留相同的 HitObject 处理。

| 调度 | 后端 | 同轮原 Local ms | HitObject，SER 关 ms | HitObject，SER 开 ms | 关 / 开显存 MiB |
|---|---|---:|---:|---:|---:|
| 分段续追 | DX12 | 12.038 | 15.634 | 14.792 | 1285.7 / 1288.5 |
| 分段续追 | Vulkan | 13.495 | 12.608 | 13.133 | 1279.4 / 1313.4 |
| 单次光追 | DX12 | 11.904 | 17.540 | 18.351 | 1211.0 / 1250.8 |
| 单次光追 | Vulkan | 13.402 | 12.280 | 13.363 | 1246.1 / 1284.1 |

- **分段续追** 对应 `split`。DX12 重排省了 0.842 ms，仍比原 Local 多 2.754 ms。改用材质编号低五位作提示为 14.834 ms。Vulkan 在相同 HitObject 路径打开重排反而多了 0.526 ms。
- **单次光追** 对应 `single`。取消中间的切换和队列后，开启重排仍使 DX12 多用 0.811 ms，Vulkan 多用 1.083 ms。Vulkan 保留普通内联查询、去掉 HitObject 后是 12.249 ms，同轮仅将续追改为内联光追入口是 12.537 ms。正式版本选择单次内联光追。
- **切换对照** 对应 `empty`。保持原着色计算，在各条带续追前插入绑定、立即返回的 1 × 1 光追调度和切回。整帧配对差中位数在两端均约为 0.09 ms。该值包含额外调度且有噪声，不能当成一次绑定的精确成本。合并同时改变队列读写、线程活跃度和着色器代码生成，无法把整段耗时差都算到切换上。

各行分别与同轮基线比较。取消切换后重排仍有额外开销。跨重排点仍需保留的状态、内存访问和分支一致性都可能影响最终收益，见 [NVIDIA 对重排与存活状态的分析](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/)。本轮没有证据将耗时单独归因于寄存器溢出或驱动栈。

## 正式执行与画质

[调度选择](../../src/native/scene3d/sampling/scene/transport_kernel.rs)复用材质表和灯光特征，不识别场景名。需要 Tileink 创建设备，并启用 Windows NVIDIA Vulkan 1.3 的计算着色器对象、透明度微图与光追管线。仅在共享 RR 引导、单样本、Deferred、单个方向光加天空、固定层级双线性裁剪、粗糙基础贴图、无玻璃或体介质、无轮盘且使用普通 TLAS 等条件成立时使用。光栅可见性、G-buffer 和 RR 仍独立执行。场景条件变化会重选内核，用户的 Local 设置保持不变。调用 `ray_schedule()` 或 `active_schedule()` 可以区分实际的单次 `Megakernel` 和分段 `Local`。

[光追入口](../../src/native/runtime/vulkan/compute_pipeline/raygen.rs)只持有一个光线生成记录。反弹循环在同一入口执行，没有命中着色器调用或递归追踪。该入口的正式 SPIR-V 中没有路径队列与计数器，保留上一帧姿态、反射历史和三张 RR 表面引导图。管线、着色器对象和光追库使用不同缓存标识，管线与绑定表由在途帧共同持有。仅包含光追任务的批次扩展相关同步阶段。

早期合并原型的入射角、反射和上一帧投影使用了不同的 FP32 运算顺序。首帧有 2771 个像素的颜色绝对差超过 0.00001，第 10 帧的反射矢量还可能落到相邻对象。正式版[固定关键运算顺序](../../src/shaders/sampling/scene/local_raygen.hlsli)，保持原采样序列和有效位。Vulkan 第 1、10 帧在进入 RR 前的线性颜色、命中距离、运动与目标标识三组缓冲均逐字节一致。

[逐帧校验值](hybrid-ser-checks.csv)与[原 Local 的校验值](hybrid-rr-checks.csv)按后端分别核对。用 Blender 5.3.1 验证扩展包后，直接运行包内两个后端。每端回放两遍共 40 帧，合计 80 帧与原版逐字节一致。另用独立计时构建、分段 HitObject 及对应 SER 核对第一遍 20 帧和第二遍末帧。Vulkan 另核对单次光追的三种实现。每行的 SHA-256 由列出的版本和原 Local 共享。其余实验仅在计时抓取的三帧做相同检查。这里验证的是相同后端线性 RGBA32F 输出的一致性。

### 未通过的检查

- Vulkan 同步验证在原 Local 的前三帧、正式版的前十帧各报告两条 `SYNC-HAZARD-WRITE-AFTER-WRITE`。均位于 `nv.ngx.dlssd.Evaluate` 内的图像布局转换和清屏之间。两张图像的句柄均不属于传入 RR 的十张图像。关闭 RR 的对照未报告此冲突。Tileink 外层屏障无法隔开 SDK 内部的两条命令。该问题仍未解决。
- 早期 Vulkan HitObject 原型在未绑定有效命中表时触发了驱动 MMU 故障。给原型补齐有效命中记录后复测，系统日志未再出现同类事件。正式版没有 HitObject 指令或命中表访问。驱动保持 621.47。
