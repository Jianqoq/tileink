# Tileink MG 与风动叶片的透明度微图

从 Blender 扩展 0.1.8 起，Rust 和 Blender 共用同一组几何设置。默认仍是 Tileink 三角形 BLAS、普通 TLAS 和原始精度。RTX Mega Geometry 和连续 LOD 分开选择。高精度离线渲染可以保留原始精度。DX12 与 Vulkan 都用 Tileink 自研的分簇、简化和 OMM 烘焙器，硬件构建与遍历由相应图形 API 提供。没有引入 NVIDIA RTXMG 或 OMM 烘焙库。

## 调整方式

Blender 打开 **Render Properties → Tileink**，选择 **RTX Mega Geometry** 或 **Continuous LOD**。面板按所选模式显示有效的参数。Python 访问 `bpy.context.scene.tileink`。Rust 先对上下文应用设置，再上传网格。示例中的 `ctx` 是 `&NativeContext`，`scene` 是当前的 PBR 场景。

```rust
use tileink::scene3d::{MegaGeometrySettings, Mesh};

let settings = MegaGeometrySettings {
    lod_error_pixels: 1.0,
    cluster_triangles: 128,
    cluster_vertices: 128,
    cluster_group_size: 32,
    node_width: 8,
    clas_pool_mib: 2048,
    geometry_pool_mib: 2048,
};
ctx.set_mega_geometry_settings(settings)?;
let mesh = Mesh::with_continuous_lod(ctx, &vertices, &indices, None)?;
scene.max_error_pixels = ctx.mega_geometry_settings().lod_error_pixels;
let resident = ctx.mega_geometry_usage();
```

| 字段 | 默认 | 有效值与作用 |
| --- | ---: | --- |
| `lod_error_pixels` | 1 px | 连续 LOD 的屏幕几何误差。Rust 接受非负有限值，Blender 为 0–20。设 0 或选择 Original 使用原始几何。 |
| `cluster_triangles` | 128 | 每簇 1–256 个三角形的上限。 |
| `cluster_vertices` | 128 | 每簇 3–256 个不同顶点的上限。先触及任一上限就拆簇。 |
| `cluster_group_size` | 32 | 每组联合简化的目标簇数，2–256。连通性和边界会影响实际数量。 |
| `node_width` | 8 | 共享连续 LOD 空间树每个节点的子节点上限，2–64。硬件 BVH 布局由驱动决定。 |
| `clas_pool_mib` | 2048 | 簇 BLAS、CLAS、模板和长期姿态存储的驻留目标，0–65536 MiB。 |
| `geometry_pool_mib` | 2048 | 受管顶点、索引和流式几何页面的驻留目标，0–65536 MiB。 |

- 上下文的克隆共享设置。布局变更作用于新上传的网格。Blender 会在活动布局改变时重建相应网格。原始精度的自动空间分簇用 `Mesh::with_spatial_ray_clusters`。手工面标签优先，原生每簇限制仍有效。Blender 固定分组按每个三角形最多 3 个不同顶点保守拆分，旧场景保留 `cluster_size` 的存储兼容。
- 投影误差按相机指定。Rust 需要把容差传给场景，已有显式的 `max_error_pixels` 保持有效。Blender 在连续模式自动传递。共享选择保留离屏遮挡物和反射物。像素容差约束几何投影，无法保证对应的阴影或高光误差。动态、透明裁剪等受保护区域可能完全不简化。
- 两个池按需求分配。修改预算保留历史，在后续使用时回收空闲资源。0 禁止相应的空闲保留。必需的根、活动网格和未执行完的 GPU 工作可以超出目标。另有默认 64 MiB 的空闲 LOD 缓存上限。设置两个 2048 MiB 不会预占 4 GiB，也不能限制整个进程显存。回复里的 `mega_geometry_usage` 统计受管缓冲，不含纹理、TLAS、RR 等全帧成本。
- Tileink 对符合条件的动态裁剪网格自动启用 OMM。旧的周期角点布局沿用紧凑编码。新路径为每个三角形编码 3 对 0/1 UV 角点，最多 64 种组合，跟随簇内三角形排列。仅跳过能证明完全透明的微三角形，未知区域仍执行原始透明测试。非角点 UV、混用不透明实例、采样器不符或设备不支持时保留着色器路径。可查询 `SamplingDevice::supports_opacity_micromaps`、`QueryView::opacity_mapped_triangles` 或 Blender 回复的 `omm_triangles`。后者按共享姿态统计，不按实例数重复累加。

## 1080p 风动森林

