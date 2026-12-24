# 独立采样系统

入口在 [scene3d::sampling](../../src/native/scene3d/sampling.rs)。提供采样、复用、预算管理和独立的三角形查询。[GPU 光照传输](reference-transport.md) 按需消费采样结果，支持混合、实时路径和独立参考模式。现有视口不会分配采样资源。调用示例见[使用说明](../../website/docs/architecture/sampling.md)。

[采样管线分析与性能对照](query-passes.md)记录逐资源分配、静态输入优化、按需预热及逐 Pass 时间戳。此前的[运行时审查与性能对照](query-runtime.md)包含跨格精度、临时显存回收、计算屏障和场景预编译。此前的[冷启动专项](query-cold-start.md)对照了 DX12 和 Vulkan 的编译与原生管线创建，每端每版 100 次独立启动。[上一轮复核与性能对照](query-p0-followup.md)涵盖首帧、射线队列与多段历史。此前的[采样审查与性能对照](query-p0.md)覆盖启动、单段重放和自适应队列。上一轮测试见[GPU 查询稳定性与长回放](query-stability.md)，包含相机相对坐标、低预算反馈、射线队列和两端的逐项测量。

## 数据流

```text
每视口 SamplingPlan
  ├─ Allocation::Fixed ────────────────────┐
  └─ Adaptive ← TimeController             │
       └─ 先导样本或重投影历史 → 预算图 ────┤
                                            ↓
     帧号 + 像素 + 用途 + 层数 + 维度 + 样本序号
                                            ↓
                PCG / Owen Sobol / STBN / Z++
                                            ↓
                离散或连续分布 → 候选与概率
                                            ↓
调用方选择 MIS、RIS、路径引导或随机终止
```

- `config.rs`、`sequence.rs` 和 `resources.rs` 负责地址和序列。每个域占两位。GPU 编译时只包含当前启用的算法集合，运行时根据用途选择一条路径。切换相同集合中的用途不需要重新生成着色器。固定模式下不执行分配通道。
- `distribution/` 和 `importance.rs` 负责变换及概率。CDF、别名表、二维行列分布和等质量矩形表都可以由调用方在权重变化时构建，再上传供多次读取。面积和立体角密度分属不同类型，离散概率参与条件分布时需要显式相乘。
- `reuse.rs` 提供单个蓄水池、RIS 和表面检查的基础操作。零贡献候选也计入样本数。
- `budget/` 与 `allocator.rs` 提供 CPU 和 GPU 分配。标准差和时间变化共同决定优先级。分配器沿二叉树逐层拆分每个 8×8 组的整数预算，并在每次拆分时检查左右两侧的可用范围。没有全屏原子计数或 CPU 读回。预算目标是每个块的平均 SPP，不能保证每帧的毫秒上限。完成的 GPU 耗时经平滑后调整目标，并保留小数余量。
- `diagnostics.rs`、`gpu.rs`、[sampling_lab](../../examples/sampling_lab/main.rs) 提供独立验证。常规渲染不创建测试纹理。相同设备的视口可以克隆 `SamplingDevice` 共享 STBN 表，历史和时间反馈按视口隔离。

## 光源采样

[GpuLights](../../src/native/scene3d/sampling/scene/light.rs) 准备光源。[GpuLightSampler](../../src/native/scene3d/sampling/scene/light_draw.rs) 从已有主命中抽取光源并检测可见性，返回光源信息、几何项和采样权重。多个请求可以共用 [GpuLightBatch](../../src/native/scene3d/sampling/scene/light_batch.rs)，相同的 `selection`、`index` 和 `mask` 只执行一次。

```text
引擎灯表、场景几何、线性经纬图
                ↓
     GPU 光源 BVH 与天空分布
                ↓
    主命中 或 反弹路径的最后一次命中
                ↓
    光源树遍历 或 ReGIR 网格
                ↓
    统一候选（光源叶号、UV、W）
                ↓
按光源类型还原发射点和采样密度
                ↓
      末端命中点到发射点的可见性
```

### 准备与失效

- CPU 校验并打包引擎输入，剔除黑灯，保留原始编号。位置与查询视图使用同一原点。灯的 `importance` 只调整抽样偏好。修改解析灯无需重建 BLAS、TLAS 或重发相机射线。
- [光源树](../../src/native/scene3d/sampling/scene/light_tree.rs) 最多容纳 2²⁰ 个有效叶子。每个工作组在最多 1024 个叶子内按 Morton 码排序，自底向上归并功率和范围。第二次调度归并页根。保持容量的解析灯更新会重新打包上传灯表，已有树只重算变化页与上层节点。跨容量重建。该结构采用页内排序，跨页的空间局部性受输入顺序影响。
- [MeshLight](../../src/native/scene3d/sampling/scene/mesh_light.rs) 通过稳定实例 ID 关联查询场景。每个三角形占一片叶子。CPU 只提供实例范围和常量发光值，GPU 读取当前 BLAS 使用的顶点、索引、变换及姿势流，计算世界空间三角形。单面取绕序法线，双面取绝对投影面积。采样点应用几何覆盖率，射线排除已知首尾图元。显式 MeshLight 使用逐实例常量发光。PBR 自动注册的贴图灯在每个三角形上用四点估算通量，在实际采样点和命中点读取发光纹理。查询视图标识或发光贴图所用材质版本变化时重新展开网格灯并重建合并树，保守地丢弃该灯表的旧历史。
- [GpuEnvironment](../../src/native/scene3d/sampling/scene/environment.rs) 接收已解码的线性经纬图。GPU 构建行内与跨行累计分布。纬度带按两端余弦差积分，在选中像素内均匀采样方位角和极角余弦。混入 1/64 的均匀球面提案，密度按完整混合计算，避免极亮像素附近的微小权重因浮点舍入失去支持。全黑环境不占叶子。

