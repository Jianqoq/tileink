# Bistro 重建版的 GPU 帧时回退

2026-12-30。用户要求复查 Bistro Outside 在混合光追重建后从约 100 FPS 降到约 2.3 FPS 的原因。以重建分支 `fdee379c6` 为同配置起点。历史对照来自 [Bistro 次级接收点照明](bistro-hybrid-receiver-lighting.md) 的 `cbb19a05` 记录。也复核了[混合光追工作分配](bistro-hybrid-lanes.md)和[混合重建检查点](hybrid-rebuild-v1.md)。

## 回放与历史差异

Windows、RTX 4090、NVIDIA 621.47。两次回放使用同一个 Bistro Outside 导出与相机，原生 1920 × 1080、时间 0、固定 Hable 曝光、7,386,522 个三角形、191,446 个 OMM 覆盖三角形和硬件求交。输入 JSON 的 SHA-256 为 `d8ed38f0c954e222069e020d333713d01e83f1fdb1497dfd68571f14fcd775a1`。DX12 宿主实际加载 Agility 620。混合阶段的普通 RayGen 使用 DXC 1.8.2502。SER 专用的 DXC 1.9 入口与这次混合阶段无关。

历史回放使用三级级联、8 个初始方向、0.5 基准间距、RELAX 漫射、REBLUR 镜面和 DLAA。重建基准使用四级、32 个方向、0.03125 间距、REBLUR 漫射和镜面、DLAA、四个透射层和六次光学事件。旧报告里的六次反弹字段来自全路径宿主参数，无法据此认定旧混合光学路径同样限制为六次。

帧率取 GPU 时间戳平均帧时的倒数。P95 采用最近秩。显存为测量窗口的设备本地显存峰值，分别来自 DXGI CurrentUsage 和 Vulkan `heapUsage`。跨后端不能把两种接口报告的进程/堆范围视为等价。

## 同配置复测

修复前后每端独立预热 60 帧，再测 120 帧。计时期间无读回，无逐派发标记。采样、级联、光学和重建参数逐项相同。

| 后端 | GPU FPS 前 → 后 | GPU P95 前 → 后 | 本地显存峰值前 → 后 | 相对 Cycles 的末帧 RGB MAE 前 → 后 |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 2.23 → 10.13 | 493.98 → 108.52 ms | 6.62 → 5.70 GiB | 21.55 → 21.37 |
| Vulkan | 2.36 → 11.05 | 467.47 → 101.14 ms | 8.64 → 6.62 GiB | 21.56 → 21.50 |

Cycles 使用现存的 Bistro 同机位参考 `pt131-newcrop-in-grid.f32`，用同一固定曝光与 Hable 变换显示。RGB MAE 的取值范围为 0–255。整体误差接近，单帧差异的 RGB MAE 为 4.27 和 4.07。DX12 镜牌裁区从 43.22 到 43.49，Vulkan 墙面菜单从 27.18 到 29.02。两端路面误差均降低。另对比两端同配置的第 13 帧，DX12 整图为 23.68 → 23.53，Vulkan 为 23.71 → 23.81。两对静态帧无法判定局部差异的时域稳定性。

## 按 GPU 派发计时

DX12 基准为 8 帧预热后 5 帧，开启额外的命令时间戳。合计约 448.05 ms。首交是提交内第一条派发，后续顺序与混合流水线阶段标记逐条对应。关闭分段计时后的整帧基准另记。

| 阶段 | GPU ms |
| --- | ---: |
| 首交可见性 | 0.417 |
| G-buffer 与初始/时域选灯 | 4.050 |
| 空域 ReSTIR、直接光与遮挡 | 15.610 |
| 级联探针射线与次级着色 | 202.068 |
| 级联清理、分配、写入、合并、卷积与查找 | 1.357 |
| 反射 | 187.545 |
| 透射续追 | 33.588 |
| NRD | 1.090 |
| DLAA | 0.429 |

