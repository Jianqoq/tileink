---
title: 独立采样
---

# 独立采样

`tileink::scene3d::sampling` 负责决定取多少样本、从哪里取、每个样本的概率和权重。仅创建计划不会提交 GPU 任务。常规 3D 视口和 Studio 保持原来的无光照行为。

## 用地址取样

一次取样由种子、帧号、像素、用途、反弹层、维度和样本序号确定。把需要独立的随机变量放到不同维度。标量与二维取样的第一坐标相同，复用时直接取二维结果。Z++ 的三维点使用独立的三维构造。

```rust
use tileink::scene3d::sampling::{
    Address, Allocation, Domain, SamplingError, SamplingPlan, Sequence, Sequences,
    distribution::Direction,
};

fn draw() -> Result<Option<[f32; 3]>, SamplingError> {
    let routes = Sequences::default()
        .with(Domain::Camera, Sequence::ZPlusPlus)
        .with(Domain::Reservoir, Sequence::Pcg);
    let plan = SamplingPlan::new(42, routes, Allocation::Fixed(8))?;
    let frame = plan.frame(7);
    let addr = Address::new([310, 120], Domain::ScatterDirection).at(1, 0);
    Ok(frame.sample_2d(addr, 3)
        .and_then(|uv| Direction::Cosine.sample(uv))
        .map(|s| s.value))
}
```

默认序列为 Owen 扰动的 Sobol。还可按用途选择 PCG、时空蓝噪声 STBN 或 Z++。同一次取样只运行所选序列。STBN 使用三张独立的标量秩掩码，适合小样本数，固定平铺周期为 32。使用前通过 `SamplingDevice::blue_noise` 上传，多个视口可以共享同一设备的不可变表。

## 选择分布和权重

| 需求 | 接口 |
| --- | --- |
| 取圆盘、球面、半球或余弦方向 | `distribution::disk`、`Direction` |
| 按权重选一项 | `Cdf` 用一维查找，`AliasTable` 用二维常数时间查找 |
| 二维权重图 | `Grid` 先选行再选列，`Slices` 用等质量矩形连续取样 |
| 合并不同策略 | `Mis` 在同一测度下计算平衡或幂启发式权重 |
| 随机终止 | `roulette` 返回存活补偿系数，终止时返回零 |
| 复用候选 | `Reservoir` 维护权重和代表样本，`Gate` 检查表面兼容性 |

`Slices::sample` 直接接收 `sample_bits` 的 32 位结果。它返回矩形内部的实际面积密度。计算 MIS 时，应反查同一分布的 `pdf`。合并候选要在接收点重算目标函数。重复来源、支持集不同或遮挡变化可能引入偏差。

## 预算与历史

固定模式不需要分配缓冲。自适应模式按 8×8 块分配，边界只统计有效像素。开发者设置最小值、目标均值、最大值、探索下限和变化增益。块内预算总数等于有效像素数乘目标均值。容量决定帧间地址跨度，调整目标不会让两帧共用地址。

CPU 可用 `budget::History`，GPU 可使用 `GpuBudget` 的两个实例交替读写。首帧使用独立的先导样本。后续提供从当前像素指向上帧的像素位移。运动纹理的 W 通道大于零表示通过了接收面的验证。镜头切换、视图重建或不连续帧必须重新开始。各个视口独立持有历史和 `TimeController`，只向控制器提供已完成的 GPU 耗时。

低样本数下，历史可能从未命中稀有亮点。自适应分配对此没有误差保证。建议以固定模式作对照。

## ReSTIR 路径复用

每个视口独立持有 `Restir` 或 `GpuRestir`。策略使用相同的帧、表面和候选接口，选择时先确定要估计的积分。

| 策略 | 适用范围 |
| --- | --- |
| `Direct` | 同一端点测度的直接贡献 |
| `Indirect` | 次级顶点重连，按立体角变化校正 |
| `Path` | 随机重放与几何重连 |
| `Enhanced` | 直接与间接路径同池，互选邻居、双向足迹、双运动矢量及重复分数 |