### 选择与校正

- `LightSelection::LightBvh` 默认按包围球、功率、距离、接收余弦和发射方向遍历。两子树估计均为零时按有效叶数拆分。叶数相差很大时分别计算两侧概率，以避免小数相减损失精度。设路径分支概率积为 q，灯数为 N。最终概率 p = 0.95 q + 0.05 / N，返回 W = 1 / p。
- `ReGir(LightGrid)` 在世界网格内为每格保留若干独立蓄水池。每个池从 N 个有效叶子中均匀抽 M 次，按正目标值 t 重采样，输出 W = N Σt / (M t选中)。命中点等概率抽一个池。候选编号和帧号使用不重叠的地址位。格内命中可能相关。网格外回退到 BVH。
- `ReGirClipmap(LightClipmap)` 将每层网格对齐世界格点，层间边长翻倍，选择覆盖命中点的最细层。相机移动时按世界格坐标循环寻址。新格立即重算，保留格按槽位轮换。换灯、换种子、改布局或帧号不连续时重建。透视相机跟随光心，正交相机跟随近裁面中心。
- 工作原理参考 [PBRT](https://www.pbr-book.org/4ed/Light_Sources/Light_Sampling)、[RTXDI](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md)。

## 场景采样与硬件射线查询

`scene::GpuVisibility` 提供可独立调用的主可见性查询。DX12 需要 DXR 1.1 与 Shader Model 6.5，Vulkan 需要启用加速结构、缓冲区设备地址和内联射线查询。无窗口设备会自动协商，创建 Vulkan 呈现设备时需请求 `PresentationOptions::ray_queries`。用 `SamplingDevice::supports_ray_queries` 确认逻辑设备能力。缺少能力时构造函数返回错误，没有 CPU 回退。

```text
绘制场景 → 共享顶点、索引和实例变换 → BLAS / TLAS 或 PTLAS
                              ↓
相机 → 主射线 → 法线、深度、表面标识、运动、位置
                              ↓
按需解析材质、抽取光源或调用光照传输
```

- `Scene3D::queries` 和 `pbr::Scene::queries` 从绘制场景直接借用网格、实例 ID（材质场景使用 `motion_id`）和当前变换。以前独立维护第二组实例会导致刚体移动后遮挡仍停留在原处。现在只在渲染场景增删或移动物体。每个独立场景可持有一个 `QueryCache`，每帧获取只读 `QueryView`。用 `QueryFlags` 指定可见掩码和连接目标，掩码为零表示跳过。命中编号通过 `QueryView::instance_id` 还原为场景 ID。
- 绘制和查询共用 GPU 顶点、索引和姿势流。查询前先提交骨骼和形态变形，再获取视图。变形后旧视图拒绝提交。不同姿势分开维护动态 BLAS。静态 BLAS 缓存在同一采样设备上，默认软预算 256 MiB，用 `set_geometry_cache_budget` 调整。完成首帧后可以调用 `cache.compact_static()?`，只采用已返回的 GPU 大小报告，下次提交执行压缩复制。预算不限制当前场景和在途帧必须保留的资源。
- 需要同一设备、非退化三角形、唯一实例 ID 和可逆仿射变换。Vulkan 需要非统一索引。两面均参与求交。`pbr::Scene` 的 MASK 在 GPU 上按基础色、插值顶点色及基础色贴图的 Alpha 裁切。最近命中和路径重放的中间顶点必须选定一个表面，BLEND 在这里按 `cache.blend_cutoff` 判定，默认 0.5。贴图使用基础级和材质 UV 变换，最多绑定 14 张不同的图集页。终点按覆盖率加权。连接线段与 `GpuQueries::transmittance` 对开区间内每个 BLEND 交点乘以 1 − α。通过 BLAS 标志确保同一图元只计算一次。不透明遮挡返回 0。这表示几何覆盖率，未模拟折射或介质吸收。普通 `Scene3D` 没有材质裁切语义，按不透明处理。
- 省略 `cache.lod` 使用完整几何。`RayLod` 通过世界包围盒距离、几何误差和每网格页预算选择完整层级，保留根页。磁盘细节页分批后台读取和解码，每批按约 8 MiB 解码数据调度。等待期间使用常驻根层或已有的完整粗层。每次准备视图时，同一个网格层级只检查一次完成状态，所有页就绪后统一替换。上传和 BLAS 构建仍在提交侧完成。必须精确匹配原始拓扑时可提前调用并轮询 `mesh.prefetch_exact()?`，返回 true 代表无需等待磁盘。未预取就直接请求原网格仍可能等待。视锥外物体也可能遮挡射线。
- 同一拓扑下，运动矢量从上次提交的姿态和相机重建。材质、裁剪或几何发生变化时，先更新场景，再重新提交依赖当前命中的抽样。
- `GpuQueries` 接收任意 GPU 射线网格。两个 RGBA32F 平面分别存放起点与最小参数、方向与最大参数。命中输出使用从 1 开始的实例、图元编号，并返回参数、迎向射线的几何法线和重心坐标。方向未归一化时参数不等于距离。
[场景查询测试](../../tests/sampling_query.rs) 覆盖网格更新、可见性、命中属性、光源抽样和路径积分。


### 独立的可见性、表面与材质阶段

[增量、波前和共享主查询的双后端实测](query-stream.md)涵盖新接口、逐项对照和 4K 验证。当前的[固定模式与复测](query-p0.md#固定模式)记录普通 TLAS 与 PTLAS 的选用方式和性能。历史版本的[百万实例更新与队列复测](query-update.md)及[布局切换和全量运动对照](query-switch.md)包含已移除的自动切换策略。

[逐阶段性能和正确性记录](query-gpu.md) 包含 DX12 与 Vulkan、普通 TLAS 与 PTLAS 的独立测试，以及百万实例和一亿独立三角形的复现命令。

`GpuVisibility` 的构造和配置只做一次，之后逐帧调用 `run`。所有启用的阶段记录到一次提交中。把同一份可见性传给 `GpuLightSampler` 或 `GpuTransport`，即可在兼容的主命中上选灯或进行光照传输。

```rust
use tileink::scene3d::sampling::scene::{DebugView, GpuVisibility, PrimaryCamera};

let mut pass = GpuVisibility::new(&device, [1920, 1080])?;
pass.enable_motion();
pass.set_materials(scene.atlas, scene.materials)?;
pass.inspect(Some(DebugView::ShadingNormal))?;
let view = scene.queries(&mut cache, |_| Default::default())?;
let job = pass.run(view, PrimaryCamera {
    view_projection, reverse_z: true, mask: 255, generation: 1,
})?;
```

相机以 [0, 1] 为裁剪深度，支持正交、透视、反向深度及无限远。传入包含所需抖动的矩阵。独立入口的相邻两次成功提交定义前后帧，切镜头时修改 `generation`。改变资产或绑定关系后重新设置材质表。无材质需求时可以只调用 `enable_surfaces()`。单纯查询命中时，所有附加阶段都可以跳过。

| 输出 | 布局与单位 |
| --- | --- |
| `hits()` | 4 个竖排 RGBA32F 平面。朝向相机的世界几何法线与近裁剪面起算的距离，零基实例槽、图元和两个重心分量，上一帧减当前帧的像素位移，世界位置和命中有效位。先读有效位。无效运动用 1e8 标记。 |
| `surfaces()` | 3×3 行优先。0 为逆转置法线与正反面符号，1 为正交切线及手性，2 为线性顶点色，3–4 为 UV0–3，5–6 和 7–8 为各组 UV 的横、纵像素差分。相邻射线与当前三角形所在平面求交求导，避免跨轮廓采到无关网格。 |
| `materials()` | 4×4 行优先。0–11 对应材质表的 12 组参数，已应用 20 个贴图槽及材质图输出。0 为基础色，1 为金属度、粗糙度、裁切阈值与工作流标志，2 为自发光参数，3 为法线缩放、遮蔽、IOR 与色散，4–11 依次为高光、清漆、绒面、薄膜、各向异性及透射、衰减、漫透射、散射。12–15 为扰动法线、清漆法线、材质与实例标识、切线。无效材质编号输出零。 |
| `debug_texture()` | 一张 RGBA32F 诊断图。可以查看 ID、网格、分区、重心坐标、深度、运动、法线、切线、顶点色、UV、足迹和材质通道。用 `inspect(None)` 释放输出。诊断图不影响命中或材质。 |

每个平面每像素 16 字节，4K 时应按需启用。图集边长受设备纹理上限约束。材质表与几何分开驻留，支持最多 14 张不同的纹理页，复用光栅的 sRGB、寻址、mip、各向异性过滤和材质图计算。法线基底优先使用资产切线，缺失时用 UV0 求导，并对退化 UV 保底。当前只输出参数，不执行光照积分、透射路径或降噪。

运动记录保存每个实例的三行矩阵和每份变形网格的一份顶点位置。刚体从原网格读取局部坐标，变形网格从上次提交的姿势读取，均使用本次命中的三角形和重心坐标。拓扑改变或跳过中间版本时放弃对应关系，遮挡显露仍由下游验证。该历史不保存场景颜色。

[九项增量更新报告](query-next.md) 包含各阶段的 DX12 与 Vulkan 计时、显存和正确性对照，以及百万实例综合压力测试。

### 增量更新

- 首次提交后可用 `cache.gpu_dirty_transforms(&rows, &slots)?`。保留完整的三层变换图，第二张 RGBA32F 纹理的 X 列出全部变化的零基实例槽。负值填充，重复索引只处理一次。布局重建、版本回绕或姿势变化时仍可能读取全表。拓扑变化时重新提交场景。
- `GpuDistribution` 的 Grid 在完整 `update` 后可调用 `update_rows(&weights, &changed)?`。标记图为 1×高度，X 非零表示重算该行。只重扫变动行的水平前缀，再对全部行重算概率与有效性。

### 按需输出与复用

固定拓扑的 CPU 稀疏变换可用 `cache.edit_transforms([(slot, model)])?`，槽号从零开始。传入重复或未知槽、非仿射或奇异矩阵会整批失败。增删、改材质、替换几何或切换回 CPU 拓扑时重新提交场景。该调用要求已完成首次构建，不能与 GPU 矩阵流混用。

在 DX12 和 Vulkan 上，只改变刚体变换、保留普通 TLAS 布局时，GPU 在一次调度中同步写入物体表、修订号和光追实例变换。每批上传 16 字节头部，每个实际变化的实例上传 4 字节槽号和 48 字节 FP32 仿射矩阵。不变的编辑不上传。材质、遮罩、网格或成员改变以及 PTLAS 分区更新仍按完整记录处理。视口的 `render_ray_transforms` 使用调用方场景顺序，底层 `edit_transforms` 使用光追命中槽号，重排场景后两者可能不同。

- `set_packed_surfaces(true)?` 将九个属性平面压为四个。法线与切线采用八面体编码，每轴 15 位，另存方向符号。其余属性使用半精度，超过 ±65504 会截断。高重复 UV、大梯度或需要精确顶点色时保留默认全精度。
- `request_materials(&atlas, &materials, MaterialOutput::Core, mask)?` 输出基础色、金属度与粗糙度、着色法线和标识四个平面。可选掩码是同设备、同分辨率的 RGBA32F，X 大于零才求值。未请求的像素与未命中像素全写零。仅减少材质阶段的工作，表面重建仍覆盖所有命中。
- `GpuQueries::run_queued` 对不透明与常量透明度测试直接发射，省去队列、预扫描和额外的派发。场景绑定了透明度纹理时，在 GPU 上从 64 个分层位置估计占用和方向。有效射线少于 16 条且覆盖至少三个有符号主轴时，队列按射线参数上限分流。同类活跃线程达到 8 个时按方向重排。每个列表从不同一端增长，新增 64 条射线的工作组时直接更新间接派发尺寸。其他情况直接按屏幕坐标追踪。两条路径都检查全量输入并输出相同的无效标记。分布估计错误只影响成本。请与直接调用 `run` 比较。

### GPU 变换输入

先提交一次常规场景，之后 `cache.gpu_transforms(&rows)` 可驱动固定拓扑实例。输入为三层竖排 RGBA32F，按零基命中槽展平，每层为仿射矩阵的一行。GPU 检查有限性、行列式与逐槽改动，保留上次有效变换并更新变化版本。首次缓存槽位元数据，之后单帧主机只需 16 字节配置，分区模式另有 32 字节间接命令头。普通 TLAS 容量匹配时复用同一块顶层存储，在同一队列内等待先前读取完成后原地更新。布局变化时仍需重建，容量增长时重新分配。变换验证与原生描述符写入合为一次派发，首次生成 PTLAS 分组时先更新对象，再按新分组写入。PTLAS 更新时只追加变换或姿势发生变化的记录，重新分组时全量提交。内置相机采样会在 GPU 记录变化类型。普通变动需要复查旧路径的几何和遮挡，采样端点变动时丢弃历史。压缩请在动画前完成。切回 CPU 场景会重新建立其变换表。

大世界场景可通过 `SceneOrigin::near(camera_position, cell)?` 选择相机附近的原点。初始场景和相机分别用 `model` 和 `view_projection` 从 FP64 转换。动画输入改用 `SceneOrigin::world_rows` 的四层数据和 `cache.gpu_world_transforms(&rows, origin, dirty)?`，每次提交额外提供 64 字节原点常量，包含初始原点偏移的高低位，避免大范围换格时丢失相消后的分数部分。仅世界坐标流为每个活跃实例保留 24 字节的高低位绝对平移，保证连续无效输入跨格时能恢复最后的有效位置。换格时重新检查全部槽位并中断历史。

CPU 持有场景拓扑、资源分配、命令录制、阈值和策略。变形网格可以在同一场景中使用 GPU 姿势流和矩阵纹理。先提交变形，再调用 `gpu_transforms`。此时每个网格另有一个 32 位姿势更新标记，实例共享同一网格的标记。采样和可见性不要求逐帧读回。分区表常驻 GPU，`partitions_touched_upper_bound` 对多槽稀疏写入给出上界。

### 光追网格与簇

默认的 `pbr::RayGeometry::Tileink` 使用普通三角形 BLAS。选择 `RtxMegaGeometry` 会在同一份选定的几何上构建 NVIDIA CLAS 和簇 BLAS。树叶裁剪、透光、光照、射线预算和顶层策略独立于这个选择。用 `device.supports_rtx_mega_geometry()` 查询设备支持。原生接口、手工分簇、Blender 设置与风动森林实测见 [RTX Mega Geometry](rtx-mega-geometry.md)。

**几何精度与光追结构可独立选择。** 用 `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?` 为网格创建层级。`pbr::Scene::max_error_pixels` 为零时保留原始三角形。正值允许光栅和光追共用一组完整的细化页。`Renderer3D::ray_scene()` 返回上一次光追绘制实际用到的几何，独立的 `Scene::queries` 仍遵循调用方的查询策略。简化后，命中实例 ID 仍指向原对象，三角形编号属于当前页。

`Renderer3D::set_lod_cache_budget(bytes)` 约束空闲页和对应静态底层加速结构的总字节数。默认 64 MiB，零表示不保留空闲页。预算不会降低在用几何的精度。投影误差只衡量相机空间的几何近似，无法约束放大反射或阴影位移。对照渲染请使用零误差。

外部求值的动态网格可用 `deform::Stream::from_lod_vertices(&mesh, vertices)?` 跟踪相对绑定姿态的位移范围。共享姿态的实例按每个细化组取最高需求。没有有效位移范围时使用完整网格。RTX 动态网格可复用簇模板，带透明度微贴图的簇直接构建。两条路径都只更新位置发生变化的簇。

实现边界、监测指标与双后端实测见[共享连续 LOD 和簇更新](rtx-mega-geometry-streaming.md)。

### 顶层加速结构选择

视口可以用 `pbr::RaySettings::tlas` 选择顶层结构。Studio 和 Blender 0.1.7 的对应设置为 **Top level**。参见[风动中庭的顶层结构与 RR F 实测](forest-ptlas-rr.md)。

每个查询缓存默认使用普通 TLAS。游戏可以在加载关卡时检查设备能力，明确选择 PTLAS。只要调用方没有更改模式，实例数量、运动比例和帧时间都不会改变选择。实例更新、容量不足或达到更新次数上限时，仍可更新或重建同类型的结构。开发者显式更改模式需要完整构建，建议放在加载阶段。

每个查询缓存独立配置。DX12 使用 [NVAPI 的原生 PTLAS 接口](https://docs.nvidia.com/nvapi/group__dx.html)，Vulkan 使用 [VK_NV_partitioned_acceleration_structure](https://docs.vulkan.org/refpages/latest/refpages/source/VK_NV_partitioned_acceleration_structure.html)。普通硬件光线查询能力不能保证支持分区。二者共用同一组 BLAS、场景记录、候选生成、路径重放和命中 ID 映射。

```rust
use tileink::scene3d::sampling::scene::TlasMode;

cache.policy.tlas.mode = TlasMode::Partitioned;
cache.policy.tlas.group_size = 256;
let view = scene.tracked_queries(&mut cache)?;
let selected = view.tlas_mode();
let partitions = view.partition_count();
let touched = view.stats().partitions_touched_upper_bound;
let bytes = view.acceleration_bytes().total();
```

- `Standard` 为默认模式，固定普通 TLAS。小场景、频繁大范围变动的场景可优先测试此模式。
- `Partitioned` 强制使用硬件 PTLAS。设备不支持或分区数量超限时返回错误。可用 `device.supports_partitioned_queries()` 提前检查。

PTLAS 完整构建时，若 CPU 已有当前变换，就沿实例原点分布最宽的轴递归均分，切点对齐分区容量，只上传一次每槽 4 字节的分区表。若当前变换由 GPU 写入，GPU 直接按每轴 32 格的三维 Morton 单元计数和扫描，按排名分区，避免回读。两种方式在实例原点重合时都能遵守容量限制。重新分组后不应复用旧分区编号。命中槽号保留，预留槽最后分配。更新时沿用分组，GPU 读取间接写入命令并原位维护 PTLAS。原生更新记录按容量预留，每个写入实例占 104 字节，另有 32 字节命令头。每个姿势流更新后也会通知关联实例，即使 BLAS 地址没有改变。分区容量和总容量仍有上限。超出容量、改变模式或达到重建阈值时重新构建顶层结构，已有静态 BLAS 可以继续使用。分区索引描述空间局部性，实例移动后不会立即重新分组。

### 实例变化与 TLAS 容量

`Scene3D::tracked_queries` 使用默认查询掩码，按缓存独立记录游标。仅刚体变化时读取日志中的增量，窗口按实例数的 1/8 伸缩，限制在 4,096 到 262,144 条之间。日志溢出、更换场景、启用 LOD 或变形时重新检查。使用回调的 `queries` 每次都要检查所有输入，因为回调可能改变策略。同网格集合的刚体可在一批内增删和移动。新实例及保留的尾部实例填充空槽，取消占用的槽位写入零遮罩。每个变动槽上传 80 字节场景数据和 16 字节地址与标志，另有 16 字节批头。GPU 生成原生描述符。非尾部删除可能整理顺序索引。回调输入支持尾部批量增删。网格集合、采样端点前缀、容量或任意输入顺序变化仍可能需要重新整理 CPU 表。命中槽位可能改变，应持久保存场景 ID。

DX12 和 Vulkan 的普通 TLAS 更新要求描述符数量固定。每个槽位有 64 字节原生描述符，另有 80 字节查询记录。预留槽引用有效 BLAS，遮罩为零。实例记录和增量上传与构建在同一次提交中排序。同容量的普通 TLAS 原位更新，队列屏障保证前一帧的查询先结束。容量变化需重新构建 TLAS，保留可用的 BLAS。达到 `max_refits`、单帧改动比例超过 `max_changed_fraction` 或稀疏更新累计写入量超过 `turnover_limit` 倍有效实例数时也重建。它们是启发式阈值。

```rust
cache.policy.growth = Growth::Percent(100);
cache.policy.min_capacity = 4096;
let view = scene.tracked_queries(&mut cache)?;
let capacity = view.capacity();
let work = view.stats();
```

| Growth | 行为 |
| --- | --- |
| `Exact` | 按当前实例数分配 |
| `Step(NonZeroUsize)` | 按固定步长向上取整 |
| `Balanced` | 默认增长 1/8，向上对齐 4 个槽位 |
| `Percent(p)` | 按整百分比增长，100 表示翻倍，0 等效于 Exact |

首次用当前数量作基数，后续按原容量增长。跨越多个档位的大批新增至少能容纳新数量。除按需策略外，使用率低于四分之一才尝试缩容。`min_capacity` 是独立下限。最多 2²⁴ 个槽位，还受设备限制。预留会增加常驻显存及更新成本，固定场景可以选 `Exact`。

### PTLAS 和普通 TLAS 的实测对照

Windows，GeForce RTX 4090，驱动 610.88，Release 构建。在 `scene_stress` 的网格场景中使用同一个单三角形 BLAS，规则排列 10 万和 100 万个不同实例。每帧沿 Z 轴平移对象列表的前 N 项，提交 640 × 360 条平行最近命中射线。每组预热 6 帧，统计 31 帧，标准路径和分区路径分别使用新缓存，默认容量增长，每分区最多 256 个槽位。测量期间关闭按更新次数触发的定期重建，保留改动比例阈值。

表中每对数值按普通 TLAS → PTLAS 排列。GPU 时间包括该次加速结构更新和查询，静态行只有查询。CPU 包括遍历借用的实例表和准备视图，不含提交和等待。每帧等待完成后再测下一次。显存为 `acceleration_bytes().total()` 统计的常驻逻辑缓冲区大小，含 BLAS、顶层结构、设备实例描述符和工作区。普通 TLAS 在首次更新后保留两份目标。数据不含驱动分配粒度、主机上传、共用网格、着色器实例表和其他在途帧。这里不测整个游戏的帧率或进程峰值显存。

| 实例 | 每帧移动 | 后端 | CPU 中位 ms | GPU 中位 ms | GPU P95 ms | 显存 MiB | 涉及分区 |
| --- | ---: | --- | --- | --- | --- | --- | ---: |
| 10 万 | 0 | DX12 | 0.4072 → 0.4171 | 0.0154 → 0.0164 | 0.0154 → 0.0174 | 52.50 → 34.55 | 0 |
| 10 万 | 1 | DX12 | 0.6638 → 0.8577 | 0.1198 → 0.1464 | 0.1208 → 0.1505 | 89.71 → 34.55 | 1 |
| 10 万 | 1,024 | DX12 | 0.6953 → 0.9469 | 0.1300 → 0.1628 | 0.1311 → 0.1638 | 89.71 → 34.55 | 24 |
| 10 万 | 50,000 | DX12 | 4.4908 → 5.4436 | 0.3942 → 0.6666 | 0.3973 → 0.6697 | 89.71 → 34.55 | 196 |
| 10 万 | 0 | Vulkan | 0.4166 → 0.4112 | 0.0146 → 0.0165 | 0.0152 → 0.0171 | 52.50 → 34.55 | 0 |
| 10 万 | 1 | Vulkan | 0.6469 → 0.7826 | 0.1215 → 0.1470 | 0.1225 → 0.1514 | 89.71 → 34.55 | 1 |
| 10 万 | 1,024 | Vulkan | 0.6797 → 0.8246 | 0.1264 → 0.1606 | 0.1275 → 0.1619 | 89.71 → 34.55 | 24 |
| 10 万 | 50,000 | Vulkan | 4.4601 → 5.1175 | 0.3934 → 0.6659 | 0.3975 → 0.6736 | 89.71 → 34.55 | 196 |
| 100 万 | 0 | DX12 | 4.5061 → 4.4286 | 0.0195 → 0.0358 | 0.0195 → 0.0379 | 391.43 → 272.46 | 0 |
| 100 万 | 1 | DX12 | 4.8538 → 4.9749 | 1.1622 → 0.3758 | 1.1684 → 0.3973 | 630.01 → 272.46 | 1 |
| 100 万 | 1,024 | DX12 | 4.9176 → 5.0797 | 1.1735 → 0.4362 | 1.1796 → 0.4577 | 630.01 → 272.46 | 69 |
| 100 万 | 100,000 | DX12 | 13.4092 → 14.7837 | 1.7050 → 1.6978 | 1.7152 → 1.7357 | 630.01 → 272.46 | 441 |
| 100 万 | 0 | Vulkan | 4.4437 → 4.4379 | 0.0191 → 0.0205 | 0.0199 → 0.0215 | 391.43 → 272.46 | 0 |
| 100 万 | 1 | Vulkan | 4.8176 → 4.9478 | 1.1709 → 0.1956 | 1.1748 → 0.2034 | 630.01 → 272.46 | 1 |
| 100 万 | 1,024 | Vulkan | 4.8498 → 5.0247 | 1.1740 → 0.4157 | 1.1806 → 0.4405 | 630.01 → 272.46 | 69 |
| 100 万 | 100,000 | Vulkan | 12.7369 → 14.2619 | 1.7248 → 1.6991 | 1.7375 → 1.7336 | 630.01 → 272.46 | 441 |

同一后端的两条路径在每组末帧的命中记录、法线和重心坐标全部相同。10 万实例每组命中 41,153 条，100 万实例命中 40,000 条。大规模且局部更新时，PTLAS 能明显减少 GPU 更新工作。移动范围扩大后，写入记录数和涉及的分区也增加，收益会缩小。此测试的移动对象在空间上相邻，随机分散移动的结果可能不同。

## GPU 常驻采样

`resident::GpuDistribution` 可直接从 RGBA32F 图像的红通道建表。CDF 和二维分布使用并行前缀和。等质量矩形使用积分图，最多切分 16 层。别名表最多 1024 项，组内并行装载，单线程整理大小两栈。权重必须非负且有限。极端权重可能使正概率区间在 FP32 下消失。仅检查选中项会漏掉永远无法被选中的区间，因此 `validity()` 在全表归约后报告状态。任意项失败时 `GpuTiles` 的整批 W 都为负，消费者应重建或替换该分布。单独读取原表时也要检查状态。

`GpuTiles` 从表生成可复用候选，每行是一个候选块。行列数均为二的幂。离散表 XY 为 key 的低、高 16 位，Z 为离散概率。连续表 XY 为坐标，Z 为面积密度。连续样本需由调用方保留其参数并分配稳定 key。接收端的近似贡献必须覆盖真实积分的支持域。共享候选会导致相关性，每帧须用新帧号更新抽样。

`GpuController::observe` 接收调用方转交的已完成 GPU 毫秒数。在设备上平滑、保存余量并调整预算，随后由 `GpuBudget::controlled` 读取。没有可用计时就传 `None`。只有计时标量和配置需由主机提交，无需读回每像素统计。

## GPU 接口

从 `Sequences::shader_library` 取一次公共源代码，按需附加 `shader` 中的片段。将 `Sequences::packed()` 作为 uniform 传入。Metal 需要标准库前导。每个调用点传入正确的域和维度，同一个二维样本可以同时提供两个坐标，重复访问同一地址不会自动缓存结果。

```hlsl
// Domain values are the Rust enum discriminants. block_bits is
// ceil(log2(capacity)), where 1 <= capacity <= 65536.
TiAddress a = ti_address(seed, pixel, frame, block_bits, domain, bounce, dim, routes);
float2 uv = ti_draw(a, i, false TI_STBN_USE).xy;
```

`i` 必须小于保留容量。CPU 越界时返回空值，着色器由调用方约束循环。每帧的地址块按容量向上取整到二的幂。在自适应模式下，未使用的低位若始终相同，部分分层会被永久漏采。块内异或排列让不同帧的前缀覆盖不同区域，并保持按二的幂分层。种子、分辨率、容量或用途改变时应重新评估历史有效性。

只有使用 STBN 的内核才需要绑定名为 `ti_mask` 的只读 RGBA8 纹理。三张独立标量秩表分别提供三个坐标的高八位，低位加入随机扰动。每个空间块及时间周期独立平移。原始表为 96 KiB，设备纹理为 128 KiB。运行 `python scripts/generate_stbn.py` 可用 NumPy 离线重建。SHA-256 为 `5a7084c5b4bd189cc8cc3dd7dd3e933a9774d4c786e1906bf1781ba8777bc43d`。

GPU 观察纹理使用 RGBA32F，依次存均值、样本方差、样本数和时间差。预算输出依次存下一次样本数、历史均值、方差和时间差。历史无效时第四项为负。首次调用 `allocate` 传入独立先导统计。后续用两个 `GpuBudget` 交替调用 `reproject`。运动图 XY 是从当前到上一帧的像素位移，W 大于零表示通过表面检查。消费者可调用 `ti_compatible` 检查线性深度、单位法线和标识。对相机切换、分辨率变化、无效运动和新露出的像素拒绝历史。GPU 端无需等待 CPU 读取统计。

## 实测

Windows，RTX 4090，驱动 610.88，release。分别以 DX12 和 Vulkan 执行 32 组配置。640×360，每组预热 12 次后计时 120 次，单次提交完成后再继续。自适应模式计入预算分配及消费两个通道，首帧先导开销位于预热期。图像读回、FFT、时间统计的整理在计时区间外。次/秒包含提交和等待，不能折算为游戏帧率。显存是每八次采一次的进程本地堆观测峰值，受驱动池和缓存影响。

| 64 SPP | DX12 次/秒 | GPU 中位 / P95 μs | 堆 MiB | Vulkan 次/秒 | GPU 中位 / P95 μs | 堆 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| PCG | 7319 | 39.94 / 40.96 | 18.99 | 10293 | 36.00 / 36.61 | 29.33 |
| Owen Sobol | 7225 | 47.10 / 47.10 | 19.05 | 7528 | 42.35 / 42.85 | 29.33 |
| STBN | 5868 | 55.30 / 55.30 | 19.24 | 6184 | 56.94 / 57.60 | 29.46 |
| Z++ | 5497 | 47.10 / 48.13 | 19.18 | 9532 | 42.69 / 43.23 | 29.33 |

画质测试采用 64×64 网格，逐像素计算棋盘格、周期细线、32 次幂窄高光、三角遮挡和稀有亮点的解析积分。每组采集静止与匀速平移各 16 帧。运动残差是按已知位移对齐后相邻帧误差差值的均方根，排除新出现的边界。单位为线性信号值，稀有亮点取值可达 64。两端的 192 行画质 CSV 相同，这只覆盖所测信号和种子。

| 64 SPP | MAE | RMSE | 运动残差 |
| --- | ---: | ---: | ---: |
| PCG | 0.15880 | 0.43162 | 0.60851 |
| Owen Sobol | 0.07093 | 0.26120 | 0.36381 |
| STBN | 0.15794 | 0.43165 | 0.60748 |
| Z++ | 0.07649 | 0.27078 | 0.38593 |

平均 4 SPP，Owen Sobol 从固定模式切换到 1–16 SPP 自适应后，MAE 从 0.42749 降到 0.42452，RMSE 从 1.65768 升到 1.98633，运动残差从 2.40889 升到 2.54694。稀有亮点未被先导样本命中时，局部方差会低估风险。DX12 中位耗时从 10.24 升到 24.58 μs，Vulkan 从 6.24 升到 18.46 μs。双缓冲额外需要 7.03 MiB 逻辑纹理空间。固定预算适合作为初始对照。历史反馈、相关样本和限额可能引入偏差。

### 编译器与寄存器

使用同一版 DXC 1.8.2502.8、cs_6_0、O3、Gis 编译实验内核，包含统计、三维分支和测试函数。下表为函数体静态中间指令的近似条数和 Vulkan 驱动通过 KHR pipeline executable properties 返回的寄存器数。循环次数和驱动优化会改变实际执行工作量。不同中间表示的条数不能横向解释为硬件速度。没有取得 DX12 物理寄存器或实际占用率。

| 序列 | DXIL | SPIR-V | Vulkan 寄存器 |
| --- | ---: | ---: | ---: |
| PCG | 290 | 328 | 21 |
| Owen Sobol | 370 | 540 | 21 |
| STBN | 424 | 482 | 27 |
| Z++ | 535 | 716 | 21 |

### 重跑

```powershell
cargo run --release --example sampling_lab -- target/sampling-dx 120
cargo run --release --no-default-features --features vulkan --example sampling_lab -- target/sampling-vk 120
python scripts/sampling_report.py target/sampling-dx target/sampling-vk target/sampling-lab.html
python scripts/test_sampling_report.py
```

报告可切换 1、2、4、8、16、64、256 SPP 和五种信号。可在报告命令后加 `--max-delta 0` 检查相同环境下两端的数值差异。该阈值只影响此次显式检查。Metal 共享计算函数，尚未在 Mac 上编译或实测。

### 数学与回归检查

[独立 FP64 参考](../../tests/support/sampling64.rs) 和 [统计测试](../../tests/sampling_statistics.rs) 校验 MIS 权重、单个蓄水池的选择频率和积分结果，以及逐步增加采样数时的收敛情况。

```powershell
.\scripts\run_sampling_regression.ps1 -Output target/sampling-base -Frames 120 -Validation
.\scripts\run_sampling_regression.ps1 -Output target/sampling-check -Baseline target/sampling-base -Frames 120
```

脚本在 Windows 上使用单线程 release 测试。计时前关闭验证层。保留 CSV 和 HTML，在相同的设备、驱动和电源环境下复测。用 `-Repeats 1` 可单次测量。

## 算法出处

- [Burley，Hash-Based Owen Scrambling](https://jcgt.org/published/0009/04/01/) 和 [Wolfe 等，Spatiotemporal Blue Noise Masks](https://research.nvidia.com/publication/2022-07_spatiotemporal-blue-noise-masks)。
- [Ahmed、Pharr 和 Huang，Z++](https://research.nvidia.com/labs/rtr/publication/ahmed2026zpp/)，采用 STZ 交织、三维构造和等质量矩形表。动态预算的前缀排列是本项目的扩展。
- [PBRT 第四版，Improving Efficiency](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency)。
