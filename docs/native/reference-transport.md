# GPU 光照传输与 Blender 对照

[GpuTransport](../../src/native/scene3d/sampling/scene/transport.rs) 和 [GpuReferenceTracer](../../src/native/scene3d/sampling/scene/reference.rs) 共用场景、材质、光源和[积分内核](../../src/shaders/sampling/scene/reference.hlsli)。可直接创建这些对象，也可以从 [Studio 的原生光追视口](live-rays.md) 接入。积分阶段输出未降噪的线性 RGB。可选择独立的间接光缓存和降噪后端。见[九项检查、双后端实测与复现方法](transport-sweep.md)。

## 模式与资源

| TransportMode | 主可见性 | 后续路径 | 当帧间接光缓存 |
| --- | --- | --- | --- |
| Hybrid | 消费主可见性，额外亚像素样本独立求交 | GPU 射线查询 | 关闭 |
| Path | 积分器查询相机射线 | GPU 射线查询 | 可选 ORCA |
| Reference | 独立抖动，每次从帧 0 开始 | GPU 射线查询 | 禁用 |

独立调用时先提交场景、材质和 `GpuVisibility::run`，确保可见性与当前场景匹配。调用 `GpuTransport::render`，等待提交后读取 `output()`。每个样本使用独立的路径地址，独立模式的胶片使用 Owen Sobol，其他维度使用 PCG。分层模式为每个像素、帧、反弹和采样用途独立扰动二维 Sobol 序列。保持其余参数不变时，增加固定样本数会保留先前的取样。自适应模式共用这套生成器，实际配额和额外分支仍由分配器决定。见[收敛验证](sampling-convergence.md)。默认 Megakernel 每批至多 16 次积分调度，每次至多 4 个样本，单批可直接写一张 RGBA32F 图，需要跨调度累积时再分配第二张图交替读写。Alpha 为有效样本占比。导出必须为 1，不能用丢弃异常值掩盖错误。

三个模式均可选 [Local 调度](local-coverage.md)。在 `GpuTransport` 或 `GpuReferenceTracer` 设置 `schedule = PathSchedule::Local`，通过 `active_schedule()` 检查输出。反弹上限低于 2 时使用 Megakernel。Local 在每个条带上依次发射首段和后续路径，每次处理一个样本。一般每次提交至多 16 个样本。使用稀疏追加队列的自适应分配会把分配和追加留在同一提交内，最多 32 个名义样本。焦散分支不重复入队，顶点合并保留原先每四个样本一组的光子图种子。

融合的 Local 路径默认使用 `PathEntry::Compute`。通过 `GpuTransport::set_path_entry(PathEntry::RayGeneration)` 或 `GpuReferenceTracer::path_entry` 请求 RayGen。需要光追管线支持且尺寸符合限制，不兼容时保留 Compute。两个入口执行相同的内联查询与采样。调用 `active_entry()` 检查已发布图像的实际入口，尚无输出时返回 `None`。入口偏好变更不会重置降噪历史。

独立调用 `GpuVisibility::run` 使用硬件射线查询。引擎可用 `render_raster` 提供同相机、同实例槽和同三角形序号的四层 RGBA32F 可见性图集。依次写入朝向相机的单位几何法线及世界距离、实例和图元索引与透视校正重心坐标、前帧减当前帧的像素位移、世界坐标与命中标记。

[原生视口 Hybrid](hybrid-gbuffer.md) 在 `Scene::render_rays` 内用索引绘制生成紧凑可见性，再解析到同一个 `GpuVisibility`，可以直接供选灯和光传输使用。它与独立 PBR 视口各自持有附件。

`signals` 仅返回同一可见性流、同一序号的像素中心辐亮度、命中图集和材质图集。抖动、外部图集、重新提交相机和替换材质会使其不可用。打开 `split_signals` 可取得漫反射和高光辐亮度、各自的亮度加权命中距离、法线与粗糙度、漫反射率、F0 和自发光。`GpuRayFilter` 读取同一帧的分量与运动图集，分别接入 REBLUR、RELAX 或 DLSS RR。

### Path 多采样与 RR

通过 `Scene::render_rays` 使用 Path 和 RR 时，1 SPP 继续按帧抖动投影。2 SPP 及以上使用稳定的像素中心首交生成深度、法线和运动矢量。其余路径在像素内分别检查可见性。RR 收到按覆盖积分后的颜色和零投影抖动，同一帧的路径总数保持不变。更多位置可能命中不同材质，耗时会随场景变化。