探针、反射和续追三项共约 423.20 ms。当前 `Probe` 按全屏派发，对漫反射接收点执行现场求交、次级材质、选灯、可见性和光学续追。级联缓冲区的网格计算量与这部分成本分开。
上表合计的级联工作中，写回占 0.384 ms，其它网格计算约 0.973 ms。

| 修复后的 GPU 派发时间，8 帧预热及 5 帧采样 | DX12 ms | Vulkan ms |
| --- | ---: | ---: |
| 级联网格处理 | 1.429 | 1.368 |
| 探针射线与次级着色 | 34.376 | 31.264 |
| 反射 | 35.187 | 33.415 |
| 透射续追 | 9.108 | 8.720 |
| 空域 ReSTIR、直接光与遮挡 | 4.362 | 3.927 |
| 整帧 | 90.667 | 84.898 |

Vulkan 基准编译的时间戳按着色批聚合，着色约 439.53 ms，带标记整帧约 441.52 ms。恢复特化后两个后端的探针与光学阶段仍占带标记帧时的约 86–87%。旧版使用稀疏工作队列及不同的后续光路策略。单事件诊断能降低耗时，但会删去多段光学贡献，所以正式回放保留现有六次事件的预算。

普通权限下 Nsight Systems 和 Nsight Graphics 附加超时。管理员短采两端均未导出可读记录。Vulkan 的 NVIDIA 显式层仅在本轮管理员进程内临时注册，采集程序结束后移除并复核。上表使用 Tileink 时间戳，无法据此报告 Nsight 的着色器占用率、寄存器交换或等待计数。

## 隔离试验

每一项使用同一机位和场景，6 帧预热、6 帧读数，阶段时间戳打开。下面的筛选数据用来归因，不和其它运行的无标记 GPU 帧率混用。

| DX12 试验 | GPU 均值 ms | 探针 ms | 反射 ms | 透射 ms | 决定 |
| --- | ---: | ---: | ---: | ---: | --- |
| 保留硬件遍历，改为 Compute + RayQuery | 576.86 | 251.71 | 258.23 | 41.10 | 拒绝。三处都变慢。 |
| 重建版使用历史级联设置与 RELAX，光学上限采用当前自动值 12 | 795.25 | 333.31 | 345.81 | 88.70 | 仍有大幅回退。当前自动光学上限和旧混合光路含义不同，这组无法将差额归因到某个单项设置。 |
| 普通遮挡物跳过薄片材质求值 | 424.60 | 193.10 | 178.45 | 29.49 | 覆盖率仍按原路径计算。对已知零透射的材料，只保留未覆盖部分的透光。 |
| 恢复材质图集的 CoreRepeat 特化 | 165.01 | 68.90 | 64.55 | 15.46 | 确认重建时遗失这条路径是显著的回退来源。 |
| 仅允许一次光学事件 | 112.89 | 56.13 | 26.76 | 4.38 | 仅测光路长度对成本的影响。会丢失高阶光路，未采用。 |

基准的场景级元数据确认可以使用固定图集目录、基础顶点布局和索引式二值裁切。重建版一直使用默认的通用着色路径。旧分支已用相同的场景元数据选取特化。恢复后，材质路径只读取四类已存在的纹理，基础顶点路径跳过可选顶点通道，二值裁切使用已有的 UV 图表。自定义程序、其它纹理布局、扩展顶点与分数覆盖仍按各自的通用路径处理。

## 验证边界