```rust
use tileink::scene3d::sampling::restir::{Frame, Restir, Settings, Strategy};

fn estimate(input: &Frame) -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = Settings::new(Strategy::Enhanced);
    settings.duplication = None;
    let mut view = Restir::new(settings)?;
    let estimates = view.run(input)?;
    println!("{:?}", estimates[0].rgb);
    Ok(())
}
```

连续帧要复用同一个视图实例，切换相机或重新分配候选标识时更新 `generation`。候选密度应包含选中路径类别的概率，随机终止也要计入次数。增强版的 RGB 已按各候选的贡献合成。不要再乘一次样本权重或叠加独立的直接光估计。

小型可枚举候选表可用 `GpuRestir` 与 CPU 逐像素核对。大候选域用 CPU 的 `Restir::run_with` 或 GPU 的 `GpuSparse`，按需计算 32 位 key 对应的路径。接入方提供生成、重放和求值函数，处理实际场景求交、可见性和概率。

### GPU 常驻模式

- 在 `resident` 中用 `GpuDistribution` 从纹理权重构建 CDF、二维网格、别名表或等质量切片。别名表最多 1024 项，切片最多 16 层。`GpuTiles` 用整表有效标记拒绝概率丢失的候选池。
- `GpuController` 接收已完成的时间，再把目标直接传给 `GpuBudget::controlled`。分配图可以交给 `GpuSparse`。
- 纹理按高度堆叠单位法线与深度、表面标识、两组运动向量和自定义数据。动态场景交替使用两张纹理，直到下一帧提交前保留前一张。路径候选只保存当前代表，开启时间历史时每像素三个池共 192 字节，重复评分另占 16 字节。
- `compact_replay` 可在每个 8×8 组内按深度压缩未完成的任务。短路径上同步成本可能超过收益，默认逐线程重放。`settings.enhancements = Enhancements::ALL.without(Enhancements::FOOTPRINTS)` 可单独停用足迹判定。其他开关包括 `PAIRS`、`FORCE_NEE`、`ALTERNATE` 和 `MARGINALIZE`。

默认增强策略根据样本复制情况缩短历史，有偏差风险。设为 `None` 可关闭此项并固定历史上限。更多原理见 [ReSTIR PT Enhanced 论文](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/)。

## GPU 场景查询

用 `device.supports_ray_queries()` 检查 DXR 1.1 或 Vulkan 内联射线查询能力。Vulkan 还需要存储缓冲区数组的非统一索引，呈现设备需请求 `PresentationOptions::ray_queries`。示例中的 `scene` 就是绘制时使用的 `Scene3D` 或 `pbr::Scene`，`target_id` 是目标实例的场景 ID 或 `motion_id`。相机需使用有限远平面，裁剪深度为 0 到 1。

```rust
use tileink::scene3d::sampling::{
    SamplingDevice,
    restir::{Settings, Strategy},
    scene::{CameraFrame, GpuSceneSampler, QueryCache, QueryFlags},
};

let device = SamplingDevice::new(&context);
let mut cache = QueryCache::new(&device);
let settings = Settings { compact_replay: true, ..Settings::new(Strategy::Enhanced) };
let mut sampler = GpuSceneSampler::new(&device, [640, 360], settings, 3)?;
for (i, view_projection) in cameras.into_iter().enumerate() {
    let view = scene.queries(&mut cache, |id| QueryFlags {
        endpoints: id == target_id,
        ..QueryFlags::default()
    })?;
    let _job = sampler.run(view, CameraFrame {
        view_projection, number: i as u32, generation: 0,
        draws: 4, candidates: 1, allocation: None,
    })?;
    let reservoirs = sampler.texture();
}
```

