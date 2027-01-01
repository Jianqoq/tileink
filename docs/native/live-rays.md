# 原生分辨率光追视口

参见[四个 Blender 场景的动态光照、玻璃接触和 Cycles 对照](dynamic-lighting.md)，其中包含原生 1080p、1440p 和 4K 的逐帧数据。

[风动森林的 Local 路径队列、遮罩和自相交判断](hybrid-local-rough.md)记录了原生 1080p、1 SPP、6 次反弹下的内存、帧耗时和线性图像复核结果。

## 分层与诊断

用 `Renderer3D::set_ray_view(pbr::RayView::Direct)` 在下一次提交前选择视图。提交完成后，`ray_view_output()` 返回当前视图和显示转换前的纹理。`ray_output()` 始终表示最终画面。若要从同一帧取多个视图，先启用任一光照分量，再在队列完成后、下一次提交或切换之前调用 `capture_ray_view(view)`。它同步返回预览纹理和 RGBA32F 像素，不追加路径、阴影查询或 RR 调用。读回和文件写入放在计时区间之外。

| 分组 | 视图 | 数据 |
|---|---|---|
| 帧输出 | Beauty、Raw | 最终合成、重建前路径结果 |
| 光路长度 | Direct、Indirect、Emission | 第一处散射的直接光与下一段命中的光源、后续散射、相机直接看见的发光和背景 |
| 首次散射 | Diffuse、Reflection、Transmission | 漫反射、镜面反射和穿过表面的分量，包括各自的后续反弹 |
| RR 颜色 | RrInput、RrFiltered | 实际输入和最终合成前的重建输出 |
| RR 引导 | DiffuseAlbedo、SpecularAlbedo、Normal、Roughness、Depth、Motion、ReflectionMotion | 反射率、带符号法线、粗糙度、反向设备深度和归一化 UV 位移 |

在线性 RGB 中，Direct + Indirect + Emission 和 Diffuse + Reflection + Transmission + Emission 分别还原 Raw。两组不能累加。独立光照分量保留单帧噪声，要求分层采样的 Path、完整光照像素、关闭辐射缓存和额外分支。只检查 RR 缓冲时无需开启光照分层。Beauty 是默认值，没有诊断纹理绑定、提取通道或主动读回。切回 Beauty 释放诊断纹理，切换视图不重置 RR 历史。

Demo 在 F12 的 Rendering → Diagnostics 中选择视图。点击当前下拉框旁的下载图标，在工作目录的 `captures/` 写入单视图 EXR。隐藏面板会保留所选视图。详见 [Bistro 双后端验证](experiments/bistro-layers.md)。

## 交互式参考渲染

Demo 默认关闭此功能。打开 **F12 → Rendering → Reference → Progressive** 后，移动时仍显示实时画面。停稳后锁定动画时刻，至少等待 16 帧和 200 ms，让重建稳定，再保持这张 Beauty。右侧参考使用 Tileink 的独立路径追踪，沿用当前几何、材质、灯光和反弹上限，逐像素累积场景线性 RGB，不经过 RR、辐射缓存或实时轮盘。首用时驱动可能需要编译着色器。

- **Select region** 后在画面拖框，可反向拖动，Esc 取消。只给框内像素发射参考路径。**Full frame** 恢复全图。选区保留原投影、全图采样地址和纹理导数。
- **Wipe** 中左侧是冻结的实时图，右侧是参考图。拖画面或调 **Divider** 可移动分界。**Live frame**、**Reference** 和 **Error heatmap** 共享同一次累积。
- **Error heatmap** 使用同一曝光和色调映射后的 sRGB，逐像素计算三个通道绝对差的均值。黑色代表相同，红色代表达到或超过 **Heat scale**，洋红色代表无效路径。参考噪声也会影响颜色。
- **Target SPP** 默认 4096。提高目标会续算，降低目标保留已有样本，**Restart** 从零开始。可暂停和继续。**Noise limit** 默认关闭，开启后从 32 SPP 起每 16 个样本估计区域线性亮度的相对标准误。它可以提前停止，无法判断系统性偏差。
- **Noise heatmap** 显示参考图线性亮度的标准误除以平均亮度。黑色趋近 0，达到 **Heat scale** 或无法估计时为红。**Confidence** 从黑到红表示可信度从高到低。分数为 `min(1, n / 32) / (1 + (相对标准误 / 基准)^2)`。**Noise at 50%** 只调整可信度的显示基准，不改变采样。样本不足 2 个或亮度非正时取 0。该分数衡量采样波动，不能识别偏色、系统性偏差或尚未采到的稀有高光。
- **Pixel Inspector → Pick pixel** 点选框内像素。读数为点击时的快照，暂停和结束时刷新。重复点击可手动刷新，Esc 退出。旁边的下载图标输出 JSON，含原始光照、可用的 RR 输入输出和引导、Beauty、参考均值、样本数和独立回放的第 1 条参考路径。回放额外追踪这一个像素，不写入参考图，也不代表实时图中的路径。坐标从全图左上角的 (0, 0) 开始。
- **Target SPP** 旁的下载图标保存框内线性 RGBA32F EXR。**Save PNG** 保存比较画面，不含面板和拖动手柄。隐藏面板继续累积，关闭 **Progressive** 释放参考缓冲并恢复实时计时。

Rust 调用方在实时帧提交后调用 `Renderer3D::begin_ray_reference(view, origin, size)`。传入同一未抖动视图，像素坐标从左上角开始，选区为非空半开矩形。每次 `advance(&renderer)` 为选区内每个像素追踪一条路径。`advance_batch(&renderer, steps)` 一次提交 1–8 步，返回实际完成步数。Demo 根据上次耗时调整批量，目标约 24 ms。用 `present(&renderer, ReferencePreview::Split(0.5))` 或 `ReferencePreview::Error(0.1)` 显示。用 `read_linear()` 取回场景线性均值，`relative_error()` 至少需要两个样本。新的实时帧会使旧会话失效，须重新创建。普通实时路径不创建参考会话，也不记录比较或误差归约。见 [Bistro 选区验证](experiments/bistro-interactive-reference.md)和[参考图诊断与收敛对比](experiments/bistro-reference-tools.md)。