- DX12 与 Vulkan 各跑完七个快照。薄片、染色和遮挡三项新旧 RGB MAE 均小于 0.001。贴图面灯的相对 Cycles MAE 在 DX12 为 1.379 → 1.383，在 Vulkan 为 1.349 → 1.377。清玻璃展柜的两端误差均降低。叶片阴影和反射与 Cycles 的差异也降低，这两张旧图来自 `eb84a5a94`，不能把差异全归给本轮的性能特化。
- DX12 快照进程使用系统 DX12 616，两个 OMM 场景都走裁切回退。Vulkan 快照两个场景各实际附加 32 个微图三角形。在单独的 Agility 620 DX12 测试和 Vulkan 测试中，硬件 OMM 与软件裁切对照各通过一次，硬件也实际附加 32 个微图三角形。两端的裁切光段和材质布局切换检查通过。Bistro 计时的 DX12 使用 Agility 620 和 191,446 个微图三角形。
- 新增的探针特化检查通过，编译通用与特化版本的 DXIL 和 SPIR-V。`cargo fmt` 和两端 release Clippy 已执行，Clippy 结束时仍有现有警告。快照测试仅生成图片，表中误差由本轮回放单独计算。
- 第一版重建检查点 `eb84a5a94` 的首次归档构建缺少 Cargo 测试入口。补齐后，首次回放缺少本地 DXC，放到该检查点独立的默认目录后恢复。随后用当前 NRD 桥接库回放时，两路降噪退到 Spatial，因为检查点仅支持桥接 ABI 3–5。换用旧 Bistro 桥接库后镜面启用 NRD，漫射仍退到 Spatial。两次分别取得约 358 ms 和 435 ms 的末个预热帧，均未纳入等配置表。
- 原有广覆盖着色器编译检查在 TSR 的 `display.hlsli` 上失败，提示 `supported` 未声明。相同语句已出现在基准提交的 TSR 实现中，Bistro 计时回放使用 DLAA。

## 研究与署名

- NVIDIA，Nsight Graphics 团队，[GPU Trace Overview](https://docs.nvidia.com/nsight-graphics/UserGuide/gpu-trace-overview.html)、[Graphics Capture CLI](https://docs.nvidia.com/nsight-graphics/UserGuide/graphics-capture-cli.html)，用于定位 GPU Trace 捕获与导出边界。NVIDIA Nsight Systems 团队，[Nsight Systems User Guide](https://docs.nvidia.com/nsight-systems/UserGuide/index.html)，用于核对 DX12 追踪选项。
- Alex Dunn、Juha Sjoholm，NVIDIA，[Tips and Tricks for Ray Tracing](https://developer.nvidia.com/blog/rtx-best-practices/) 及 [Best Practices for Using NVIDIA RTX Ray Tracing (Updated)](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)，用于对照独立派发、内联求交的分歧与执行状态。Microsoft DirectX 团队，[Shader Model 6.5](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_ShaderModel6_5.html) 和 [DXR Functional Spec](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html)，用于核对 `RayQuery` 和遍历语义。[DXR Part 2 v0.42](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing2.html) 的簇几何和可分区加速结构属于不同优化方向，本轮未采用。
- Khronos Vulkan 工作组，[Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)、[VK_EXT_opacity_micromap 提案](https://docs.vulkan.org/features/latest/features/proposals/VK_EXT_opacity_micromap.html)、[VK_ARM_pipeline_opacity_micromap](https://docs.vulkan.org/refpages/latest/refpages/source/VK_ARM_pipeline_opacity_micromap.html)，用于核对 OMM 与透明裁切候选语义。ARM 的管线标志未采用。
- Microsoft DirectX 团队与 Khronos Vulkan 工作组，用于解释本地显存计数范围。[DXGI_QUERY_VIDEO_MEMORY_INFO](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/ns-dxgi1_4-dxgi_query_video_memory_info) · [VK_EXT_memory_budget](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_memory_budget.html)
- Jack Tollenaar，[Split Radiance Cascades](https://www.jacktollenaar.top/articles/split-rc.html#performance)，在 RTX 5070 Laptop 的 San Miguel 实测中将约 2 ms 的级联计算、约 13 ms 的追踪和约 2 ms 的写回分别计时。用于区分射线采样和级联区间归并。Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e · A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)，用于检查多次路径求交与光源可见性成本。未引入第三方代码。