绘制和查询共享索引网格。先提交骨骼或形态变形，再准备查询视图。用 `view.instance_id(hit)` 还原场景 ID，槽位可能变化。遮罩为零会排除实例。`Scene3D::tracked_queries` 可按改动日志更新默认策略下的刚体。带回调的接口会逐一检查实例。`RayLod` 可限制距离、误差和页预算，磁盘缺页时在后台读入，期间继续用完整粗层。需要精确拓扑时先轮询 `mesh.prefetch_exact()?`，直接请求未预取的原网格可能等待磁盘。

每个查询缓存通过 `cache.policy.tlas.mode` 选择顶层结构，默认 `TlasMode::Standard`。需要 PTLAS 时显式指定 `TlasMode::Partitioned`，分组容量 `group_size` 默认为 256。可用 `device.supports_partitioned_queries()` 检查能力，设备不支持或分区数超限会返回错误。通过 `view.tlas_mode()`、`view.stats().partitions_touched_upper_bound` 和 `view.acceleration_bytes().total()` 检查模式、更新范围及显存。

每个查询缓存默认使用普通 TLAS。游戏可以在加载关卡时检查设备能力，明确选择 PTLAS。只要调用方没有更改模式，实例数量、运动比例和帧时间都不会改变选择。实例更新、容量不足或达到更新次数上限时，仍可更新或重建同类型的结构。开发者显式更改模式需要完整构建，建议放在加载阶段。

两种结构共享 BLAS。增删一批刚体时可以复用空槽，只上传受影响的实例。PTLAS 在完整构建时按 Morton 码分组，在容量内增量更新。大量实例同时移动时建议实测两种模式。

`cache.policy.growth` 可选 `Growth::Exact`、`Step`、`Balanced`（默认增长 12.5%，向上对齐 4 个槽位）或 `Percent(100)`（翻倍）。`min_capacity` 单独设置最低容量。预留槽引用有效 BLAS 并设置零遮罩，扩容时重建 TLAS。用 `view.capacity()` 和 `view.stats()` 查看容量、更新类型与上传量。GPU 大小报告就绪后可用 `cache.compact_static()?` 安排静态 BLAS 压缩。连续帧中通过上一帧变换和变形顶点计算重投影，储备池仍会复查已选路径。结构变化会重置历史。

### 独立主可见性

只需要最近命中时，创建一次 `GpuVisibility::new(&device, size)?`，逐帧调用 `run(view, camera)`。设置 `PrimaryCamera::reverse_z` 支持反向深度和无限远投影。`hits()` 在四个竖排平面中保存法线与距离、实例与三角形编号和重心坐标、像素运动、世界位置和有效位。

- `enable_motion()` 记录刚体、骨骼和形态变化。`enable_surfaces()?` 输出 3×3 图集，包含世界空间切线基、顶点色、四套 UV 与梯度。
- `set_materials(atlas, materials)?` 同时开启表面重建并生成 4×4 参数图集。材质变化后重新设置。这里不计算光照或降噪。
- `inspect(Some(DebugView::Barycentrics))?` 启用单独诊断图，`inspect(None)?` 关闭。以上阶段共享一次主查询。

完成首次提交后，固定拓扑实例可用 `cache.gpu_transforms(&rows)?` 接收三层 RGBA32F 仿射行，按命中槽顺序排列。变形角色应先提交骨骼与形态更新。GPU 检测变化并生成原生描述符，PTLAS 更新只提交变换或姿势改变的记录。普通 TLAS 在容量匹配时复用顶层存储，队列屏障保证之前的查询先完成读取。超出容量或切换布局需要重建。PTLAS 的 Morton 分组也在 GPU 上执行，分区内次序可能变化。稀疏更新统计给出触及分区数的上界。CPU 仍负责拓扑、资源分配和调度。

