# 共享连续 LOD 与 RTX 动态簇更新

下文保留早期 0.25 px 实测。[0.1.8 的参数、默认值与新测量](mega-geometry-settings.md) 使用 1 px 作为连续 LOD 的初始误差。

在风动森林中，建议选 **Tileink + Original (no LOD)**。RTX 能复用不动的簇，这组风动姿态每帧恰好改变两份动态网格的全部簇。启用 0.25 像素容差只能减少 1,280 个三角形。短测没有显示稳定的整帧收益。

## 精度设置

Blender 扩展 0.1.6 在 **Render Properties → Tileink** 中提供 **Ray geometry** 和 **Geometry detail**。Studio 的 Hybrid 与 Path 相机也可分别设置。旧场景沿用 Tileink 和 Original。原版光追使用常规三角形 BLAS，RTX 使用 NVIDIA 簇加速结构。原有虚拟几何、手工分簇和独立的 `RayLod` 查询接口均保留。

| 设置 | 行为 |
| --- | --- |
| Original (no LOD) | 保留原始几何、顶点精度和面顺序。即使保存了正的误差值或缓存预算为零，也不会主动减面。仍可使用 RTX 和动态簇更新。 |
| Continuous LOD | 在现有层级上按细化组选择同一份完整几何，提供给光栅、主射线、阴影、反射、折射和 GI。没有在两个几何版本之间混合颜色。 |
| LOD error (px) | Blender 0.1.8 和 Rust MG 设置的默认值为 1。下方历史测试使用 0.25。零恢复原始几何。它是几何投影估计，不能约束反射中的放大、遮挡边缘的位移或像素亮度。 |
| Idle LOD cache (MiB) | 默认 64。包含不再使用的几何页及其静态底层加速结构。零会在下一次选择时释放空闲页。正在使用的几何、飞行中的帧、动态光追结构、临时缓冲、纹理和 RR 另计。 |

## 实现和适用范围

