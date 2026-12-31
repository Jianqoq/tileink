# GPU 光照传输与 Blender 对照

[GpuTransport](../../src/native/scene3d/sampling/scene/transport.rs) 和 [GpuReferenceTracer](../../src/native/scene3d/sampling/scene/reference.rs) 共用场景、材质、光源和[积分内核](../../src/shaders/sampling/scene/reference.hlsli)。可直接创建这些对象，也可以从 [Studio 的原生光追视口](live-rays.md) 接入。积分阶段输出未降噪的线性 RGB。可选择独立的间接光缓存和降噪后端。见[九项检查、双后端实测与复现方法](transport-sweep.md)。

## 模式与资源

| TransportMode | 主可见性 | 后续路径 | 当帧间接光缓存 |
| --- | --- | --- | --- |
| Path | 积分器查询相机射线 | GPU 射线查询 | 可选 ORCA |
| Reference | 独立抖动，每次从帧 0 开始 | GPU 射线查询 | 禁用 |

### 天空直接光

`Daylight::bake` 可为混合光追、Path 和 Reference 生成线性 HDR 天空。输入为指向太阳的局部单位向量（Y 轴向上）、观察者海拔（米）和气溶胶相对浓度。CPU 预计算 2048 × 1024 纹理并上传，可用 `GpuEnvironment::rotated` 变换方位。改变太阳高度或大气参数才需要重新生成。天空包含太阳盘，额外添加同一方向的太阳会重复计光。近景雾和空气透视需另行设置。光栅背景 `pbr::Scenery` 仍独立绘制。