配置阶段可以用 `set_packed_surfaces(true)?` 选择四平面压缩属性，或用 `request_materials` 选择四平面 `MaterialOutput::Core` 和按像素需求掩码。对大范围 UV 或精度敏感数据保留全精度。把可见性对象传给 `GpuSceneSampler::with_visibility` 后，每帧只调用采样器，`visibility()` 返回共用结果。可选 `detail_budget(Some(min))?` 使用粗糙度和法线偏差分配采样次数，不能同时指定外部预算。

固定拓扑可用 `edit_transforms` 按槽提交稀疏变换。`run_queued` 在不透明或仅常量裁切场景直接查询。使用透明度贴图时，GPU 抽取 64 个位置。有效射线少于 16 条且覆盖至少三个有符号主轴时，压缩射线并按区间和方向分组。其他情况按屏幕坐标追踪。两条路径都会检查完整输入。建议与直接查询对比成本。

内置场景采样器的单段和多段路径每个蓄水池都用三层。第二层输出估计可见性和年龄，第三层缓存选中的端点编号和重放签名。多段路径在新接收点重放前缀并复查遮挡。自定义回调用四层。

首次采样前可调用 `sampler.prewarm_transforms(TransformStream::Local)`，把下一帧的变换管线编译移至首帧。按实际提交方式选择 `Local`、`LocalDirty`、`World` 或 `WorldDirty`。

每帧一次提交覆盖主射线、接收点、候选、重放、遮挡和时空复用。可将分配纹理传给 `allocation`。结果第二个平面存放可见率估计和历史年龄，`read()` 仅供调试。改变相机机位时可复用历史，切镜时递增 `generation`。

内置估计器把标有 `endpoints` 的实例三角形作为连接目标，按均匀方向重放中间线段，双面求交，材质场景支持 MASK 裁切。BLEND 的最近命中阈值默认为 0.5，终点按覆盖率加权，连接线段和 `GpuQueries::transmittance` 逐层累乘 1 − α。直接、间接、路径、增强四种配置分别使用一段、两段、固定段数和混合段数。独立查询可用 `GpuQueries`。自定义采样可用 `GpuSparse::new_scene` 和 `run_scene`。这些接口只计算几何采样，不给场景添加光照或降噪。

### 增量更新和时间预算

- 首次提交后可用 `cache.gpu_dirty_transforms(&rows, &slots)?`。保留完整的三层变换图，第二张 RGBA32F 纹理的 X 列出全部变化的零基实例槽。负值填充，重复索引只处理一次。布局重建、版本回绕或姿势变化时仍可能读取全表。拓扑变化时重新提交场景。
- `GpuDistribution` 的 Grid 在完整 `update` 后可调用 `update_rows(&weights, &changed)?`。标记图为 1×高度，X 非零表示重算该行。只重扫变动行的水平前缀，再对全部行重算概率与有效性。
- `sampler.adaptive_budget(Some((1, 0.4)))?` 使用最少一次采样和 0.4 ms 软目标。上限来自 `CameraFrame::draws`。GPU 根据上次提交的时间戳、重投影后的方差、历史置信度和运动调节次数，切镜和无效历史回到上限。`sampler.allocation()` 提供次数、均值、方差和缩放。关闭时传 `None`。需要 GPU 时间戳，与 `detail_budget` 和外部分配纹理互斥。

## 独立验证

报告的 ReSTIR 表使用四个可精确求和的 RGB 候选，比较单次抽样和五种复用配置。静止和移动各录 16 帧，运动残差按重投影对齐。独立测试不包含真实场景的求交或光照计算。

运行 `cargo run --release --example sampling_lab -- target/sampling-dx 120`。Vulkan 使用 `cargo run --release --no-default-features --features vulkan --example sampling_lab -- target/sampling-vk 120`。然后用 `python scripts/sampling_report.py target/sampling-dx target/sampling-vk target/sampling-lab.html` 生成本地报告。采样测试中的吞吐量不代表游戏帧率。

