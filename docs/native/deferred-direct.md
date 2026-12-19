# Hybrid 光栅直接光与光追对照

> 本页记录旧版双阶段实验，供复测对照。当前实现已融合直接光与光追，现有参数和帧记录见[新版报告](hybrid-fused.md)。

在 [Studio 或原生视口](live-rays.md) 选择 Hybrid → Direct lighting → Deferred，可以让首个可见表面单独计算直接光。**建议保留 Integrated 为默认值。** 小规模点光、聚光和方向光场景可以用 Deferred 减少低采样选灯噪点。仅由 HDRI 与发光网格照明的场景在这次测试中没有稳定的性能收益。

[场景及逐阶段 CSV](deferred-direct.csv) · [三灯对照 CSV](deferred-lamps.csv) · [光栅可见性](hybrid-gbuffer.md) · [场景来源和参考图](native-hdri.md)

## 每一帧如何分工

1. 沿用 Hybrid 的光栅深度与三角形 ID，解析出命中位置、法线和材质索引。固定机位和几何满足条件时直接读取已有 G-buffer。
2. [Deferred direct](../../src/shaders/sampling/scene/deferred.hlsli) 是读取 G-buffer 的计算着色器。它从像素中心恢复观察方向，不再发射相机射线。有效解析光源（含矩形光）最多 8 个时，逐一计算方向光、点光和聚光，向有贡献的光源发射阴影射线。多于 8 个时整组保留光源树采样。8 是本次控制阴影射线数的上限，未针对硬件调优。
3. 矩形光、发光网格和 HDRI 继续使用原来的光源树与多重重要性采样。抽到已逐灯计算的光源时，这次随机估计贡献为零，保留其他光源的原始概率。混合照明仍可能有噪声。
4. [Ray transport](../../src/shaders/sampling/scene/reference.hlsli) 在有效像素只合成一次首表面直接光。发光表面、背景、互补的 BSDF 命中、反射、间接光和折射继续由积分器处理。实体介质边界和介质内路径保留原有计算。灯光与遮挡每帧重算，不跨帧复用光照。
5. 两个阶段通过同一设备上的 RGBA32F 纹理交接，RGB 为线性直接光，A 标记有效性，无中间 CPU 读回。仍有一次额外提交，两个阶段各自读取首表面材质。纹理逻辑大小分别为 31.64、56.25、126.56 MiB。峰值显存还包括分配粒度等开销。

以下为首版边界。当前实现参见[实时光照](live-rays.md)、[降噪](hybrid-filtered.md)和[缓存](hybrid-nrc.md)。首版适用范围为原始输出、固定预算 1 至 4 SPP 的 Hybrid Megakernel。启用实际自适应分配、时域复用、辐射缓存、降噪、路径引导或焦散分支会使用 Integrated。没有有效光源或光栅可见性不可用时也不运行新阶段。带裁剪遮罩、混合顶点布局或 GPU 变形的模型仍可走原有兼容路径。检查帧记录中的 `Deferred direct` 可确认是否生效。

## 原场景实测

RTX 4090，驱动 621.47，Release，原生分辨率，无超分辨率、降噪、ReSTIR 或缓存。汽车、腕表、客厅、中庭沿用各自分辨率的 Blender Cycles 512 SPP 参考。每个后端的两种模式使用同一可执行文件，轮换测试顺序。相机沿 X 平移 0.01 个场景单位，循环 A、B、B、A，预热 12 帧再测 24 帧。只在原机位 A 对照 Cycles，平移机位 B 只比较两种实现。

每格为 Integrated → Deferred，按四个场景等权平均。P50、P95 先在各场景内统计 GPU 提交耗时总和，包含光栅、解析、光照、传输和显示转换。显存为计时帧结束后设备上报的使用量峰值。RMSE 使用显示变换前的线性 RGB。CSV 中 `fps` 是同步等候 GPU 的视口循环吞吐，不包含读回和操作系统呈现。