天空物理模型改编自 Blender 5.3.1 的 MIT 代码，保留[许可](../../src/native/scene3d/sampling/scene/environment/sky-LICENSE-MIT.txt)。日盘按立体角投影，位置接近经纬图接缝时也保持能量。见[资料 D96](research-credits.md)和[场景对照](snapshot-review.md#lighting-from-a-physical-sky)。

启用 NEE-AT 反馈的 Path 在场景还含其他光源、灯表容量足够、环境光能量高度集中的情况下，可将至少 1024 × 512 的环境图划分为 2,812 个天空光源。GPU 首次使用时生成 1024² 等立体角八面体投影，每格取 16 个样本，再根据能量细分。旋转环境时共用分块表。表内索引只用于选灯和反馈，公开的天空光源仍然只有一个 ID。

直接光候选使用块内平均辐射度，光线离开场景时仍读取原始环境图，并按方向反查该块的选灯概率。分块会改变窄高光和部分窗户的重建结果。需要逐方向求值时使用 Reference。小图、宽分布、单独的天空光和不使用反馈的模式继续使用经纬图的累积分布。

独立调用时先提交场景、材质和 `GpuVisibility::run`，确保可见性与当前场景匹配。调用 `GpuTransport::render`，等待提交后读取 `output()`。每个样本使用独立的路径地址，独立模式的胶片使用 Owen Sobol，其他维度使用 PCG。分层模式为每个像素、帧、反弹和采样用途独立扰动二维 Sobol 序列。保持其余参数不变时，增加固定样本数会保留先前的取样。自适应模式共用这套生成器，实际配额和额外分支仍由分配器决定。见[收敛验证](sampling-convergence.md)。Alpha 为有效样本占比。导出必须为 1，不能用丢弃异常值掩盖错误。

Path 和 Reference 都使用 Local。反弹上限低于 2 时直接完成采样。需要队列时，Local 在每个条带上依次发射首段和后续路径，每次处理一个样本。一般每次提交至多 16 个样本。使用稀疏追加队列的自适应分配会把分配和追加留在同一提交内，最多 32 个名义样本。焦散分支不重复入队，顶点合并保留原先每四个样本一组的光子图种子。

迁移旧版 Rust 调用时，移除路径调度枚举、调度字段、路径重采样配置及相应的历史帧查询。构造 `RaySettings` 时继续用 `mode` 选择 Path 或 Reference。直接光的 NEE-AT 选灯反馈和 RR 自身的重建历史各自独立，均可继续使用。低层批量射线查询统一调用 [`GpuQueries::run`](sampling.md)，稀疏输入也按原像素位置返回结果。

融合的 Local 路径默认使用 `PathEntry::Compute`。当 1 SPP 的 Path 使用单独的 RR 相机引导、NEE-AT 和 Local 续追队列时，`GpuTransport` 在兼容设备上默认用 RayGeneration 发射两段光照，相机引导仍用 Compute。两段检查补齐边缘后的派发尺寸。

每条继续追踪的光路只入队一次。对使用独立 RR 引导、全像素单采样、网格灯和分区天空的兼容路径，首段将待追踪的光线入队。续段 RayGen 查询交点，未命中时计算天空贡献，命中时把同一交点交给 ClosestHit。SER 使用下一次是否终止的提示。ClosestHit 负责材质求值、NEE-AT、阴影和下一条光线，后续反弹无需重新入队。采样数和反弹上限保持不变。

命中分发随设备能力自动选择。DX12 需要 DXR 1.2、SM 6.9、硬件重排和兼容的 DXC。Vulkan 需要启用 `VK_EXT_ray_tracing_invocation_reorder` 特性。缺少支持时，或者场景需要体积自由程、解析灯相交等额外状态时，沿用兼容的内联求交路径。不同着色器入口的浮点舍入可能使后续自适应选灯结果不同。

在支持绑定后更新全部所需描述符的 Vulkan 设备上，每个已完成的帧槽可复用同一管线、描述符集和发射尺寸的续段命令。每帧仍更新资源绑定并执行全部光线查询。管线或发射尺寸改变时重新录制。分区加速结构和逐通道分析使用同一着色器直接录制。

支持 SER 的 DX12 续段优先使用已兼容 SM 6.9 的常规 DXC。常规编译器为项目固定的 1.8 时，自动查找并存的 `dxc-v1.9.2609`。Windows x64 在仓库根目录运行 `python .github/actions/setup-dxc/install.py --ser` 即可安装。缺少可用的新版时自动使用普通双段。`TILEINK_NATIVE_SER_DXC_PATH` 可显式指定续段编译器的绝对路径，优先级最高，路径无效会报错。首段、Vulkan 和其他程序继续使用常规编译器。

通过 `GpuTransport::set_path_entry` 可显式请求 Compute 或 RayGeneration。`GpuReferenceTracer::path_entry` 控制独立追踪器的融合入口。设备、算法或尺寸不支持时使用 Compute。两个入口保留相同的内联查询和采样。调用 `active_entry()` 检查已发布图像的实际光照入口，尚无输出时返回 `None`。切换偏好不会重置降噪历史。

独立调用 `GpuVisibility::run` 使用硬件射线查询。引擎可用 `render_raster` 提供同相机、同实例槽和同三角形序号的四层 RGBA32F 可见性图集。依次写入朝向相机的单位几何法线及世界距离、实例和图元索引与透视校正重心坐标、前帧减当前帧的像素位移、世界坐标与命中标记。

`signals` 仅返回同一可见性流、同一序号的像素中心辐亮度、命中图集和材质图集。抖动、外部图集、重新提交相机和替换材质会使其不可用。打开 `split_signals` 可取得漫反射和高光辐亮度、各自的亮度加权命中距离、法线与粗糙度、漫反射率、F0 和自发光。

### DLSS Ray Reconstruction

内置重建统一使用 `RayFilter::Rtxpt(RayModel::F)` 或运行时默认模型。独立调用 `GpuRayFilter` 时，积分前打开 `GpuTransport.rtxpt_guides`。第三方插件需要分离光照时仍可单独申请。内置 RR 直接读取合并后的 HDR，不需要分离光照或屏幕材质图集。

Path 每帧只生成一份引导。单样本路径使用相机抖动。启用多样本亚像素覆盖时，第一条路径位于像素中心并生成引导，其余路径按各自的胶片位置求交，颜色按样本数取平均。最多三层表面参与构造引导。一次 RR 求值接收 HDR、反向 Z 深度、表面和反射运动、漫反射和镜面反照率、打包的世界空间法线与粗糙度。输出复制只恢复样本有效性，不额外修正亮度或合成阳光。

阅读 [DLSS SDK 许可](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/LICENSE.txt) 后，可用 [构建脚本](../../scripts/ps1/build_ray_filters.ps1) 生成 ABI 5 的 `tileink_rr.dll` 并设置 `TILEINK_DLSS_RR`。升级时需要同步更新应用和桥接库。

## 光源与估计量

- 设置米制场景下的方向光照度、点光与聚光光强、单面矩形亮度。用 `Light::lux`、`Light::lumens` 或直接提供线性参数。点光总通量除以 4π，矩形除以 π × 面积，聚光按内外锥之间的余弦二次曲线积分。网格光源沿用逐三角形的辐亮度和单双面约定。RGB 是逐通道量，未做光谱与明视觉效率换算。
- `GpuEnvironment::from_hdr` 读取 Radiance RGBE 等距柱状全景，保留大于 1 的值。原有线性数组入口仍可用。条件与边缘分布由 GPU 生成。
- `IesProfile::parse` 支持 LM-63 Type C、TILT=NONE、水平起点 0° 和终点 0/90/180/360°。提供零度轴与 C0 切向，按非均匀角度双线性插值。将测量峰值乘灯色作为点光强度，再用 `set_ies` 绑定零基灯槽。表按峰值归一化。改灯保留相同点光槽，重排时需重新关联。IES 影响最终直连，包括复用路径。选灯代理仍使用峰值，窄光束的采样效率有限。
- [直接连接](../../src/shaders/sampling/scene/connections.hlsli) 按光源树提案概率补偿选灯。BSDF 射线独立查询实际命中的发光面和天空。两侧使用互补的条件方向密度平方权重。条件密度不含选灯概率，权重和为一。镜面离散事件独立结算。登记网格的辐亮度优先，未登记自发光只通过路径命中。没有几何的矩形按紧凑面板列表逐一检查，很多矩形时成本随数量增长。
- 旧参考积分器要求 BSDF 延续射线与刚选中的光源相交，稀有命中再乘很大的选灯逆概率。现在延续射线直接读取真实光源，去掉这项高方差乘数。保留可达的反射、透射与焦散路径，不裁剪亮度。小光源穿过连续理想折射面到漫反射面的焦散仍可能很难采中。没有专用光子映射或流形求解器。

## 材质与介质

原生材质默认使用各介质的绝对折射率，按辐亮度模式换算透射能量。Blender 导出的单独 Glass BSDF 使用 `Workflow::GlassBsdf`，按每个表面的折射率比值和朝向求折射，透射权重不乘额外的折射率平方因子。介质栈仍按实例保存吸收路径。两种约定在嵌套边界、相机位于玻璃内部或射线没有穿出时会有差异。参见[来源 D91](research-credits.md)与[复现记录](snapshot-review.md#glass-node-conventions-and-the-tank)。

[着色响应](../../src/shaders/sampling/scene/response.hlsli) 对介电反射使用视线与微表面半向量的夹角。用于提案的最小选择概率不参与能量分配。[GGX 表](../../src/native/scene3d/sampling/scene/energy.rs) 在进程内预计算一次，按 33 × 33 个视角和粗糙度节点，每格积分 4096 个可见法线。GPU 双线性查表，以方向缺失能量和余弦平均值形成 Kulla–Conty 型多散射项。金属按颜色补偿，介电层按剩余能量分配漫反射，清漆与绒面保留分层预算。各向异性补偿采用等效粗糙度，非 1.5 折射率使用近似调整。[实体玻璃补偿表](../../src/native/scene3d/sampling/scene/energy/dielectric.rs) 对方向损失的分段线性插值乘以余弦后精确积分，使掠射角附近的能量也计入双向归一化。薄膜、绒面和粗糙玻璃与 Cycles 的处理仍有差异。

[介质栈](../../src/shaders/sampling/scene/media.hlsli) 支持八层闭合实体，以实例区分共享材质。最后进入者生效，离开埋藏的实体时只更新成员关系。相机反向检查最多 128 次交点。每个体应独立实例化，绕序一致。玻璃和液体分别设置折射率、厚度标记、衰减颜色和参考距离。根据实际世界距离执行 [Beer–Lambert 吸收](../../src/shaders/sampling/scene/medium_transport.hlsli)，体散射采用均匀介质、指数自由程与各向同性相函数。散射色为碰撞后的存活权重，散射距离为平均自由程。无穷距离关闭对应效果。当前不支持空间变化密度和各向异性相函数。

实体玻璃可设置 `Material::dispersion` 指定对称 RGB 偏移，或设置 `Material::abbe_number` 给出与 d 线折射率配套的阿贝数。两者互斥。Blender 5.3 的 Principled 常量输入按阿贝数除以正的色散强度换算，强度为零时关闭。混合光追支持 RGB 折射色散。全路径、渐进参考、光子发射和缓存更新使用材质的中心折射率。参见[标准观察者与 D65 校准](spectral-calibration.md)和[历史离散光谱对照](snapshot-review.md#carrying-a-band-along-complete-paths)。

全路径可计算薄玻璃对仅由直接连接采样的解析光源的彩色透射。采样选中的光源到接收点之间，逐个薄片累乘覆盖率、薄片 Fresnel 透射和材质颜色。面光、网格灯和天空的玻璃透射仍由路径延续估计。实体折射保留原有介质追踪。见 [D114](research-credits.md)。

`RaySettings::thin_glass_direct_lighting` 默认为 `true`。Path 模式可逐帧设置为 `false`，直接选择普通阴影着色器，并重新开始光照历史。开启时仍只在材质表有薄玻璃且场景有解析灯时启用对应特化。Reference 和渐进参考始终计算这项透射。`reference_trace --blender` 的逐帧请求可使用同名布尔字段，旧请求省略该字段时按开启处理。[着色器特化参考 D114d](research-credits.md)

## 路径和间接光缓存

默认使用 `RadianceCache::Native`，按指定的路径深度和样本预算求积。选择 `RadianceCache::Orca` 时，先在指定比例的像素上完整追踪，再为合适的漫反射次级命中查询当帧网格。没有匹配时继续追踪。直接光、首命中属性和降噪器的时间历史独立于网格。配置限制、近似误差和测量方法见[全路径追踪实测](path-forest.md)。

## 复现与数值验收

当前图像对照见[小场景 PNG 快照](../../tests/transport_quality/README.md)。以下命令在[旧实验版本](https://github.com/Jianqoq/tileink/tree/816c78a268049ca442e2a60f48de825f74f5d241)运行。

需要原生 Rust 工具链、Python、NumPy、支持射线查询的 GPU 和 Blender。本轮使用 Blender 5.3.1、OptiX 和同一份导出几何。

```powershell
python scripts/reference/run.py --blender "F:\Blender\blender.exe" --output target/atelier-new --max-backend-mae 0.0001 --max-reference-rmse 0.03
python scripts/reference/run.py --blender "F:\Blender\blender.exe" --scene glass --width 360 --frames 2 --cycles-samples 256 --samples 16 128
```

选择新目录。用 `--cpu` 可让 Cycles 改用 CPU。每个场景生成同名 Blender 工程和 GLB、求值后的三角形与角点法线、材质参数、相机和光源。两个后端直接读取 `scene.json` 和 `triangles.bin`。仅映射生成脚本中的 Principled 参数。用 `review.html` 比较同机位的原图，`metrics.json` 记录显示变换前的线性误差。两端和 Cycles 使用不同随机序列。帧间残差包含视差，不能单独代表闪烁。

[展台](https://github.com/Jianqoq/tileink/blob/816c78a268049ca442e2a60f48de825f74f5d241/scripts/reference/workshop.py) 三机位为 480 × 320、六次次级命中。Cycles 为 512 样本。以下为本机实测。

| 样本 | DX12 / Vulkan 平均绝对误差 | DX12 均方根误差 | DX12 RGB 总量比 | DX12 帧间残差 | 后端间平均绝对误差 |
| --- | --- | --- | --- | --- | --- |
| 16 | 0.022819 / 0.022819 | 0.04339 | 1.00187 | 0.01445 | 0.00000211 |
| 128 | 0.008853 / 0.008853 | 0.01606 | 1.00137 | 0.00667 | 0.00000240 |
| 512 | 0.005098 / 0.005098 | 0.00929 | 1.00149 | 0.00428 | 0.00000229 |

旧版 512 样本总量比为 1.0386，均方根误差 0.02373。固定 128 样本，单改高光角度后总量比从 1.03851 变为 0.97142，加入分层能量修正后为 1.00143。解耦选灯后，单通道峰值误差从 7.129 降至 0.861。没有曝光校准。单个场景接近参考仍不能证明所有材质一致。

[扩展场景](https://github.com/Jianqoq/tileink/blob/816c78a268049ca442e2a60f48de825f74f5d241/scripts/reference/industrial.py) 为原创程序化测试模型，每组两个机位，360 × 240，Tileink 128 样本，Cycles 256 样本。

| 场景 | 三角形 | DX12 / Vulkan 平均绝对误差 | DX12 总量偏差 |
| --- | --- | --- | --- |
| interior 室内 | 86,860 | 0.009679 / 0.009679 | +0.265% |
| automotive 汽车 | 119,024 | 0.007150 / 0.007150 | +0.053% |
| machine 机械 | 124,020 | 0.006870 / 0.006869 | +0.282% |
| glass 玻璃 | 128,828 | 0.011274 / 0.011275 | +0.076% |

[解析测试](../../tests/sampling_query/integration.rs) 检查镜面漏掉天空、斜射高光、匹配折射率、彩色吸收、自由程、HDR、IES 与直连重复计数。[路径测试](../../tests/sampling_query/transport.rs) 检查白炉、镜面二次命中、上帧引导数据失效及多灯收敛。用 `python scripts/reference/test_compare.py` 检查报告与异常输入。