Windows 可执行 `./scripts/run_sampling_regression.ps1 -Output target/sample-base`。再指定独立的 `-Output target/sample-new -Baseline target/sample-base` 检查两个后端的误差、GPU 中位与 P95 耗时、吞吐和逻辑显存回退。HTML 另有十组稀疏路径对照，逐项测量每个开关。独立 FP64 公式、有限域穷举和大样本统计测试只验证所覆盖的分布。

## 大世界与长时间回放

用 `SceneOrigin::near(camera_position, 256.0)?` 选择邻近的世界原点，按场景单位选择网格间隔。初始物体和相机矩阵用 FP64 输入，分别调用 `origin.model` 和 `origin.view_projection`。GPU 动画流可用 `SceneOrigin::world_rows` 生成三行仿射数据和一行平移残差，将它们按槽位分成四个垂直排列的 RGBA32F 平面，交给 `cache.gpu_world_transforms(&rows, origin, dirty)?`。换格后全部槽位重新求值，历史失效。着色器命中位置都相对该原点。世界坐标流为每个活跃实例保留 24 字节的最近有效绝对平移。

默认逐像素反馈。用 `sampler.adaptive_budget_at(Some((1, 0.4)), FeedbackRate::Quad)?` 可以改成每个 2×2 小块共享次数。重投影每帧轮换代表像素，方差跟踪整块均值，每条射线的随机数和可见性仍独立计算。`allocation()` 返回宽高分别除以二并向上取整的预算纹理。细小遮挡变化可能较迟反馈。

在支持硬件射线查询的 Windows 设备上运行 `python scripts/query_regression.py target/query-base`，然后用 `python scripts/query_regression.py target/query-next --baseline target/query-base/summary.json` 比较。每项默认测 1003 帧，记录 FPS、GPU 中位、P95、P99、最大耗时和堆用量，保留每帧计时。按同一台设备、同一驱动和电源配置比较。吞吐量不包含光照积分、降噪和呈现。加上 `--max-frame-ms` 可检查单帧上限，包括飞行场景的预热帧。`--max-first-gap-ms` 单独限制飞行场景第 0 帧和第 1 帧完成时间的间隔，包含 CPU 准备。报告分别列出运动与重建位置误差。

在有 `nvidia-smi` 的 Windows 机器上，可用 `python scripts/query_cold_start.py target/startup-study/final --baseline target/startup-study/before` 检查冷启动。两个目录各需预先放置 `dx12/query_flight.exe` 和 `vulkan/query_flight.exe`，基线目录先独立运行同一脚本生成数据。每次用独立的应用缓存和新进程，保留驱动缓存。默认每端 100 次，报告首帧、每次最慢帧和全部帧的 GPU 分位数，并检查着色器摘要和计算结果。运行时按批准备缺失管线，同一批只验证一次 DXC，最多并行编译六个着色器。独立原生管线可并行创建，全部成功后再发布。

## 加载场景时预编译

DX12 和 Vulkan 可以在资源加载时编译接下来要用的动态计算管线。采集时在同一设备上执行完整的代表性场景，包含动画和打算使用的 TLAS 或 PTLAS。只记录成功提交的动态内核，重复布局只收录一次。预编译不创建场景、不推进采样历史。RGBA32F 初始数据直接通过纹理传输上传。

```rust
// 开发时，在第一笔场景提交之前开始采集。
ctx.begin_pipeline_capture()?;
// 按正常流程加载和运行场景。
let manifest = ctx.finish_pipeline_capture()?;
std::fs::write("forest.pipelines", manifest)?;

// 之后的进程在创建同后端设备后加载可信清单。
let planned = ctx.start_pipeline_warmup(&std::fs::read("forest.pipelines")?)?;
// 同时在主线程创建网格、纹理和实例。
let installed_now = ctx.finish_pipeline_warmup()?;
```

