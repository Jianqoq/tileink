# 全路径追踪、当帧间接光缓存与风动森林

## 当前配置

在 [RaySettings](../../src/native/scene3d/pbr/rays.rs) 选择 `TransportMode::Path`。相机射线确定主命中，有降噪需求时写出深度、法线、粗糙度、漫反射和镜面属性以及运动数据。无须为此再光栅化一遍。内联首交需要 Local、分层 1 SPP、至少两次反弹，关闭路径轮盘、引导和焦散分裂。其他配置和需要公开主命中的插件仍可使用独立可见性。`GpuTransport::render` 的显式调用方须提供与当前场景匹配的 `GpuVisibility`。

光照照常使用 BSDF 抽样、光源抽样和 MIS。光照缓存和时间降噪分开选择。关闭辐射缓存不会禁用漫反射、反射、折射或介质散射。原生 RR F、REBLUR、RELAX 仍可按各自兼容条件使用。

### 两种缓存设置

| Blender / Studio | Rust | 行为 |
| --- | --- | --- |
| Off | `RadianceCache::Native` | 默认。按原预算继续追踪，适合参考和画质对照 |
| ORCA | `RadianceCache::Orca { seed_percent, voxel_size }` | 实验性当帧空间共享，适合有大量粗糙间接光的实时视图 |

Tileink 的实现借鉴 [ORCA 的当帧缓存思路](https://advances.realtimerendering.com/s2026/index.html)。这里的网格、筛选、预算与数值格式由 Tileink 实现，尚未验证与论文实现等价。

- `seed_percent` 由用户指定，范围为 (0, 100]，默认 6.25。种子数量取全屏像素数乘比例后四舍五入，至少一个。1080p 默认选择 129,600 个，含无命中和不适合写入的像素。全部像素仍追踪自己的相机射线。100% 直接跳过缓存，复用 Off 的精确路径与降噪历史。
- `voxel_size` 默认 0.0625 个场景单位。每帧清表，先完整计算种子，再处理其余像素。只在首次符合条件的间接顶点使用缓存，本实现限定为第一次间接命中。镜面、透射、介质边界等情况受显式条件保护。前缀贡献不会二次累加。
- [着色器](../../src/shaders/sampling/scene/frame_cache.hlsli) 以位置、法线方向和材质区分记录，逐层扩大单元。缺失、探查失败或累加溢出时尝试其他有效层，仍无结果就追踪剩余路径。空间共享可能使间接光偏离独立积分，不能用它生成真值。
- 有效的缓存配置和上述内联首交条件相同。低层 `GpuTransport` 还须关闭光子引导和顶点合并。使用 `set_cache` 设置缓存。离线 Reference 保持独立追踪。更换缓存方式会使不兼容的历史失效。
- Blender 选择 Path、1 SPP、至少两次反弹，然后在 Radiance cache 选择 ORCA。`reference_trace live` 可用 `TRACE_MODE=path`、`TRACE_SCHEDULE=local`、`TRACE_CACHE=orca`、`TRACE_ORCA_SEED_PERCENT` 和 `TRACE_ORCA_VOXEL_SIZE`。关闭用 `TRACE_CACHE=off`。

### 迁移

删除了 NRC、SHaRC、ReSTIR DI/GI/PT/Enhanced 和对应的候选重放接口、SDK 桥及测试阶段。旧代码需删除 `TransportSettings::reuse`、`LightReuse` 及原训练选项。旧 Blender 缓存枚举编号 1 与 2 不分配给新模式。ORCA 使用 3，Off 使用 0。原生 `Native` 为关闭缓存。需要主命中和运动时使用 `GpuVisibility`，选灯使用 `GpuLightSampler` 或 `GpuLightBatch`。单个蓄水池的 RIS、ReGIR 预选灯和独立方向引导仍有各自的用途。查看[采样接口](sampling.md)和 [Blender 插件说明](../../scripts/blender/README.md)。

## 森林对照

RTX 4090，驱动 621.47。使用 5,398,414 个三角形的风动森林，原生 1920 × 1080，RR F，1 SPP，6 次反弹，原始几何、RTX Mega Geometry、普通 TLAS。无插帧或超分辨率。相同回放逐帧交替提交。表中整帧以渲染器 `render_ms` 的平均数计算 FPS，包含提交和等待，排除 Blender 导出、进程通信、图像回读与呈现。MiB 取渲染器报告的 `used_bytes`，不代表整卡占用、可用显存或独立资源的峰值。

| 后端 | 模式 | 整帧 ms | FPS | 独立首交 ms | 光照传输 ms | 降噪 ms | MiB | 第 20 帧 MAE |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | Hybrid Deferred | 11.859 | 84.32 | 0.882 | 7.851 | 2.240 | 1002 | 0.027962 |
| DX12 | Path | 11.490 | 87.04 | 0 | 8.386 | 2.219 | 977 | 0.029934 |
| Vulkan | Hybrid Deferred | 12.197 | 81.99 | 0.852 | 8.336 | 2.192 | 1037 | 0.027958 |
| Vulkan | Path | 11.756 | 85.07 | 0 | 8.703 | 2.260 | 1060 | 0.029959 |

这组固定使用 Off，取 20 帧回放的第 2–20 帧。Path 把首交并入路径阶段。这里省下的独立首交时间大于传输阶段增加的时间。删除旧算法前后，对齐两后端、两模式的第 1、10、20 帧，12 对 RGB32F 摘要分别一致。另一次独立的 20 帧短测中，Path 的 6.25% ORCA 为 DX12 107.28 FPS、903 MiB，Vulkan 131.36 FPS、1045 MiB。第 20 帧 MAE 分别为 0.030397 和 0.030392。它使用近似估计，不能作为无损达到 120 FPS 的结果。不同回放窗口的帧数不能直接相减计算收益。

### 误差来源

画质参考为对应机位的 **Tileink Path 256 SPP RAW**。MAE 在相同显示映射后的 8 位 RGB 上计算并归一化到 [0, 1]。能量偏差另在线性值上计算。此对照能检验相对收敛，不能替代 Cycles 或独立物理参考。

DX12 第 20 帧关闭降噪和缓存，Path 在 1、4、32 SPP 下的 MAE 为 0.183049、0.104647、0.036481。Hybrid Integrated 为 0.181755、0.104693、0.036548。256 SPP 时两者的 MAE 为 0.000238，平均线性亮度相差约 0.0017%。Vulkan 的 256 SPP 对照也约为 0.000238。Hybrid Deferred 的 1、4 SPP 分别约为 0.17550、0.09985。高采样配置切换到 Integrated 后须按实际执行模式记录。

在隔离实验中向 Path 添加混合光源下的 HDRI 分层和叶片直接阳光分离，第 20 帧 MAE 降至 DX12 0.027952、Vulkan 0.027936。无缓存配对耗时从 12.093 变为 12.149 ms、11.647 变为 11.926 ms。开启 ORCA 时从 9.054 变为 10.266 ms、7.744 变为 8.756 ms。画质差异可由采样与信号分离解释一部分。未保留这组实验改动。

后续的[关闭缓存的 Path 实验](path-warp.md)单独检查了不透明表面。当前符合条件的 Path 使用 HDRI 分层采样，只在漫透射薄片上分离直接阳光。不透明表面沿用独立选灯维度。上表保留初始基线，最新结果见新报告。

[RayQuery 与 SER 的独立对照](path-ser.md) 使用更短的匹配窗口，单独比较执行结构和重排。