通过 `RaySettings::filter` 或插件链注册内置 RR 都会启用这个行为。第三方重建插件可通过 `RayPlugin::supports_path_coverage` 明确选择，默认保持原有投影。Path 的 REBLUR、RELAX 和无降噪路径沿用原有采样方式。

### RR 重建与平均亮度

原生分辨率下，Tileink 在合成前比较当前帧实际送进 RR 的线性 HDR 信号和 SDK 输出。每个 32 × 32 区域统计亮度差、差值平方和、重建亮度平方根之和，以及由漫反射和镜面反照率加权的平方根之和。相邻 7 × 7 个区域用中心权重更高的三角核合并。只有差值相对于采样波动足够大，且多个区域的偏差方向一致时，才会恢复低频亮度。单个极亮样本或只有一个区域发生变化时，保留原重建结果。

先按区域反照率分配偏差，再插值到各像素。合成时按重建亮度的平方根分配差值，RGB 共用同一比例，纯黑保持为黑。直接保留的覆盖样本不参与估计，单独解析的直射阳光在最后加回。该过程不会改变相机曝光、路径采样或 RR 历史。每帧临时使用两张低分辨率纹理，1920 × 1080 时为 60 × 34 个 RGBA32F 和 R32F 纹素，共 40,800 字节，不含分配对齐。RAW 和 NRD 不执行这两次调度。

这是对区域平均亮度的统计约束。高频细节仍取自 RR，无法保证逐像素还原离线参考。比较时应使用同一镜头、材质、风动相位和显示变换，在色调映射前测量亮度。

## 光源与估计量

- 设置米制场景下的方向光照度、点光与聚光光强、单面矩形亮度。用 `Light::lux`、`Light::lumens` 或直接提供线性参数。点光总通量除以 4π，矩形除以 π × 面积，聚光按内外锥之间的余弦二次曲线积分。网格光源沿用逐三角形的辐亮度和单双面约定。RGB 是逐通道量，未做光谱与明视觉效率换算。
- `GpuEnvironment::from_hdr` 读取 Radiance RGBE 等距柱状全景，保留大于 1 的值。原有线性数组入口仍可用。条件与边缘分布由 GPU 生成。
- `IesProfile::parse` 支持 LM-63 Type C、TILT=NONE、水平起点 0° 和终点 0/90/180/360°。提供零度轴与 C0 切向，按非均匀角度双线性插值。将测量峰值乘灯色作为点光强度，再用 `set_ies` 绑定零基灯槽。表按峰值归一化。改灯保留相同点光槽，重排时需重新关联。IES 影响最终直连，包括复用路径。选灯代理仍使用峰值，窄光束的采样效率有限。
- [直接连接](../../src/shaders/sampling/scene/connections.hlsli) 按光源树提案概率补偿选灯。BSDF 射线独立查询实际命中的发光面和天空。两侧使用互补的条件方向密度平方权重。条件密度不含选灯概率，权重和为一。镜面离散事件独立结算。登记网格的辐亮度优先，未登记自发光只通过路径命中。没有几何的矩形按紧凑面板列表逐一检查，很多矩形时成本随数量增长。
- 旧参考积分器要求 BSDF 延续射线与刚选中的光源相交，稀有命中再乘很大的选灯逆概率。现在延续射线直接读取真实光源，去掉这项高方差乘数。保留可达的反射、透射与焦散路径，不裁剪亮度。小光源穿过连续理想折射面到漫反射面的焦散仍可能很难采中。没有专用光子映射或流形求解器。

## 材质与介质

[着色响应](../../src/shaders/sampling/scene/response.hlsli) 对介电反射使用视线与微表面半向量的夹角。用于提案的最小选择概率不参与能量分配。[GGX 表](../../src/native/scene3d/sampling/scene/energy.rs) 在进程内预计算一次，按 33 × 33 个视角和粗糙度节点，每格积分 4096 个可见法线。GPU 双线性查表，以方向缺失能量和余弦平均值形成 Kulla–Conty 型多散射项。金属按颜色补偿，介电层按剩余能量分配漫反射，清漆与绒面保留分层预算。各向异性补偿采用等效粗糙度，非 1.5 折射率使用近似调整。[实体玻璃补偿表](../../src/native/scene3d/sampling/scene/energy/dielectric.rs) 对方向损失的分段线性插值乘以余弦后精确积分，使掠射角附近的能量也计入双向归一化。薄膜、绒面和粗糙玻璃与 Cycles 的处理仍有差异。