- [原生网格和姿态](../../src/native/scene3d/pbr/virtual_geometry/shared.rs)通过 `Mesh::with_continuous_lod` 接入现有的细化层级，用 `Scene::max_error_pixels` 设置容差。只合并绑定姿态下属性完全一致的顶点。固定拓扑姿态可用 `Stream::from_lod_vertices` 跟踪位移区间。焊接点分离、缺失可信姿态范围或 GPU 单独改写姿态时保留原始几何。共享姿态的所有实例按组取最高细节需求。
- 光栅和光追使用相同的页和顶点。保留完全位于屏幕外的遮挡几何，近裁面不明确时也使用原始细节。透明、裁剪、透射、发光、金属、清漆和自定义着色器材质不简化。用户指定的面分组或固定分组也保留原始连接关系。光滑介电反射可以看到其他已简化的物体，所以绝对高精度输出仍应关闭 LOD。
- [几何页缓存](../../src/native/scene3d/pbr/virtual_geometry/shared/pool.rs)按需解压和上传，刚体使用局部顶点和索引，变形网格按当前选择生成一条索引流并保留原始顶点编号。仅 RTX 使用额外的簇索引。空闲页的 CLAS 可以先于顶点和索引释放。回收页面时一并释放相应的静态加速结构。活动页和在途命令保留使用权。预算按逻辑字节计，同一姿态的不同闲置切分可保守重复计入共享顶点。显存压力不会主动放宽误差。当前由 CPU 选择细化组并同步解码缺页，首次加载可能增加耗时。完整源顶点仍在主机端。
- [换页与运动历史](../../src/native/scene3d/sampling/scene/compile.rs)保留原物体身份及上一帧姿态。额外页面引用同一份变换快照，表面和反射运动分别重投影。面号只在当前页内有效，依赖旧三角形编号的储层不跨拓扑变化继承。显式切换光追模式会重建视口历史。Blender 手工改变误差值也可触发重置。
- [原生构建计划](../../src/native/runtime/ray/cluster.rs)在 DX12 和 Vulkan 上为不含透明度微贴图的动态网格创建簇模板。拓扑或遮罩绑定发生变化时重建。[GPU 更新](../../src/shaders/sampling/scene/cluster_vertices.hlsl)比较原始位置位模式，压紧发生变化的簇编号，只提交相应的目标地址和构建命令。仅改法线会更新着色数据，簇和底层结构的间接构建计数为零。显示更新数时才会显式回读诊断计数器。
- 带透明度微贴图的几何复用原生直接构建描述，仍参与局部更新。在 [DX12 对照](rtx-mega-geometry/streaming/template-check.csv) 中，把这些簇也改成模板后，整帧中位数从约 12.16 ms 增至 14.61 ms，主要变化在 Hybrid 光照。未保留这个变体。相关实现参考 [NVIDIA 动画簇示例](https://github.com/nvpro-samples/vk_animated_clusters)、[连续 LOD 示例](https://github.com/nvpro-samples/vk_lod_clusters)和 [Vulkan 模板实例化结构](https://docs.vulkan.org/refpages/latest/refpages/source/VkClusterAccelerationStructureInstantiateClusterInfoNV.html)。

## 复测条件

RTX 4090、驱动 621.47、Windows、Blender 5.3.1。重放同一段 Blender 风动森林的 20 组相机和姿态。原生 1920 × 1080，Hybrid Deferred，RR F，1 SPP，6 次反弹。无超分辨率、无插帧、辐射缓存关闭。请求 Local，DX12 使用 Local，Vulkan 使用已有融合路径并报告 Megakernel。各后端内部调度一致。画质回读和诊断另跑。

原版和 RTX 各测原始几何与 0.25 像素连续 LOD。额外的旧 RTX 来自提交 `10875878`，仅补上相同的免回读计时开关。每个配置使用独立常驻进程，串行渲染，按帧轮换先后次序。每组预热两轮再测两轮，每轮 20 帧。帧时从原生渲染调用开始到 GPU 完成为止，含 CPU 选页、录制及等待。排除 Blender 求值、导出、渲染前的源资产同步、进程通信、输出回读和保存。FPS 等于 1000 除以平均帧时。显存取每帧完成后的本地用量最大值，DX12 读取 DXGI CurrentUsage，Vulkan 读取本地堆 heapUsage。无法从该值推出帧内瞬时峰值。短测只反映这台机器和当前工作负载。

## 实测结果

| 后端 | 方案 | 平均 ms | 中位 ms | P95 ms | FPS | GPU ms | 本地显存 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | Tileink 原始 | 11.871 | 11.872 | 12.642 | 84.24 | 11.479 | 1195.7 |
| DX12 | RTX 原始 | 12.868 | 12.918 | 13.773 | 77.71 | 12.496 | 1225.8 |
| DX12 | Tileink 0.25 px | 11.935 | 11.988 | 12.837 | 83.79 | 11.490 | 1195.4 |
| DX12 | RTX 0.25 px | 13.299 | 13.444 | 14.189 | 75.19 | 12.827 | 1225.5 |
| DX12 | 旧 RTX 原始 | 13.024 | 13.026 | 13.853 | 76.78 | 12.616 | 1224.1 |
| Vulkan | Tileink 原始 | 12.024 | 12.048 | 13.000 | 83.16 | 11.629 | 1231.1 |
| Vulkan | RTX 原始 | 12.840 | 12.649 | 14.102 | 77.88 | 12.460 | 1254.1 |
| Vulkan | Tileink 0.25 px | 12.103 | 12.224 | 13.064 | 82.62 | 11.660 | 1230.8 |
| Vulkan | RTX 0.25 px | 12.827 | 12.542 | 14.174 | 77.96 | 12.393 | 1254.0 |
| Vulkan | 旧 RTX 原始 | 12.838 | 12.690 | 13.518 | 77.89 | 12.451 | 1252.5 |

[汇总](rtx-mega-geometry/streaming/summary.csv) · [DX12 逐帧](rtx-mega-geometry/streaming/dx12-frames.csv) · [Vulkan 逐帧](rtx-mega-geometry/streaming/vulkan-frames.csv)

| 后端 | 原始几何 | 光栅可见性 ms | G-buffer 解析 ms | Hybrid 光照 ms | RR ms |
| --- | --- | ---: | ---: | ---: | ---: |
| DX12 | Tileink 原始 | 0.883 | 0.555 | 7.473 | 2.547 |
| DX12 | RTX 原始 | 0.878 | 0.660 | 8.423 | 2.513 |
| Vulkan | Tileink 原始 | 0.870 | 0.521 | 7.754 | 2.463 |
| Vulkan | RTX 原始 | 0.872 | 0.661 | 8.508 | 2.398 |

以上阶段使用算术平均值。原始精度下，DX12 的 RTX 相比原版每帧多 0.997 ms，其中光照阶段多 0.950 ms。相比旧 RTX，平均帧时变化 -1.2%，显存变化 +1.8 MiB。Vulkan 的 RTX 相比原版每帧多 0.815 ms，其中光照阶段多 0.754 ms。相比旧 RTX，平均帧时变化小于 0.1%，显存变化 +1.7 MiB。时戳无法把硬件遍历、求交和材质着色的各自贡献分开。短序列存在轮间波动，小幅变化不视为稳定加速。

### 哪些工作被省掉了

316 个实例共用 174 份网格，总计 5,398,414 个三角形。树枝 46,712 个、树叶 26,644 个三角形，各放置 72 次。其余 172 份网格静止。相机精度为 0.25 像素时只有一个实例可安全选择较粗页面。总数减少到 5,397,134，约降低 0.024%。启用 RTX 时唯一簇数从 6,071 变为 6,006。

首帧创建 943 份模板，后续不重复创建。每帧 1,797 个动态簇都需要更新，其中 854 个使用带透明度微贴图的直接构建。静态部分已经能在旧版复用，局部更新的收益取决于每帧只有一部分簇改变。专项测试用两个实例共用三个动态簇，实测连续六次更新数为 3、1、0、1、3、0，并对每个三角形的命中和距离做了检查。

[DX12 计数](rtx-mega-geometry/streaming/dx12-activity.csv) · [Vulkan 计数](rtx-mega-geometry/streaming/vulkan-activity.csv)

### 换页和显存

原生工作进程内，在 0.25 与 0.0000001 像素间交替切换以强制细化或回退。两端的 RR 历史索引从 0 连续到 6。保留 64 MiB 空闲页时，RTX 首帧上传 86,412 字节的简化页，再次选中它时为零。预算改为零后，该页一旦空闲即释放，重新选中时再上传 86,412 字节。这里的上传计数仅覆盖简化页，原始网格和姿态同步另计。

切换同一简化页的光追结构时，原版与 RTX 分别使用 74,624 和 86,412 字节的顶点及索引。切到 RTX 只重新上传 27,148 字节的索引，切回原版上传 15,360 字节。对应的静态底层加速结构分别为 75,648 和 113,536 字节。对原始精度发送残留的 20 像素误差和零缓存预算，两后端仍保留 5,398,414 个三角形，简化页数均为零。

[DX12 换页](rtx-mega-geometry/streaming/dx12-transitions.json) · [Vulkan 换页](rtx-mega-geometry/streaming/vulkan-transitions.json) · [DX12 切换](rtx-mega-geometry/streaming/dx12-switch.json) · [Vulkan 切换](rtx-mega-geometry/streaming/vulkan-switch.json)

## 画质与异常点复核

无降噪的 1 SPP 测试逐像素比较线性 RGB。RR 和 256 SPP 使用非负 RGB 分量 `x / (1 + x)`，在转换到 sRGB 之前计算。坐标从左上角起算，区域为半开区间。金属球取 (798,481) 到 (1121,810)，水面取 (705,915) 到 (1090,1080)，树叶取 (1460,0) 到 (1920,320)，柱子阴影取 (285,421) 到 (358,527)。

- 默认 Tileink 原始精度与上版两端各 20 帧 RR 浮点输出逐字节一致。所有 20 帧序列的 RR 历史索引连续。相同精度下比较原版与 RTX，每后端前 10 帧的 20,736,000 个 RAW 像素中，DX12 有 6 个、Vulkan 有 4 个像素变化。金属球、水面和柱子区域完全一致。独立 RAW 渲染使用的采样与 RR 输入可能不同。
- 与同一方案的原始几何相比，0.25 像素 LOD 在 DX12 和 Vulkan 前 10 帧分别有 1,087 和 1,092 个 RAW 像素变化，包含金属球、水面与柱子。真实几何简化仍会改变少量光路。
- 第 10 帧以同后端 Tileink 原始几何、256 SPP、无降噪结果为参考。256 SPP 自动采用 Integrated 直接光，1 SPP 用 Deferred。参考图用于同引擎几何对照，存在残余采样噪声。

| 后端 | 方案 | RR 全图 PSNR dB | 金属球 MAE | 水面 MAE | 柱子 MAE | 256 SPP 全图 MAE |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | Tileink 原始 | 33.399 | 0.009235 | 0.003363 | 0.004289 | 0.00000000 |
| DX12 | RTX 原始 | 33.395 | 0.009237 | 0.003373 | 0.004275 | 0.00000004 |
| DX12 | Tileink 0.25 px | 33.395 | 0.009239 | 0.003367 | 0.004290 | 0.00000088 |
| DX12 | RTX 0.25 px | 33.387 | 0.009251 | 0.003392 | 0.004293 | 0.00000092 |
| Vulkan | Tileink 原始 | 33.388 | 0.009246 | 0.003378 | 0.004312 | 0.00000000 |
| Vulkan | RTX 原始 | 33.391 | 0.009237 | 0.003378 | 0.004309 | 0.00000004 |
| Vulkan | Tileink 0.25 px | 33.398 | 0.009246 | 0.003362 | 0.004307 | 0.00000088 |
| Vulkan | RTX 0.25 px | 33.395 | 0.009244 | 0.003366 | 0.004307 | 0.00000092 |

- 旧 RTX 对新版 RTX 的 20 帧无降噪比较里，各后端的 41,472,000 个像素中均有 7 个像素改变。RR 输出差异更广，DX12 从第 13 帧、Vulkan 从第 3 帧开始。差异最大的水面高光另渲染了 256 SPP 参考。DX12 第 20 帧 (719,1030) 的 RGB 平均绝对误差从 0.3721 降至 0.2391，水面区域由 0.002996 降至 0.002925。Vulkan 第 15 帧 (718,1005) 则从 0.1187 增至 0.4010，水面区域由 0.003013 增至 0.003037。局部高光仍有波动，不能宣称 RTX 每像素都更接近参考。
- [双后端射线测试](../../tests/sampling_query/shared_lod.rs)核对屏幕外遮挡、从两面命中的反射查询、阴影线段最大长度、变形顶点、换页后的重投影和释放。覆盖所测场景，未验证所有镜面放大率、极端几何或其他显卡。

| 数据 | DX12 | Vulkan |
| --- | --- | --- |
| RR 两两比较 | [数据](rtx-mega-geometry/streaming/dx12-rr.csv) | [数据](rtx-mega-geometry/streaming/vulkan-rr.csv) |
| RAW 变化像素 | [数据](rtx-mega-geometry/streaming/dx12-raw.csv) | [数据](rtx-mega-geometry/streaming/vulkan-raw.csv) |
| 256 SPP 参考 | [数据](rtx-mega-geometry/streaming/dx12-ref.csv) | [数据](rtx-mega-geometry/streaming/vulkan-ref.csv) |
| 旧 RTX 与新 RTX | [数据](rtx-mega-geometry/streaming/dx12-rtx-change.csv) | [数据](rtx-mega-geometry/streaming/vulkan-rtx-change.csv) |
| 水面高光 | [数据](rtx-mega-geometry/streaming/dx12-peak.csv) | [数据](rtx-mega-geometry/streaming/vulkan-peak.csv) |
| 浮点输出哈希 | [数据](rtx-mega-geometry/streaming/dx12-hashes.csv) | [数据](rtx-mega-geometry/streaming/vulkan-hashes.csv) |

[旧版基线与手工分簇](rtx-mega-geometry.md) · [Blender 设置](../../scripts/blender/README.md) · [归档文件校验值](rtx-mega-geometry/streaming/blender-build.json)