使用 `ReferencePreview::Noise(0.1)` 或 `ReferencePreview::Confidence(0.05)` 可直接检查参考图的噪声和稳定性。`inspect_pixel(&renderer, [x, y], 0.05)` 按需读取一个像素，返回可序列化的 `ReferencePixel`。

## 接入

在支持硬件射线查询的 DX12 或 Vulkan 设备上，把场景、同设备的 RGBA8 输出、视口尺寸、相机、`pbr::RaySettings` 和解析光源传给 `pbr::Scene::render_rays`。每个视口持有一个 `Renderer3D`。返回的 `SceneFrame` 记录 GPU 提交。提交完成后，可以通过 `Renderer3D::ray_output()` 读取显示映射之前的线性 HDR。零尺寸、失败和切换渲染路径会使旧输出失效。

每次调用 `render_rays`，CPU 会按行比对提交的材质表和纹理标识。表内容相同就复用已有材质特征。首次绑定或内容变化时，CPU 重新检查全部材质，包括只可能经反射或折射命中的表面。任一 `transmission` 非零都会禁止省略镜面透射。叶片的 `diffuse_transmission` 单独处理。

外部程序已经算好顶点位置和法线时，可用 `deform::Stream::from_evaluated_vertices` 创建每顶点 32 字节的姿态流。固定拓扑下按原顶点顺序调用 `update_vertices`。快照返回零切线。需要让 GPU 蒙皮或形态变形写入切线时，使用 `Deformer::stream` 或 `Stream::from_vertices` 创建每顶点 48 字节的完整姿态流。

多个流一起更新时，在帧间保留一个 `deform::VertexUploads::default()`。每帧只把有变动的流放入 `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`。每个流只传一次，所有顶点按绑定顺序排列。空批次、重复目标、跨设备或无效姿态会在提交前报错。可立即复用 CPU 暂存区，同队列的绘制依次读取新姿态。GPU 蒙皮使用 `deform::evaluate_batch`，共享同一份 `&Pose` 的多个部件只生成一份关节矩阵，仍分别输出顶点。

