# RTX Mega Geometry 与 Tileink 光追几何

> 本页记录扩展 0.1.5 的全精度基线。扩展 0.1.6 增加独立精度开关、共享几何页和动态簇更新，见[新版对照与用法](rtx-mega-geometry-streaming.md)。

风动森林中建议保留默认的 `Tileink`。RTX 选项已在 DX12 和 Vulkan 真机构建簇加速结构，完整保留输入几何，在本次测试中帧率下降、显存增加。这个开关控制射线如何查询几何。它不更改光栅路径、射线预算、可见距离或模型精度。

## 接入方式

- Blender 0.1.5 的渲染属性中选择 **Tileink → Ray geometry**。Studio 和 Bevy 使用同一个场景设置，旧场景默认沿用 Tileink。
- 原生接口先检查 `SamplingDevice::supports_rtx_mega_geometry()`，设置 `pbr::RaySettings::geometry` 为 `pbr::RayGeometry::RtxMegaGeometry`。独立查询使用 `cache.set_ray_geometry(...)?`，从 `view.ray_geometry()` 和 `view.ray_clusters()` 确认生效模式和唯一簇数。设备不支持时显式返回错误。
- 默认的 Tileink 模式沿用三角形 BLAS。RTX 模式通过 DX12 NVAPI 或 Vulkan 的 `VK_NV_cluster_acceleration_structure` 创建三角形簇加速结构（CLAS），再把簇组合成网格 BLAS。相同网格的多个实例共享底层结构。切换时需要重建资源并重置历史，连续变形保留帧间历史。
- 这两个选项都能查询已选定的虚拟几何页。已有静态层级、光栅页选择和 `RayLod` 保留独立控制。Blender 本次提交的是全精度网格，两个选项都未做距离简化、视锥剔除或屏幕外反射几何删减。这里的 Tileink 虚拟几何是项目自身实现，和 [Unreal Engine 的 Nanite](https://dev.epicgames.com/documentation/en-us/unreal-engine/nanite-virtualized-geometry-in-unreal-engine) 分属不同引擎。

### 分簇

Blender 的 **Cluster source** 支持三种来源。默认读取求值后网格上名为 `tileink_cluster` 的面域整数属性，属性名可改。属性缺失时自动进行空间分簇。`Automatic` 忽略已有标签，按绑定姿态的顶点位置分组。`Fixed size` 按输入顺序每 1–64 个三角形组成一簇。拓扑稳定时复用已有分组。

Rust 中使用 `Mesh::with_spatial_ray_clusters` 预计算空间簇，或通过 `Mesh::with_ray_clusters` 传入每个原始三角形的 `u32` 标签。普通网格仍可用连续分组。手工标签可稀疏，同一编号的三角形可不相邻。Blender 在材质槽内对三角化后的面分组，编号需非负。每簇最多 256 个三角形、256 个不同的导出顶点索引，仍受设备限制。UV 和法线拆点也要计入。非法输入会返回错误。

[空间划分](../../src/native/scene3d/ray_clusters.rs) 和 [索引构造](../../src/native/runtime/ray/cluster/partition.rs) 保留原始索引前缀和顶点精度。簇内按源面编号排序，命中时通过几何编号和局部图元编号之和恢复源三角形，透明裁剪也采用对应的 UV 顺序。参见 [GPU 构建计划](../../src/native/runtime/ray/cluster.rs)、[原生验证](../../tests/sampling_query/clusters.rs) 和 [Blender 验证](../../scripts/blender/test_ray_clusters.py)。

## 风动森林短测

RTX 4090，驱动 621.47，原生 1920 × 1080，Hybrid Deferred，RR 预设 F，1 SPP，6 次反弹。关闭超分辨率与插帧。两组均请求 Local，DX12 实际使用 Local 队列，Vulkan 使用已有的融合执行路径并报告 Megakernel。每个后端内两组调度一致。

316 个实例，共 174 份不同网格，按实例合计 5,398,414 个三角形。风动树枝 46,712 个三角形，树叶 26,644 个三角形，各实例化 72 次。实际每帧形变的独立三角形合计 73,356 个，另外 172 份网格保持静态。自动空间分簇共 6,071 个唯一簇，其中 1,797 个属于这两份动态网格。

每组预热两个 20 帧序列，再测两轮 20 帧。两种几何模式使用独立常驻进程，逐帧交替先后顺序，串行执行相同相机和风动姿态。下表帧时从原生渲染调用开始到 GPU 完成为止，含 CPU 录制和等待，排除 Blender 求值、导出、调用前的资产同步、进程通信、回读与保存。FPS 为 1000 除以平均毫秒，不代表包含游戏逻辑与显示的实机帧率。显存列取 GPU 完成后各帧本地显存用量的采样最大值，无法捕获帧内瞬时峰值。DX12 读取 DXGI CurrentUsage，Vulkan 读取本地堆 heapUsage，按同后端比较。

| 后端 | 几何 | 平均 ms | P95 ms | FPS | GPU ms | 本地显存 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | Tileink | 10.997 | 11.319 | 90.93 | 10.640 | 1195.7 |
| DX12 | RTX | 11.969 | 12.225 | 83.55 | 11.636 | 1224.1 |
| Vulkan | Tileink | 11.386 | 11.741 | 87.83 | 11.019 | 1230.1 |
| Vulkan | RTX | 12.218 | 12.412 | 81.84 | 11.859 | 1252.5 |

DX12 和 Vulkan 的帧时分别增加 0.971 和 0.833 ms，帧率下降 8.1% 和 6.8%，显存增加 28.4 和 22.4 MiB。分簇额外保存索引、位置收集数据、构建参数和对齐的簇存储。这里报告的是总用量变化，无法把全部差额精确分配给单项资源。

| 后端 | 几何 | Hybrid 光照 ms | RR ms | 底层构建 ms | 顶层构建 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| DX12 | Tileink | 6.914 | 2.331 | 0.286 | 0.031 |
| DX12 | RTX | 7.764 | 2.324 | 0.438 | 0.032 |
| Vulkan | Tileink | 7.318 | 2.333 | 0.272 | 0.030 |
| Vulkan | RTX | 8.027 | 2.337 | 0.388 | 0.029 |

[逐帧记录](rtx-mega-geometry/frame-times.csv) 中最大的增量来自包含光追查询和材质计算的 Hybrid 光照。时间戳不能进一步分离硬件遍历、求交和着色的各自贡献。RR 的变化低于 0.01 ms。[构建诊断](rtx-mega-geometry/diagnostic-build.csv) 来自另一轮加时间戳的第 2–20 帧，底层构建也较慢。该轮的数据不能再累加到主测帧时。

## 画质与历史

- 原版模式两后端共 40 帧浮点输出与接入前一致。最终插件包与计时版本分别回读的 80 帧哈希全部匹配。每个序列的 RR 历史索引从 0 连续递增到 19。切换模式后首次上传 174 份网格，下一帧只更新两份。
- 独立关闭降噪的 1 SPP 测试中，每个后端前 10 帧各比较 20,736,000 个像素，DX12 有 6 个、Vulkan 有 4 个 RGB 值不同。金属球区域和水面区域逐像素相同。此测试单独渲染，不能当作 RR 的输入抓帧。见 [变化像素坐标](rtx-mega-geometry/raw-pixels.csv)。
- RR 开启后，20 帧两模式之间的全图平均绝对差为 0.000892 和 0.000792。金属球为 0.000540 和 0.000476，水面为 0.000245 和 0.000196。最大差异都落在水面高亮边缘，DX12 第 5 帧 (717, 1007) 达到 0.3752，Vulkan 第 20 帧 (718, 1030) 达到 0.2745。未观察到反射几何整体消失，RR 输出并非逐像素一致。见 [逐帧差异](rtx-mega-geometry/rr-pairs.csv)。
- 第 10 帧使用同一后端、同一相机的 Tileink 原版 256 SPP 无降噪输出作为参考。DX12 的全图 PSNR 从 33.399 变为 33.395 dB，Vulkan 从 33.388 变为 33.396 dB。两种几何各渲染 256 SPP 时，相互间全图 MAE 分别为 4.25×10⁻⁸ 和 4.62×10⁻⁸。该参考用于隔离几何模式影响，未与 Cycles 比对。见 [分区误差](rtx-mega-geometry/rr-reference.csv)。

指标对每个非负 RGB 分量使用 `x / (1 + x)`，在 sRGB 编码前计算。RAW 变化像素直接以线性浮点比较。坐标从左上角开始，金属球的半开区间为 x [798, 1121)、y [481, 810)，水面为 x [705, 1090)、y [915, 1080)。

## 适用边界

[NVIDIA 动画示例](https://github.com/nvpro-samples/vk_animated_clusters) 说明簇结构主要针对 GPU 驱动的快速构建，普通三角形 BLAS 仍可能提供更快的求交。当前森林受益于大量实例共享，底层构建只占原版帧时的一小部分。即使完全消除这一项，节省的时间也小于实测的光照增量。

[官方连续 LOD 与流式示例](https://github.com/nvpro-samples/vk_lod_clusters) 把簇的选择、构建和显存驻留结合起来。Tileink 0.1.5 复用静态结构和不变的构建描述，变形网格仍按整份网格更新簇，尚未接入簇模板实例化、局部脏簇更新或动态 LOD 与 CLAS 的联合驻留管理。大量独立变形网格和高精度流式资产是值得单独测量的使用场景。单一森林结果不能证明这些场景一定更快或更省显存。