| SPP | 后端 | 分辨率 | GPU P50 毫秒 | GPU P95 毫秒 | 峰值显存 MiB | 对 Cycles 的 RMSE |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | DX12 | 1080p | 12.32 → 12.53 | 12.64 → 12.84 | 369.9 → 404.0 | 0.62991 → 0.62991 |
| 1 | DX12 | 1440p | 21.51 → 21.87 | 21.84 → 22.20 | 520.4 → 580.8 | 0.63264 → 0.63264 |
| 1 | DX12 | 4K | 48.12 → 48.86 | 48.87 → 49.61 | 940.9 → 1068.8 | 0.62895 → 0.62895 |
| 1 | Vulkan | 1080p | 12.90 → 12.82 | 13.02 → 13.08 | 450.4 → 484.2 | 0.62986 → 0.62986 |
| 1 | Vulkan | 1440p | 22.59 → 22.25 | 22.83 → 22.62 | 600.4 → 660.5 | 0.63260 → 0.63260 |
| 1 | Vulkan | 4K | 50.49 → 49.97 | 51.19 → 50.72 | 1021.6 → 1149.1 | 0.62858 → 0.62858 |
| 4 | DX12 | 1080p | 51.23 → 51.44 | 51.47 → 51.78 | 370.1 → 404.3 | 0.28543 → 0.28543 |
| 4 | Vulkan | 1080p | 53.61 → 52.46 | 53.95 → 52.69 | 450.4 → 484.2 | 0.28544 → 0.28544 |

- 1 SPP 的 24 对中，DX12 的 GPU P50 全部上升，配对变化率中位数为 +1.55%。Vulkan 有 10 对下降，中位数为 −1.08%。4K 时，DX12 传输阶段平均节省 1.54 毫秒，直接光阶段平均花费 2.28 毫秒。Vulkan 分别为 2.29 和 1.77 毫秒。
- 1 SPP 原机位两条路径的最大绝对误差为零，平移机位的 RGB32F 文件也逐字节一致。1080p、4 SPP 的 8 对在原机位的最大配对 RMSE 为 4.16×10⁻⁸，最大单通道差为 1.53×10⁻⁵。分开累加直接光改变了浮点求和顺序。复跑 4 SPP 的 8 对，另取 4 个计时帧核对图像，原机位指标与首次一致。平移机位最大配对 RMSE 为 4.17×10⁻⁸，无任一通道差超过 0.01 的像素。CSV 的 `shifted_rmse` 和 `shifted_outliers` 使用这次复核值，1 SPP 由字节一致直接记为零。
- 1080p 从 1 到 4 SPP，两种实现相对 Cycles 的 RMSE 均下降约 49% 至 64%。这些是同一采样序列的两个预算点，不能推断一般收敛率。原场景依靠环境和发光网格，两种模式在这里沿用相同的随机采样。
- 1 SPP 的新路径在 1080p 有 8/8 组 GPU P95 低于 16.67 毫秒，1440p 只有 2/8 组，4K 为 0/8。没有包含游戏逻辑、动画、资源流送或呈现。部分测量期间 CPU 在编译测试程序，短序列和单张显卡也限制了对小幅差异的解释。

## 三灯客厅的可控实验

在 1080p 客厅副本中关闭环境、自发光和二次反弹，保留几何、材质和光追遮挡。按世界坐标放置三盏不同颜色的点光。分别用原积分器只开一盏灯，以双精度在线性空间相加，得到同一 BRDF 和可见性算法的可加性基准。它可以检测遗漏、重复贡献与随机选灯的误差，无法独立验证 BRDF 或阴影算法本身。这个机位的灯光已经改变，不使用原始 Cycles 图作基准。

1 SPP 时，DX12 和 Vulkan 的原路径 RMSE 约为 0.06517，逐灯计算后均为约 2.81×10⁻⁹，最大单通道差小于 4.11×10⁻⁷。墙面和靠垫的随机选灯噪点明显减少。这个结果只覆盖直接光，不能推及全局光照、软阴影、折射或抗锯齿。

每个后端各模式测两次。48、240 帧按 Integrated、Deferred、Deferred、Integrated 排列。960 帧对调顺序。表内每格为两次独立运行的分位数或显存峰值平均，原始尾延迟见 [CSV](deferred-lamps.csv)。