RTX 4090，驱动 621.47，原生 1920 × 1080，全路径追踪，RR F，1 SPP，最多 6 次反弹，普通 TLAS，关闭 ORCA、超分辨率与帧生成。基线是本轮修改前的工作区，含原有的路径优化。每棵树共 73,356 个三角形，72 棵树复用枝干和叶片两份姿态，另有 172 个实例。两版连续 LOD 都设为 1 px。

每组交换新旧版的运行顺序测两轮。每轮回放 6 次相同的 10 帧，历史从 0 连续到 9，取最后 3 次的第 2–10 帧，共 54 帧。FPS 为平均帧时间的倒数，包含提交姿态、维护加速结构、路径追踪、RR 和等待 GPU，排除 Blender 求值、文件读写、首次准备、读回与呈现。显存是测量窗口内 DXGI 进程本地用量或 Vulkan 本地堆用量的均值，仅在同后端比较。画质采用同后端第 10 帧 Tileink 256 SPP RAW 参考的显示空间 RGB 平均绝对误差，数值越低越好。

| 后端 | 输入与模式 | FPS 前 → 后 | P95 毫秒 | 显存 MiB | MAE |
| --- | --- | ---: | ---: | ---: | ---: |
| DX12 | Tileink 原始 | 95.50 → 96.21 | 10.94 → 10.84 | 948.4 → 948.4 | 0.0294541 → 0.0294541 |
| DX12 | Tileink 连续 | 92.61 → 92.26 | 11.25 → 11.23 | 948.1 → 948.1 | 0.0294482 → 0.0294482 |
| DX12 | RTX 原始 | 88.37 → 88.78 | 11.53 → 11.48 | 976.6 → 975.8 | 0.0294577 → 0.0294549 |
| DX12 | RTX 连续 | 85.83 → 85.13 | 11.95 → 12.06 | 976.3 → 975.5 | 0.0294647 → 0.0294583 |
| DX12 | 非周期 · Tileink 原始 | 35.90 → 47.57 | 28.33 → 21.41 | 1562.4 → 1563.5 | 0.0317964 → 0.0317955 |
| DX12 | 非周期 · RTX 连续 | 32.91 → 44.64 | 30.84 → 22.84 | 1586.8 → 1591.2 | 0.0318198 → 0.0318018 |
| Vulkan | Tileink 原始 | 90.52 → 91.06 | 11.51 → 11.41 | 990.5 → 990.5 | 0.0294506 → 0.0294506 |
| Vulkan | Tileink 连续 | 87.78 → 86.75 | 11.84 → 11.98 | 990.2 → 990.2 | 0.0294591 → 0.0294591 |
| Vulkan | RTX 原始 | 84.69 → 85.34 | 12.01 → 11.95 | 1011.5 → 1010.8 | 0.0294499 → 0.0294548 |
| Vulkan | RTX 连续 | 82.51 → 83.43 | 12.47 → 12.21 | 1011.3 → 1010.6 | 0.0294634 → 0.0294635 |
| Vulkan | 非周期 · Tileink 原始 | 31.31 → 40.34 | 32.41 → 25.26 | 1680.3 → 1681.1 | 0.0317980 → 0.0317969 |
| Vulkan | 非周期 · RTX 连续 | 28.92 → 38.29 | 35.20 → 26.63 | 1696.8 → 1701.3 | 0.0317985 → 0.0317935 |

原始森林已命中周期 OMM。原版几何的两种精度在各自后端的新旧版第 10 帧线性 RGB 逐位相同。RTX 连续 LOD 总簇从 6,006 降至 5,330，每帧更新从 1,797 降至 1,612，三角形仍为 5,397,134。RTX 版结果有细小像素变化，未观察到稳定的整帧提速。原始森林仍推荐 Tileink + Original。

非周期对照仅将每三个叶片三角形中的一个循环置换起始角点，保留绕序、几何、UV 和材质。旧版不能用 OMM，新版为 26,644 个共享叶片三角形启用 OMM，整帧提升 28.8%–35.6%，平均显存增加 0.8–4.5 MiB。该输入仍使用更通用的采样路径，绝对帧率不能直接和原场景比较。短测与单帧误差不足以证明所有场景的时间稳定性或逐像素等价。

[逐轮数据和线性 RGB 哈希](mega-geometry-settings.csv) 中 `classic` 与 `shared` 为 Tileink 原始和连续，`rtx` 和 `lod` 为 RTX 原始和连续。基线没有导出 OMM 三角形统计，表中留空。另见 [Blender 参数和安装说明](../../scripts/blender/README.md)。