[介质栈](../../src/shaders/sampling/scene/media.hlsli) 支持八层闭合实体，以实例区分共享材质。最后进入者生效，离开埋藏的实体时只更新成员关系。相机反向检查最多 128 次交点。每个体应独立实例化，绕序一致。玻璃和液体分别设置折射率、厚度标记、衰减颜色和参考距离。根据实际世界距离执行 [Beer–Lambert 吸收](../../src/shaders/sampling/scene/medium_transport.hlsli)，体散射采用均匀介质、指数自由程与各向同性相函数。散射色为碰撞后的存活权重，散射距离为平均自由程。无穷距离关闭对应效果。当前不支持空间变化密度、各向异性相函数或光谱色散。

## 路径和间接光缓存

默认使用 `RadianceCache::Native`，按指定的路径深度和样本预算求积。选择 `RadianceCache::Orca` 时，先在指定比例的像素上完整追踪，再为合适的漫反射次级命中查询当帧网格。没有匹配时继续追踪。直接光、首命中属性和降噪器的时间历史独立于网格。配置限制、近似误差和测量方法见[全路径追踪实测](path-forest.md)。

## 复现与数值验收

需要原生 Rust 工具链、Python、NumPy、支持射线查询的 GPU 和 Blender。本轮使用 Blender 5.3.1、OptiX 和同一份导出几何。

```powershell
python scripts/reference/run.py --blender "F:\Blender\blender.exe" --output target/atelier-new --max-backend-mae 0.0001 --max-reference-rmse 0.03
python scripts/reference/run.py --blender "F:\Blender\blender.exe" --scene glass --width 360 --frames 2 --cycles-samples 256 --samples 16 128
```

选择新目录。用 `--cpu` 可让 Cycles 改用 CPU。每个场景生成同名 Blender 工程和 GLB、求值后的三角形与角点法线、材质参数、相机和光源。两个后端直接读取 `scene.json` 和 `triangles.bin`。仅映射生成脚本中的 Principled 参数。用 `review.html` 比较同机位的原图，`metrics.json` 记录显示变换前的线性误差。两端和 Cycles 使用不同随机序列。帧间残差包含视差，不能单独代表闪烁。

[展台](../../scripts/reference/workshop.py) 三机位为 480 × 320、六次次级命中。Cycles 为 512 样本。以下为本机实测。

| 样本 | DX12 / Vulkan 平均绝对误差 | DX12 均方根误差 | DX12 RGB 总量比 | DX12 帧间残差 | 后端间平均绝对误差 |
| --- | --- | --- | --- | --- | --- |
| 16 | 0.022819 / 0.022819 | 0.04339 | 1.00187 | 0.01445 | 0.00000211 |
| 128 | 0.008853 / 0.008853 | 0.01606 | 1.00137 | 0.00667 | 0.00000240 |
| 512 | 0.005098 / 0.005098 | 0.00929 | 1.00149 | 0.00428 | 0.00000229 |

旧版 512 样本总量比为 1.0386，均方根误差 0.02373。固定 128 样本，单改高光角度后总量比从 1.03851 变为 0.97142，加入分层能量修正后为 1.00143。解耦选灯后，单通道峰值误差从 7.129 降至 0.861。没有曝光校准。单个场景接近参考仍不能证明所有材质一致。

[扩展场景](../../scripts/reference/industrial.py) 为原创程序化测试模型，每组两个机位，360 × 240，Tileink 128 样本，Cycles 256 样本。

| 场景 | 三角形 | DX12 / Vulkan 平均绝对误差 | DX12 总量偏差 |
| --- | --- | --- | --- |
| interior 室内 | 86,860 | 0.009679 / 0.009679 | +0.265% |
| automotive 汽车 | 119,024 | 0.007150 / 0.007150 | +0.053% |
| machine 机械 | 124,020 | 0.006870 / 0.006869 | +0.282% |
| glass 玻璃 | 128,828 | 0.011274 / 0.011275 | +0.076% |

[解析测试](../../tests/sampling_query/integration.rs) 检查镜面漏掉天空、斜射高光、匹配折射率、彩色吸收、自由程、HDR、IES 与直连重复计数。[路径测试](../../tests/sampling_query/transport.rs) 检查白炉、镜面二次命中、上帧引导数据失效及多灯收敛。用 `python scripts/reference/test_compare.py` 检查报告与异常输入。