| 每次帧数 | 后端 | GPU P50 毫秒 | GPU P95 毫秒 | GPU P99 毫秒 | 峰值显存 MiB |
| ---: | --- | ---: | ---: | ---: | ---: |
| 48 | DX12 | 1.269 → 1.548 | 1.277 → 3.451 | 1.282 → 3.793 | 354.8 → 388.9 |
| 48 | Vulkan | 1.289 → 1.486 | 1.296 → 1.495 | 1.298 → 7.405 | 370.9 → 404.7 |
| 240 | DX12 | 1.208 → 1.502 | 1.241 → 1.508 | 1.244 → 1.510 | 354.8 → 388.9 |
| 240 | Vulkan | 1.255 → 1.445 | 1.262 → 3.801 | 1.266 → 3.810 | 370.9 → 404.7 |
| 960 | DX12 | 1.206 → 1.470 | 1.214 → 1.508 | 1.217 → 1.510 | 354.8 → 389.2 |
| 960 | Vulkan | 1.225 → 1.411 | 1.231 → 3.594 | 1.234 → 3.605 | 370.9 → 404.7 |

在 960 帧的两组测试中，逐灯计算的 GPU P50 平均增加约 0.26 毫秒（DX12）和 0.19 毫秒（Vulkan）。两条路径均为 1 SPP，但逐灯计算最多发出三条点光阴影射线。显存增加约 34 MiB。三轮成像结果按后端和模式逐字节一致。

尾部耗时存在波动。48 帧首轮 DX12 的一次 Deferred P95 达到 5.35 毫秒，Vulkan 的一次 P99 达到 13.32 毫秒。Vulkan 在 240 帧和调换顺序的 960 帧中，第一次 Deferred 运行的 P95 分别为 6.18 和 5.77 毫秒，第二次分别为 1.42 和 1.42 毫秒。额外一次 960 帧 Vulkan 诊断中，按约 100 毫秒间隔采集设备状态，第一次 Deferred 在负载上升时从 345–510 MHz 回升至 2670 MHz，P99 为 13.13 毫秒。第二次全程为 2670 MHz，P99 为 1.42 毫秒。现象与设备从低频恢复相符，采样粒度不足以逐帧归因。固定预热 12 帧没有隔离所有启动波动，尚不能保证稳定尾延迟。

下一步优先尝试把首表面材质解码与直接光求值合并，减少重复读写。评估是否默认启用时，应同时测量少量解析灯与 HDRI 共存、移动遮挡物、动态灯光和不同设备下的尾延迟。

## 复现

先按[场景库说明](native-hdri.md)构建含 12 组导出的 library。测量程序要求输出目录不存在。以下示例在 PowerShell 仓库根目录执行，复用场景库并写入新目录。

```powershell
$lib = "artifacts/native-hdri/library"
$run = "artifacts/direct-repro"
$bin = "$run/bin"
New-Item -ItemType Directory -Path $bin | Out-Null
cargo build --release --example reference_trace
Copy-Item target/release/examples/reference_trace.exe "$bin/dx12.exe"
cargo build --release --example reference_trace --no-default-features --features vulkan
Copy-Item target/release/examples/reference_trace.exe "$bin/vulkan.exe"
python scripts/reference/direct_sweep.py $lib $bin "$run/direct-1"
python scripts/reference/direct_sweep.py $lib $bin "$run/direct-4" --spp 4 --heights 1080
python scripts/reference/direct_lamps.py $lib $bin "$run/direct-lights"
python scripts/reference/direct_lamps.py $lib $bin "$run/direct-lights-long" --frames 240
python scripts/reference/direct_lamps.py $lib $bin "$run/direct-lights-reverse" --frames 960 --deferred-first
$env:TILEINK_DIRECT_RESULTS = $run
python -m unittest discover -s scripts/reference -p test_direct.py
```

[测量脚本](../../scripts/reference/direct_sweep.py) 校验光栅、解析、直接光与传输阶段是否实际执行。[三灯实验](../../scripts/reference/direct_lamps.py) 输出线性参考、两种模式的 RGB32F 与时序 CSV。用 [Blender 转换脚本](../../scripts/reference/images.py) 生成同一 Standard 显示变换的预览。画质数值来自原始浮点结果。