清单含应用提供的着色器源码。仅加载自己构建或验证过的清单，按后端和场景版本管理，着色器或布局变化时重新采集。清单和设备的字节码、驱动管线缓存分开存放。每台逻辑设备只允许一项预热任务。首次提交优先等待本批需要的模块。其他模块可以继续在后台编译。主动调用 `finish_pipeline_warmup` 可以将等待和编译错误留在加载阶段。该调用返回本次安装的数量，已提前安装时为零。DX12 验证模式会立即等待以隔离调试消息。

通过 `start_pipeline_warmup_prioritized(&bytes, &["compose_joints", "deform"])` 指定入口名或布局键的优先顺序。实际提交优先于排队任务，已经进入驱动的编译无法被抢占。`pipeline_warmup_progress()` 返回本轮需要新增的布局数、编译成功数、失败数和已安装数。成功数包含已安装项，任务结束后返回 `None`。

### 采样输入和性能诊断

DX12 和 Vulkan 都可使用 `SamplingDevice::upload_reusable` 加载需要反复访问的静态浮点网格。它在加载时增加一张临时图和一次计算派发。单次上传使用 `upload`，GPU 生成的输入可直接绑定。

- 在创建资源前通过 `NativeContext::track_allocations()` 开始记录。`snapshot()` 包含设备上本线程跟踪到的分配、内存类型、大小、存活量和峰值。较早创建的资源、外部导入和驱动内部开销不计入。
- 在创建采样设备前调用 `ctx.set_pass_profiling(true)?`。用 `submission.wait_with_gpu_profile()?` 在提交完成时取得时间戳、资源和派发屏障区间。逻辑带宽按绑定范围或传输量估算，不能用作硬件带宽计数。性能基线应关闭诊断。
- 给 `query_flight` 指定 `TILEINK_QUERY_PROFILE=flight.json`，再运行 `python scripts/query_profile.py flight.json` 查看第 0 和第 6 帧的 CSV。`TILEINK_QUERY_ALLOCATIONS=memory.json` 可单独导出分配快照。

使用 `query_flight tlas` 复测时先设置 `TILEINK_QUERY_PIPELINE_RECORD` 为可写文件名。下一次启动时取消该变量，将 `TILEINK_QUERY_PIPELINE_MANIFEST` 设为同一文件。若修改为 `ptlas`，请另存一份清单。

### 固定实例和动态网格

场景提交成功后，局部空间中只改变骨骼或 Morph 的帧可用 `cache.gpu_poses()?`。GPU 沿用已提交的实例变换，重新计算网格边界、可见性和运动。普通 TLAS 同时复用已有描述，PTLAS 仍要更新受影响的分区。实例移动时使用 `gpu_transforms` 或脏列表，世界坐标重定位使用 `gpu_world_transforms`。跳帧和切镜后会重新写入完整的历史变换。

`BuildPolicy::pose_top_refits` 默认为 `None`，沿用 `max_refits`。只有确认形变长期局限于固定区域时，才建议单独延长顶层更新时间。底层网格的重建周期保持不变。结构始终由调用方选择。

- 逐命令诊断的 `compute_invocations` 包含工作组填充线程。设备未提供统计时该字段为空。构建命令下的 `blas` 与 `tlas` 或 `ptlas` 是子区间，不能再加到总耗时上。
- 对支持驱动编译统计的 Vulkan 设备，可在创建上下文前设置 `TILEINK_QUERY_EXECUTABLE_STATS=1`。驱动报告的寄存器数只能描述编译结果。采集会改变管线创建行为，复测性能前清除该变量。
- 分别运行两个后端的 `sampling_lab`，再用 `python scripts/query_quality.py target/dx-report target/vk-report` 检查统计和收敛。将两个后端的 Release 示例分别存放，再运行 `python scripts/query_scale.py --dx12 target/dx --vulkan target/vk --output target/scale`。两种测试都仅验证采样相关数据。