普通 TLAS 构建完成后，如果只更新姿态，实例变换、材质和可见性等都没变，场景会同时复用实例描述符和着色器实例表。此时 `SceneStats::upload_bytes` 可以为零。这个计数不包含单独提交的顶点数据。变化的网格仍会更新包围盒和加速结构，时序重投影仍可读取上一帧顶点。常规编辑按受影响的实例计入重建阈值。下述固定布局的纯形变可以按网格更新。`SceneStats::instance_writes` 仅统计实际写入的原生描述符。详见[动态场景的更新与测量](dynamic-scene-pipeline.md)和[早期风动森林验证](hybrid-local-rough.md#第三十五轮变形网格的加速结构与描述符)。

- Bevy 实体挂载 `RayLight` 后，系统按可见性和世界变换提取方向光、点光、聚光或矩形光。PBR 的常量和贴图自发光网格均参与选灯。在独立的 1 SPP Path 模式下可选用 `nee_at`，通过全局和局部表学习光源分布。
- Studio 的 Ray tracing 页分别设置 Scene 和 Game。项目保存到 `sampling.transport`，默认关闭。旧版 `sampling.rays` 预算不会开启新视口。Vulkan 必须在创建设备时请求射线查询能力。
- 视口选择分层、独立或自适应采样。辐射缓存默认关闭。Path 可以独立开启当帧 ORCA 和跨帧 SHaRC，离线参考保留完整求积。
- 视口可输出 Raw 或选择原生分辨率的 DLSS RR。RR 使用 RTXPT 引导，输入与输出尺寸相同。
- 在原生全像素 Path、分层采样、RR F 连续重建、无辐射度缓存、路径引导和焦散求解时，若历史起始帧按实例展开的三角形数超过输出像素数的 8 倍，使用 128 个相机抖动位置。常规原生周期为 8，长周期保留相同的前 8 项。周期在这段历史内固定。总数只估计场景密度，包含离屏几何。每帧仍只有一个引导位置，一次重建，不增加光路或自建历史缓冲。

### 让变形数据常驻 GPU

调用方可以给 `deform::evaluate_gpu` 传入若干 `GpuOutput` 和一个记录计算命令的闭包。创建紧凑流后，GPU 程序负责按绑定顺序为每个顶点写入位置和法线，并提供保守的局部包围盒。一次提交必须写完所有目标。多个部件可以共享静态输入表和计算中间结果。保留 UV、索引和上一帧姿态。需要 CPU 跟踪的自适应几何仍走原来的更新接口。可参考[独立风动插件](../../plugins/wind/README.md)。

在 DX12 和 Vulkan 上，`deform::evaluate_gpu_resident` 允许插件直接写入常驻的光追顶点缓冲。每次调用都要逐项匹配 `GpuDestination`。`Atlas` 沿用原来的纹理写法。`Vertices` 绑定可写字节缓冲区，顶点 `i` 的位置和法线分别写到字节偏移 `32 * i` 和 `32 * i + 16`，各占一个 `float4`，末分量分别为 1 和 0。写满最后一行的填充，每行 256 个顶点。资源句柄只在当前批次有效。只支持纹理写入的插件可继续使用 `deform::evaluate_gpu`。

首次构建前使用纹理。光追顶点缓冲驻留后，风动、蒙皮和外部顶点上传可以直接更新它。光栅需要纹理时按需生成，并在下一次生产时优先写入纹理。`Stream::snapshot` 从当前存储读回，不改变下一帧的写入位置。生产成功才发布版本。顶点改变后照常更新 BLAS 和 TLAS，阴影、反射和主光线共用同一份数据。

在 DX12 和 Vulkan 上，可用 `Mesh::with_pose_levels` 注册同一顶点流的多组索引及各级局部误差。也可以用 `deform::simplify_pose` 从绑定姿态生成层级。调用方必须给出覆盖整个动画的局部包围盒和误差放大上界。渲染器在提交光栅和光追前按每个实例的投影误差选级，同一级的实例复用 BLAS。相机外的投影物也要提交。支持不透明与薄片漫透射材质。裁剪、混合、实体透射、发光和自定义着色器保留原网格。像素误差控制几何偏差，不能保证阴影或镜面反射逐像素相同。影视输出用 `max_error_pixels = 0.` 并保留原始顶点。

首次用 `Scene::render_rays` 提交场景。后续在同一设备更新姿态后，用 `Renderer3D::can_render_ray_poses(view)` 检查可否复用当前布局。返回真时可以调用 `render_ray_poses` 更新姿态、相机和解析光源。若需要未驻留的层级，或改变了形变实例的变换、材质、网格光、动画包围盒、分辨率或渲染设置，则重新提交完整场景。

启用连续 LOD 的刚体场景可以在视图和投影都未变化时复用上次选中的页面。平移、旋转或变焦后需要用 `Scene::render_rays` 重新选级。即使上一帧没有实例减面，也应先检查复用条件。 多个刚体逐页展开会超出查询编号容量时，重复的大网格按保守投影上界选择共享几何。镜头外的高精度副本不再强制所有远处副本都用原模。详见 [MG 选级与内存](mega-geometry-settings.md)。

`Renderer3D::render_ray_transforms(&target, view, &lights, &[(index, model)])` 可单独移动刚体。首次用 `Scene::render_rays` 提交无形变流、`max_error_pixels = 0.` 的场景。`index` 从零开始，按最近一次完整提交的 `Scene::instances` 顺序取值。`model` 是完整的局部到世界矩阵。未列出的实例保持上次位置。重复编号、越界、奇异或非仿射矩阵会让整批编辑失败。再次完整提交时以调用方的场景为准。

用 `pbr::Material::ray_visibility` 区分主相机和后续光路。`RayVisibility::All` 是默认值。`Secondary` 适合第一人称角色的世界模型，保留反射、透射、间接光和阴影。`CameraOnly` 适合相机前的手持模型，仅在镜头中显示，自发光也不参与世界选灯。两份模型使用不同的 `motion_id`。此设置用于渲染器管理的光路，独立的场景查询仍使用调用方的掩码。

对于会增删刚体的连续世界，可以在首次提交前调用 `renderer.set_ray_streaming(true)`。默认关闭。使用稳定、唯一的 `motion_id`，不要把数组下标用作身份。带有次级运动引导的 RR 在实例集合变化时，通过标识、几何、材质索引及可见性匹配仍在场的实例，按上次成功提交的行号读取变换。新对象不会读取其他对象的旧姿态。这个优化只适用于无形变流、无分组和无分页的标准刚体场景。切换世界、跳切镜头或重新分配标识时仍需调用 `reset_history()`。

**流式场景的首次提交**

在 DX12 和 Vulkan 上，应用可以把已经上传的静态三角网格按批交给 `renderer.prepare_ray_meshes(&[&mesh_a, &mesh_b])?`。每批返回一个 `NativeSubmission`。应用负责限制在途批数并回收提交。保留原来的网格对象，在同一渲染器上提交完整场景。同一队列按顺序执行，应用不必在每批之后阻塞等待。预构建不发布半个场景，也不生成相机历史。空批次会报错。网格被替换、从缓存淘汰或使用不同的加速结构格式时仍可能需要重建。

`set_ray_streaming(true)` 与上述接口可分别使用。流式模式下，可用部分绑定且资源上限充足的 Vulkan 设备为几何描述符表预留容量。表超过预留容量后正常增长。着色器可以在执行时选择读取紧凑 UV 表或原始顶点。未开启流式模式、设备缺少所需能力时沿用按需选择的布局。应用仍然负责加载顺序和每次提交的工作量。

应用可在创建设备或启动编译线程前调用 `NativeContext::set_runtime_cache_directory(&absolute_path)?`。目录由当前进程中同一份链接的渲染器共享。选择可信的本地绝对路径，`runtime-shaders` 存放编译产物，`native-pipelines` 存放设备相关的管线缓存。`TILEINK_NATIVE_SHADER_CACHE_DIR` 和 `TILEINK_NATIVE_PIPELINE_CACHE_DIR` 分别优先。未配置的应用保持原默认路径。在同一个进程内再次指定不同的根目录会返回错误。

### 按需加载刚体网格

在 DX12 和 Vulkan 上，`Renderer3D::render_ray_meshes` 可以只替换几个刚体网格。先以 `max_error_pixels = 0.` 和普通 TLAS 提交完整场景。每个替换项是最近一次完整提交中的实例下标和 `&Mesh`。保留变换、材质、运动 ID 和其他实例的动画。只支持独占的普通固定网格槽位，使用标准 `Vertex`，不能有 Alpha 裁剪、变形、运动别名或成组 BLAS。场景有网格光源、虚拟分页或分区加速结构时，请重新提交完整场景。

`scene3d::streaming::GeometryStream` 可在相同条件下按需载入网格。保留跨帧的 `MeshPage` 句柄，调用 `Renderer3D::render_streamed_rays` 时给出本帧所有在用的流式槽位。调用方确定需要哪些网格，包括参与遮挡、反射和间接照明的物体。未命中时会等待完整资源，读取或校验失败会返回错误。可选的 `prefetch` 提示只影响准备时机。

`StreamBudget` 分别控制工作线程、主机暂存和设备缓存。启用 GPU 时间戳并正常回收帧后，调度器按已完成帧的 CPU、GPU 耗时和实际传输成本安排提前上传。缺少计时或余量时，预取只准备主机数据。缓存优先释放未使用的旧页，并计入网格所持的 BLAS。当前必需资源可能超过目标，队列中尚未完成的工作仍保留自己的引用。

```rust
use tileink::scene3d::streaming::{GeometryStream, MeshPage, StreamBudget};

// 在创建 Renderer3D 之前启用设备支持的时间戳。
if context.capabilities().gpu_timestamps {
    context.set_gpu_timing(true)?;
}
let mut stream = GeometryStream::new(&context, StreamBudget {
    device_bytes: device_cache_bytes,
    host_bytes: host_cache_bytes,
    workers: reader_threads,
    frame_time: None,
})?;
let page = MeshPage::from_files(vertex_count, index_count, vertex_path, index_path)?;

// 已用 Scene::render_rays 提交初始场景。每帧按需更新绑定。
let frame = renderer.render_streamed_rays(&target, view, &lights, &mut stream, &[(slot, &page)])?;
frame.wait()?;
let usage = stream.stats();
```

`MeshPage::from_files` 读取本机字节序的 `Vertex` 和 `u32` 数组，长度必须与声明一致。生成或解压网格可以用 `MeshPage::new` 传入可重复执行的填充函数。单个句柄对应不可变内容。修改文件或几何时要换新句柄，克隆句柄可共享同一份资源。需要从首帧开始使用流式资源时，先调用 `stream.require(&[&page])`，再通过 `stream.mesh(&page)` 获取首次提交使用的网格。

从调用 `stream.prefetch(&next, n)` 后的第一次渲染开始计数，预计最迟第 `n` 次提交需要它。取消提示用 `cancel_prefetch()`。已发出的读取和 GPU 任务会正常结束，销毁流之前会等待读取回调返回。未列出的实例保留上次网格，不能通过省略绑定隐藏物体。相机硬切沿用 `renderer.reset_history()`。

`frame_time` 是可选工作的时间上限，不能用它强制限制当前帧。调度器从最近的完成记录估计正常帧尾部用时，排除按需加载的慢帧，分别检查 CPU 和 GPU 的近期耗时。一个可选上传尚未回收时不再启动下一个。缓存统计是逻辑字节数，实际驱动占用可用 `NativeContext::memory_usage()` 另行查询。

DX12 和 Vulkan 在同一设备上把分批创建的小型固定网格放入共享缓冲。光栅绑定、材质读取、BLAS 与 CLAS 构建分别使用各网格的字节偏移和实际范围。首次使用共享页时会上传整页已写入的部分，后续分配使用新页。流式 LOD 可以单独释放索引。统计显存时，共享页只计一次，包含为后续网格预留的空间。

PBR 视口对普通 TLAS 的纯姿态更新按网格跟踪。直接使用 `QueryCache` 时，可以通过 `BuildPolicy::pose_top_refits` 单独指定上层年龄，默认 `None` 保留普通实例变更策略。该选项不改变底层的更新周期。PTLAS 和需要重采样端点的内容保留逐实例更新。

### 重复部件的 BVH

Path 视口首次构建时，检查重复出现、相邻且每次都以相同顺序出现的姿态网格。相邻部件的变换和查询策略必须一致。符合条件的部件共享一个多几何体 BLAS 和每组一个 TLAS 描述符。每个部件仍有独立的几何编号、三角形索引、姿态和材质。逻辑场景的实例数与实际描述符数可以不同。后续独立变换、遮罩或布局变化会触发重新编译。透明裁剪、运动锚点、发光端点、分区 TLAS 和 RTX 簇等不兼容布局继续使用原路径。硬件对完全相同距离的重叠三角形可能选取不同命中，逐像素结果可能有差异。

普通动态 BLAS 的原地更新可以在同一个临时缓冲区中分配互不重叠的区间。DX12 对独立的更新批次统一排序资源访问，Vulkan 在区间用尽、切换到顶层结构或开始查询前同步。缓冲区仍按最大的单次需求分配。分批不会改变实例、几何编号或姿态的更新时间。

DX12 和 Vulkan 的 PBR 视口在设备支持时间戳时，按形变和近期 GPU 耗时维护普通动态 BLAS。每次姿态变化都会更新全部受影响的几何。采样只决定是否值得在更新时重新组织 BVH，未选中重建的网格照常使用新顶点做 refit。TLAS 仍按自身条件维护。

每个符合条件的 BLAS 从索引范围选取 128 个固定角点。首次构建和第一次变化后各检查一次，之后通常每 8 次姿态变化检查一次。一次最多检查 256 组，每组读回 1,536 字节，同一队列上的检查完成后再取结果。CPU 在当前姿态上比较原分组与重新空间划分的表面积代价。比值超过 1.35 才考虑重建。这是对遍历代价的估算，无法直接读取驱动内部的 BVH。

调度器根据近期 GPU 时间戳估算本帧所有底层更新的总成本。先计入必须执行的工作，再按等待次数和估算退化程度安排可选重建。预算参考最近最多 32 个纯 refit 样本的 P90。单个 BLAS 若不能放进预算，会继续 refit，在持续高负载下可能长期推迟重建。首次构建、拓扑变化和必须重建的工作不受该预算约束，整帧耗时没有硬上限。

直接使用 `QueryCache`、不支持时间戳、过小的网格、缺少可靠形变样本或不兼容的布局沿用原维护策略。Path 视口对多个分组错开首次周期重建，空闲组不计次。`max_refits` 设为零时每次变化都重建。

运动历史单独跟踪每张轮换纹理中实例变换的版本。目标纹理的尺寸和变换版本均匹配时，只需写入变形顶点。更改实例变换或重新分配纹理后，先完整写入该纹理。重投影仍要求相邻帧的场景连续。

### 当前帧的可见性判断

相机视锥外的树可能在水面反射中出现，也可能挡住射向太阳的光。Path 保留这些实例。上一帧的命中记录不参与剔除。对于只含远光和环境、没有体介质和额外涂层的特化表面路径，先按原分布抽取光源，再用几何法线和着色法线检查光从哪一侧到达。只有能确定本次直接光响应为零时才省略阴影查询。薄片背面仍保留漫透射，BSDF 的后续反弹、光源概率和多重重要性采样权重不变。RR 仍独立维护重建历史。

## 路径长度与实时预算

每台相机的 `bounces` 是首个表面之后允许的最大交互次数。GI、反射、折射共用计数。例如上限为 4，经历一次反射、两次折射后还剩一次交互。达到上限时仍计算最后一条射线看到的环境或发光表面。Scene 和 Game 可独立设置。默认值为 4。

Path 可在 Studio 的 **Indirect paths** 中选择 **Full depth**（默认）或 **Russian roulette**。Blender 的同名开关默认关闭。启用 `RaySettings::path_roulette` 保留相机 SPP 和首表面直接光照。满足条件的过滤路径会从首次间接命中开始判断，其他路径在间接顶点散射后判断。继续概率为 `clamp(max(β.r, β.g, β.b) / t, 1/8, 1)`，β 是当前路径吞吐量，t 是 `RaySettings::roulette_threshold`（默认 `0.25`）。存活路径的吞吐量除以继续概率。弱贡献路径仍有机会命中高亮。仅当前采样到的玻璃或水面透射跳过轮盘。连续穿过多层界面时逐次保护，后续采到反射或漫反射时恢复正常判断。需要保留足够的反弹次数才能穿过多层玻璃。开关不改变深度上限。单帧噪声可能上升，尤其是多次反射的暗部。反弹上限低于 2 时忽略该选项。Path 可以与 ORCA、SHaRC 同开。复用命中会直接采用缓存的间接光。启用轮盘时，支持轻量重建的独立 ORCA 种子与普通路径采用相同的存活概率和权重补偿。通用缓存路径和 SHaRC 更新仍不参加轮盘。基准程序可用 `TRACE_ROULETTE=1` 选择相同策略。

阈值越低，保留的弱路径越多。Studio 的 **Threshold (%)** 填 `5`，对应 Blender 的 **Survival threshold** 和 Rust 的 `roulette_threshold` 填 `0.05`，基准程序使用 `TRACE_ROULETTE_THRESHOLD=0.05`。此时最大通道吞吐量达到 0.05 的路径一定继续，只有 0.025 的路径以 50% 的概率继续。这个百分比描述路径权重，实际保留的路径数随场景变化。关闭轮盘后，单独调整阈值会保留历史。单独切换轮盘或更改生效的阈值只重置采样历史，已有场景和加速结构继续复用。

例如在山谷回放中选择更保守的 3.125%，可用 `TRACE_ROULETTE=1` 与 `TRACE_ROULETTE_THRESHOLD=0.03125`，或将 `RaySettings` 的 `path_roulette` 和 `roulette_threshold` 分别设为 `true` 和 `0.03125`。实际耗时还取决于材质、遮挡、光照和硬件。

## Local 路径调度

实时 Path 和离线 Reference 统一使用 Local。反弹上限为 0 或 1 时直接完成采样。Studio 和 Blender 无需选择调度器。旧工程的调度偏好不再生效。

每个 40×40 像素区域分别收集存活路径。通常在第二次间接命中后压紧。Vulkan 上使用标准材质、无贴图、无实体介质且只有环境光时，关闭轮盘会把压紧推迟到第三次间接命中。各条带与各样本复用全精度路径缓冲。多采样按原顺序累加，已经分裂的焦散分支留在同一次调度内。分块灯光在屏幕顺序下计算。自适应分配、路径引导、缓存与降噪仍遵守各自的适用条件。Local 不会改变直接光模式、采样预算或轮盘设置。

Windows NVIDIA Vulkan 设备支持 `VK_EXT_shader_object` 时，符合条件的 1 SPP 光照可以使用独立计算着色器。见 [Vulkan 连续慢帧验证](vulkan-registers.md)。

单个方向光加环境光、固定层级的基础色贴图和规则二值裁剪是 Local 可以优化的一类场景。符合条件的 Path 支持 1 SPP、关闭轮盘、标准粗糙材质、无镜面透射和体介质。叶片仍可双面漫透射。增加光源、更换材质或改变输出要求时会重新判断。

DX12 和 Vulkan 默认用 `PathEntry::Compute` 发射融合的 Local 路径。符合条件的单样本 Path 可以在一次调度中完成相机求交、各次反弹和 RR 引导输出。各路径仍用硬件内联光追。省去队列后，驱动报告的显存用量仍可能增加。

Path 独立准备 RR 相机引导并通过 Local 队列执行 NEE-AT 时，兼容设备默认用 RayGen 发射首段和续段光照。相机引导仍用 Compute。尺寸检查包含边缘补齐的区块。调用 `renderer.set_path_entry(pbr::PathEntry::Compute)` 可让两段都使用 Compute。不同入口可能有浮点舍入差异。

DX12 的原始 1 SPP Path 在标准无贴图材质、无 alpha 裁切和有限面光源场景中，可以用一次 RayGen 追完整条实体玻璃路径。相机、各次反弹和 NEE-AT 沿用原采样，省去续段队列。复杂介质沿用原调度。显式选择 Compute 可以使用原有分段入口。 [粗玻璃调度实测](experiments/rough-glass-path-profile.md#单次-raygen-与-local-队列对照)

全像素、分层采样的多样本 Path 也可以使用这套调度。每个样本独立确定首交和所在介质，第一条路径负责 RR 引导，后续路径只累加光照和首交自发光。每帧只执行一次 RR，样本之间复用队列和两张累加图。仅最后一个样本发布供下一帧选灯的反馈。自适应采样、焦散分支、辐射缓存和需要分离信号的插件仍走各自的兼容路径。详见 [Bistro 2 SPP 的性能和误差](experiments/bistro-multi-spp.md)。

每条继续追踪的光路只入队一次。对使用独立 RR 引导、全像素、网格灯和分区天空的兼容路径，首段将待追踪的光线入队。续段 RayGen 查询交点，未命中时计算天空贡献，命中时把同一交点交给 ClosestHit。SER 使用下一次是否终止的提示。ClosestHit 负责材质求值、NEE-AT、阴影和下一条光线，后续反弹无需重新入队。采样数和反弹上限保持不变。

命中分发随设备能力自动选择。DX12 需要 DXR 1.2、SM 6.9、硬件重排和兼容的 DXC。Vulkan 需要启用 `VK_EXT_ray_tracing_invocation_reorder` 特性。缺少支持时，或者场景需要体积自由程、解析灯相交等额外状态时，沿用兼容的内联求交路径。不同着色器入口的浮点舍入可能使后续自适应选灯结果不同。

在支持绑定后更新全部所需描述符的 Vulkan 设备上，每个已完成的帧槽可复用同一管线、描述符集和发射尺寸的续段命令。每帧仍更新资源绑定并执行全部光线查询。管线或发射尺寸改变时重新录制。分区加速结构和逐通道分析使用同一着色器直接录制。

支持 SER 的 DX12 续段优先使用已兼容 SM 6.9 的常规 DXC。常规编译器为项目固定的 1.8 时，自动查找并存的 `dxc-v1.9.2609`。Windows x64 在仓库根目录运行 `python .github/actions/setup-dxc/install.py --ser` 即可安装。缺少可用的新版时自动使用普通双段。`TILEINK_NATIVE_SER_DXC_PATH` 可显式指定续段编译器的绝对路径，优先级最高，路径无效会报错。首段、Vulkan 和其他程序继续使用常规编译器。

调用 `renderer.set_path_entry(pbr::PathEntry::RayGeneration)` 可请求 RayGen。设备、调度尺寸或算法不支持时使用 Compute。`renderer.ray_entry()` 返回最近一次输出实际使用的入口，切换偏好不会清空历史。

着色器根据当前材质表和光源选择变体。只有确认整个材质表无需实体介质栈时才省去体积计算，只有没有 IES 配光时才省去配光表查询。更改材质或配光会在下一次渲染时重新选择。

分段执行时，符合条件的 RAW 路径将区域内像素位置和实例槽无损合并，最多支持 2²⁰ 个实例槽，超出时使用常规记录。

## HDR 环境

用同设备的 `SamplingDevice` 和 `GpuEnvironment::from_hdr` 上传 Radiance RGBE，或将 EXR 解码为场景线性 RGB 后传给 `from_latlong`。经纬图首行朝 +Y，经度从 +X 向 +Z 增加。

```rust
let map = GpuEnvironment::from_hdr(&device, &bytes)?;
let orientation = glam::Quat::from_rotation_y(yaw_radians);
renderer.set_ray_environment(Some(map.rotated(orientation.to_array())?))?;
```

`rotated` 设置从贴图到世界的绝对旋转，四元数按 XYZW 排列。旋转共享辐射与重要性分布。改变方向会使旧输出和光照历史失效，等效的正负四元数不会重复重置。调整视口大小保留覆盖。调用 `renderer.set_ray_environment(None)?` 恢复 `RaySettings::environment` 的常量 RGB。底层接口直接用 `GpuLights::set_environment`。参见[原生分辨率与 Cycles 对照](native-hdri.md)。

## 采样和缓存参数

在 `pbr::RaySettings` 或 Bevy 相机的 `rays::Options` 上逐视口设置。修改选项可能改变采样或历史，比较时应让两个视口分别积累。

| 设置 | 默认值 | 作用和限制 |
| --- | --- | --- |
| `lighting_rate` | `RayLightingRate::Full` | 每帧追踪 100%、75%、50% 或 25% 的光照像素。相机可见性和 RR 引导保持原生分辨率。Studio 和 Blender 用 **Lighting pixels**，Bevy 用 `trace_percent`。降低比例要求 RR 或兼容插件、1 SPP、分层采样、联合 MIS，关闭缓存、路径引导和焦散分支。 |
| `joint_mis` | 开启 | 独立采样把光源选中概率和选中后的方向密度相乘。连接和散射命中使用同一概率。 |
| `path_guiding` | 关闭 | 从上一帧首命中方向增量训练粗、细两层世界空间表。前两个顶点中满足条件的漫反射表面可查询至多两个方向峰，显式连接与散射使用相同的混合密度。与 ORCA、SHaRC 互斥。 |
| `caustics` / `caustic_branches` | 关闭 / 2 | 首次漫反射后遇到低粗糙度金属或透射材质，复用前缀并平均 2 或 4 条后续路径。没有覆盖全部焦散路径。 |
| `cache` | `RadianceCache::Native` | `RadianceCache::Orca { seed_percent: 6.25, voxel_size: 0.0625 }` 手动指定当前帧的种子像素比例和最小世界空间网格边长。仅在支持的 Path 配置下生效。100% 直接使用 Native。详见[全路径追踪实测](path-forest.md)。 |

Path 的 Local 调度在满足条件时能融合执行。RR 使用合并的 HDR 和引导数据。

### 自适应采样的目标误差

`RaySettings::adaptive_target_error` 和 `GpuTransport::adaptive_target_error` 设置 `PathSampling::Adaptive` 的目标标准误差，单位为 `log2(1 + Y)`，Y 为场景线性亮度。默认 0.01。目标为 0 或预算只有 1、2 SPP 时使用完整分层采样，跳过分配，也不产生 `allocation_history()`。负值及非有限目标会被拒绝。

从 3 SPP 起，至少三个有效历史帧才能释放路径。根据历史均值的方差、有效年龄和上一帧第一条路径的亮度偏差，估算满足目标所需的样本数。每个像素至少保留原预算的一半，向上取整。若完整预算也达不到目标，保留全额。相邻像素只能使用已释放的样本。奇数宽度的末列独立处理。按实际路径数归一化，当前帧的亮暗不会改变其自身被纳入估计的概率。

在 Studio 的 Ray tracing 选择 Adaptive 后，用 Target error 设置每台相机的目标，Full 保留完整配额。Bevy 的 `rays::Options::adaptive_target_error` 会随项目保存。缺少该字段的旧项目使用 0.01。对于能量集中在小范围的环境图，窄反射、透射和无亮度历史的表面保留全额，其他像素在历史不足八帧时最多释放四分之一。

这个目标约束的是对减少样本后误差的预测。少量历史可能漏掉罕见高光，实际 RGB 误差仍需对照高采样参考。查看 [HDRI 与目标误差复测](adaptive-hdri.md) 和 [早期分配方法](adaptive-guiding.md)。

原生 `GpuTransport` 还提供实验性 `vertex_merging`。开启后设置正的 `photon_radius`，关闭缓存和焦散分裂。关闭合并且半径为正时，光子只引导采样。见[固定预算和同误差对照](native-budget.md)。

表面和反射运动分别传给 RR。深度、法线和反照率按相机路径生成，详见 [RR 引导](reference-transport.md#dlss-ray-reconstruction)。

[原生分辨率测量与复现](path-experiments.md)包含分档误差、显存口径和选项取舍。

## 为什么优化有效

在没有实体介质的场景里，原积分器仍从每个首命中点沿视线朝相机回查包围介质，并为嵌套介质保留状态。现在根据材质厚度、实际纹理绑定、是否重放和所需输出选择着色器变体。无纹理时跳过纹理槽查询，无透射的背面光源省去遮挡射线。材质表按编码值和纹理资源身份核对，编辑后可切回通用路径。

实体玻璃仍然需要确定相机所在介质。反查沿固定射线前进，先过滤非介质三角形，再提交边界。这样多个重合金属面和相机背后的遮挡物不会消耗 128 次边界预算。嵌套栈仍有 8 层限制。参考图导出会检查有效样本比例，并报告无效样本的位置。

积分保留互补的光源连接和散射命中项。启用联合 MIS 时使用同一套选灯概率和方向密度，避免同一条光路重复计入能量。

光滑金属和透射面在首样本追踪主导镜面方向，得到与亮度无关的几何距离。全反射改走反射方向。距离写入已有的高光引导平面，后续批次保留首样本。主表面运动、深度和法线仍不能单独描述透过玻璃看到的另一个运动物体。材质、光源和相机代际变化会使相关历史失效。显示曝光在最后应用。

ORCA 单开只共享当帧间接光。SHaRC 在世界空间缓存连续帧的辐射度。两者默认关闭。使用 `RadianceCache::Native.with_orca(true).with_sharc(true)` 可同时开启。需要 Path、1 SPP、分层采样、全像素光照、至少两次反弹，并关闭路径引导与焦散分支。组合模式使用 ORCA 的更新比例，先查询 ORCA，未命中才查询 SHaRC。组合更新路径可复用先前的 SHaRC 数据。ORCA 比例为 100% 时仅绕过 ORCA。参考图应关闭两个缓存。

独立 ORCA 在全像素、单样本、已分离首交引导的 Local 路径上支持轻量重建。它需要 NEE-AT、基础贴图和简单材质分量。每个分区仍选一个种子，在两个对称位置中优先选择漫反射概率较高的表面。首段采到窄反射或透射时保留原光路。对可复用的首次间接命中，先处理自发光、材质贴图和法线，再查当前体素和它的上一级。命中后跳过该点完整的散射计算、直接光采样和后续反弹。未命中时正常着色。其他材质组合和 SHaRC 联合模式按原有五级 ORCA 路径处理。

Tileink 独立实现了 [SHaRC 的更新、合并和查询](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)，无需安装该 SDK。回传和重采样参考 [RTXPT 的更新流程](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/Design.md#sharc-update)。Tileink 独立设置更新密度、网格尺度和选灯预算，[Bistro 实测](experiments/bistro-rtxpt.md#sharc-bistro-results)列出这些选择对耗时和误差的影响。

1. 单开时，每帧更新路径数约为像素数的 1/64。在 1920×1080 下每个 8×8 区域轮换选一个位置，额外追踪 32,400 条路径。更新优先复用已准备的相机首交、介质栈和选灯信息，只写缓存。各有效选灯分布各抽一个候选，共用一次可见性查询。相机仍使用完整的选灯预算。
2. 每段光照向最近三个顶点回传。从第 2 或第 3 次反弹起，更新可复用已合并的历史并结束。已命中的历史不会作为新样本重复计数。写入时分离表面发光和材质响应，按更新路径的场景亮度限制异常高亮，查询时恢复当前材质的颜色。显示曝光不会改变缓存。
3. 网格按世界位置、距离层级和朝向观察侧的几何法线分桶。每桶 8 槽，整张表只保留最后一个槽用于测光。每槽 40 字节，分为 8 字节键、16 字节定点累积和 16 字节历史。历史按 10 帧窗口衰减，平移时可从相邻层级补充。连续 64 帧未更新或累加溢出时清空。帧序、视图、场景或光源身份失配会重置缓存。
4. 合并后所有像素都追踪相机路径。仅当间接命中含宽分布散射、光线长度超过单元对角线且覆盖宽度超过 3.5 倍边长时才允许复用。首交、纯镜面、透射、介质内部和未匹配的查询仍实际追踪。空间共享和历史复用仍可能引入漏光与延迟。详见 [Bistro 实测](experiments/bistro-rtxpt.md)。

## 独立播放器

按 **F12** 打开或收起设置。鼠标可独立控制 ORCA、SHaRC 和 NVIDIA Reflex。Reflex 使用呈现端的 NVAPI 或 Vulkan `VK_NV_low_latency2`，关闭时不等待驱动唤醒。**3D GPU** 只使用完成的场景提交时间戳，重建和显示转换计入，界面与呈现排除。**Presented** 是包含 UI 与等待的实际呈现调用速率。GPU 吞吐估算不能衡量输入延迟。

## 可复现的对照

使用 RTX 4090、驱动 621.47、Blender 5.3.1 和六次反弹。室内固定第一机位，1920 × 1080，关闭自适应采样和降噪，排除启动、场景导出和写图。Cycles OptiX 启用持久数据，去掉每档首次渲染后取墙钟中位数。Tileink 预热 12 帧，按 16 帧串行吞吐量换算平均墙钟耗时。两套材质、采样序列及 API 的计时边界并不完全相同。

| SPP | Cycles 墙钟 ms | DX12 墙钟 ms，前 → 后 | Vulkan 墙钟 ms，前 → 后 |
| --- | ---: | ---: | ---: |
| 16 | 169.46 | 223.96 → 125.66 | 225.73 → 128.07 |
| 64 | 630.94 | 897.67 → 500.75 | 882.61 → 516.53 |

16 SPP 单看 GPU 中位耗时，去除无介质场景的回查和无用重放后，DX12 从 222.77 降到 168.09 ms，Vulkan 从 220.75 降到 170.79 ms。再跳过空贴图槽和零贡献遮挡射线，分别降到 124.13 和 127.61 ms。含纹理、体积或重放的项目会保留相应工作，不能据此推算任意模型的加速幅度。

原生 RR 的移动镜头使用 1 SPP。预热后测 120 帧，包含显示转换，排除 PNG 回读与窗口合成。显存为测得的进程峰值减初始占用，包含驱动和 SDK 分配。

| 尺寸 | 后端 | FPS 前 → 后 | GPU 中位 ms 前 → 后 | P95 ms 前 → 后 | P99 ms 前 → 后 | 增量 MiB 前 → 后 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1080p | DX12 | 54.3 → 83.3 | 17.18 → 11.50 | 17.22 → 11.93 | 17.95 → 11.98 | 1942 → 1698 |
| 1080p | Vulkan | 53.3 → 91.0 | 18.03 → 10.67 | 18.08 → 11.05 | 18.08 → 11.07 | 2064 → 1683 |
| 1440p | DX12 | 32.3 → 48.8 | 30.44 → 20.16 | 30.53 → 20.21 | 30.55 → 20.93 | 3114 → 2870 |
| 1440p | Vulkan | 31.1 → 53.0 | 31.80 → 18.63 | 31.86 → 18.67 | 31.87 → 18.92 | 3235 → 2854 |
| 2160p | DX12 | 14.7 → 21.9 | 67.40 → 45.18 | 67.53 → 45.25 | 67.55 → 45.42 | 6409 → 6166 |
| 2160p | Vulkan | 13.7 → 22.7 | 72.38 → 43.26 | 73.73 → 43.93 | 75.45 → 45.72 | 6546 → 6149 |

## 画质与局限

线性 RGB 在显示变换前对照同机位的 Cycles。运动残差取相邻帧误差变化的平均绝对值，包含遮挡和视差。它不能单独区分闪烁与拖影。

- 室内 360 × 240、8 帧、Cycles 1024 SPP。原始分层采样在 1 和 16 SPP 的序列 RMSE 分别为 0.19767 和 0.04036。优化前后的这两项结果保留五位小数一致。DX12 的 40 张浮点图完全一致，Vulkan 最大线性差约 0.03288，平均绝对差约 2.51 × 10⁻⁸。
- 相机展台有 245764 个三角形，测试使用 540 × 360、8 帧、Cycles 512 SPP。相机横移经过遮挡板，主灯在第 2–4 帧降至八分之一。DX12 原始分层采样从 1 到 16 SPP 的 RMSE 从 0.12067 降至 0.02428。原生 RR 从 0.03009 降至 0.02137，低采样下滚花和镜片细节变软，RGB 总量比参考低约 5%。

## 运行

从仓库根目录执行。先按[测量流程](transport-sweep.md)构建对应 SDK 桥。可用 `scripts/reference/benchmark.py` 的 `--stress --scenes optics` 生成带遮挡与灯光变化的展台。复查原相机展台测试时，可在[旧实验版本](https://github.com/Jianqoq/tileink/tree/816c78a268049ca442e2a60f48de825f74f5d241)运行 `scripts/reference/run.py --scene optics`。

```powershell
blender -b target/lt9-interior/interior.blend --python-exit-code 1 -P scripts/reference/cycles_timing.py -- 1920x1080x1x5 1920x1080x16x5 1920x1080x64x3
$env:TRACE_SPP = '1'
$env:TRACE_FRAMES = '120'
$env:TRACE_FX = 'rr'
$env:TRACE_TIMINGS_ONLY = '1'
cargo run --release --example reference_trace -- target/scene-1080 live target/live-1080
cargo run --release --no-default-features --features vulkan --example reference_trace -- target/scene-1080 live target/live-1080
```

`live` 会在输出目录写入 `<backend>-<SPP>-frames.csv`。首帧包含管线准备。从首帧起记录原有的 12 帧启动序列，然后连续测量 `TRACE_FRAMES` 帧。需要图像时，在测量结束后用新视口从头回放相同的相机与采样序列，并在原来的帧号读回。时间线分别标为 `prefix`、`measure` 和 `capture`。通过 Python 测量脚本启动时，着色器缓存默认放在 Cargo 目标目录的 `reference-shaders` 下。可用 `TILEINK_NATIVE_SHADER_CACHE_DIR` 指定目录。详见[中庭复测](hybrid-atrium.md)。

`target/scene-1080` 是导出目录的副本，保留 `triangles.bin`，将 `scene.json` 的 width、height 设为 1920 和 1080。固定机位对照时只保留 cameras 的第一项，用 `bench` 替换 `live`，设置 `TRACE_FX=off`、`TRACE_SAMPLING=stratified` 和对应的 `TRACE_SPP`。改变尺寸后需另行渲染同尺寸参考图才能计算误差。
