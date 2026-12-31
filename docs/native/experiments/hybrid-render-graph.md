# 通用 3D RenderGraph 与 Bistro 后端对照

分支 `codex/hybrid-restart`，基线 `5f6dc3767`。混合光追是通用帧图的第一个调用方。该编译器处理导入、逻辑资源边、显式执行边、导出、拓扑顺序和逻辑生存期。选项变化时才重新编译。具体资源仍由渲染器管理，GPU 屏障和提交仍由现有原生后端录制。

## 测量范围

- Tileink 使用本机 Bistro Outside 回放，原生 1920 × 1080，固定机位、灯表、曝光和种子。硬件首交查询，7,386,522 个三角形，191,446 个 OMM 三角形。全效果档开启原有的间接光、反射与透射、NRD 漫射和镜面降噪、DLAA。场景无独立主方向光，SIGMA 未派发。
- 直接光档保留同一几何、选灯、直接光、GTAO 与显示变换，关闭间接光、反射与透射、降噪和最终重建。各档预热 30 帧再采 60 帧；离屏计 GPU 提交，按 1000 除以平均毫秒计算等效 FPS。显存为设备用量采样峰值。
- RTX 4090，NVIDIA 621.47。Tileink 的 DX12 回放日志确认 Agility SDK 620 生效，普通着色器编译器为 DXC 1.8.2502.8。原图与候选以相同配置回放。不将录制计时、GPU 阶段计时与窗口呈现帧时混用。
- Falcor 使用 9.0 的 Release 构建，固定到 `759aad033ff610fb0d82c74f7e0a508d0096d5f2`。本机使用 VS 2022 和 Windows SDK 10.0.26100，DX12 使用 Falcor 依赖包内的 Agility 1.717.0-preview 和 DXC 1.8.2505.28。为适配旧依赖，CMake 设置 `CMAKE_POLICY_VERSION_MINIMUM=3.5`、`CMAKE_CUDA_COMPILER=NOTFOUND`、`FALCOR_ENABLE_USD=OFF`。执行前补齐相邻 DXC DLL、Agility 子目录和 NVAPI shader 头文件。
- Falcor 的共享计时范围为 VBufferRT → RTXDIPass → ToneMapper。原生 Vulkan 和 DX12 均从同一个 glTF 转换版本加载。Falcor 处理 7,381,366 个实例化三角形、3,457 个网格实例、65 个解析灯。glTF 转换将有限面积解析灯近似为点光或聚光，材质、纹理格式及裁切处理也有差异。两端的完整混合管线速度不能从这个直接光图换算。Falcor 单帧图仅用于查看。

## 通用帧图复测

| 后端与模式 | GPU 平均，ms | GPU 等效 FPS | GPU P95，ms | 显存峰值，MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 全效果 | 28.069 → 26.444 | 35.63 → 37.82 | 30.629 → 27.240 | 5,499.8 → 5,507.9 |
| Vulkan 全效果 | 25.986 → 25.845 | 38.48 → 38.69 | 28.159 → 26.960 | 6,032.0 → 6,024.3 |
| DX12 直接光 | 3.087 → 2.951 | 323.96 → 338.88 | 3.601 → 3.483 | 4,674.4 → 4,624.4 |
| Vulkan 直接光 | 2.946 → 2.916 | 339.45 → 342.88 | 3.441 → 3.443 | 4,751.8 → 4,697.7 |

旧值汇总 A/D 的 120 帧。新值取通用帧图的 60 帧。全效果的原地重跑也会波动，上表不将 DX12 的单轮改善归因于图编译器。

两端的直接光 PNG 与同后端原版逐像素一致。全效果 PNG 的平均绝对 RGB 像素差分别为 DX12 0.035、Vulkan 0.035，单位为 0–255 的单个颜色分量。旧版两次重跑分别相差 0.030 和 0.037；这些数字是同版本回放的稳定性检查。

## 关闭模块的工作量

同时关闭间接光与光学时，Ambient 编译到无工作队列的着色器变体。原生录制不分配和绑定该队列与 HDR 反馈纹理，也不派发队列清零。1080p 移除的逻辑大小为 `1920 × 1080 × (8 + 16) + 52` 字节，约 47.46 MiB。这个计算不含驱动的对齐、缓冲池和其他设备上的额外分配。

DX12 和 Vulkan 的直接光 GPU 明细都少一次 `clear_grid`；其余 7 个采样派发和显示相关派发仍在。DX12 峰值少约 50 MiB，Vulkan 少约 54 MiB。关闭选项只会更新编译计划，稳态帧复用该计划。

## 阶段边界试验

第一轮用固定帧表做 A/B/B/A，从原始录制中分离出可选阶段，验证关闭阶段能回收资源。通用编译器接入后，用相同设置再跑一轮，验证依赖图生成的顺序和实际输出。另在独立试验二进制把 Bistro 原本的反射派发和光学续段合成一个 shader 派发，其余阶段不改。

| 后端 | 原始设置全效果 A/D 平均 / P95，ms | 固定帧表全效果 B/C 平均 / P95，ms | 第一轮合并光学平均 / P95，ms | 原始直接光 A/D 平均 / P95，ms | 固定帧表直接光 B/C 平均 / P95，ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 28.069 / 30.629 | 27.367 / 29.372 | 26.723 / 28.051 | 3.087 / 3.601 | 3.075 / 3.622 |
| Vulkan | 25.986 / 28.159 | 26.098 / 28.378 | 25.773 / 28.390 | 2.946 / 3.441 | 2.984 / 3.454 |

图级保留独立的直接光、阴影、间接光、光学与重建节点。光学节点仍按原条件选择内部是否分派反射和续段。通用帧图的融合复测中，DX12 从 26.444 ms 变成 26.601 ms，P95 从 27.240 ms 变成 28.588 ms。Vulkan 从 25.845 ms 变成 25.466 ms，P95 从 26.960 ms 变成 26.867 ms。融合只作为对照保留在日志中。继续使用原有的一批 GPU 提交。

第一轮某次烟测载入了 ABI 6 的 NRD 桥接库并回退到空间滤波。正式对照切换为该分支需要的 ABI 5，并用实际选中的两路 NRD 和 DLAA 确认配置。烟测不计入表中。

## Tileink 回归验证

通用编译器的两个 Release 单元测试覆盖跨注册顺序依赖、裁剪、导出生命周期、显式执行边、缺失输入和循环。混合图的测试遍历 128 组功能开关，检查阶段顺序和计划缓存。DX12 与 Vulkan 各通过以下三个 Release GPU 测试，单线程串行执行。

- `hybrid_single_sun_occlusion_mask_and_reprojection`
- `hybrid_independent_filters_preserve_fractional_shadow_reflection_and_aa`
- `hybrid_split_intervals_keep_indirect_energy_and_forget_disappearing_surfaces`

DX12 小场景测试使用系统运行时 616。上表的性能回放单独确认了 Agility 620。格式检查与两个后端的 Release Clippy 均通过，保留仓库已有告警。

## Falcor 实际运行

首版导出的数据贴图顺序错误，且丢失了镜面／光泽材质的表面参数。Bistro 源输入的 3,462 个实例中有 2,547 个使用该流程。源回放的三张图依次是表面参数、透射与法线。镜面／光泽的表面图存 sRGB 镜面颜色和线性光泽 alpha，金属度／粗糙度的表面图存线性 G 粗糙度和 B 金属度。

改从回放格式读取实际槽位，按 Tileink 的表面求值转换镜面／光泽，并在写出纹理时烘焙材质因子。保留显式 alpha 裁切的覆盖率，Falcor 脚本恢复发光强度、透射、薄面和折射率。该过程使用导出位置采样，纹理过滤次序及部分材质功能仍有差异。 [Tileink 回放槽位](../../../examples/reference_trace/assets.rs) · [Tileink 表面求值](../../../src/shaders/sampling/scene/evaluate.hlsli)

核对 2,169 个实例的法线贴图、165 个实例的裁切模式及各实例的发光强度。重新导出的 glTF 包含 385 种材质与 649 张纹理。Falcor DX12 新导入恢复了 371 种实际使用的材质属性。修正前后用同一块车漆区域检查，DX12 直接光的 RGB 中位数从 `[0, 0, 0]` 变为 `[2, 10, 49]`。

DX12 与 Vulkan 都从修正后的同一 glTF 文件重新导入，均显示 3,292 个不透明实例，其余 165 个实例对应裁切材质。预热 30 帧，取分析器最后 60 个样本。Falcor 场景内存来自 `scene.memory_usage`。

| 后端 | 图平均，ms | GPU 等效 FPS | 图 P95，ms | VBufferRT / RTXDI / ToneMapper，ms | 场景内存，MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 10.149 | 98.54 | 10.779 | 0.291 / 9.823 / 0.034 | 15,016.0 |
| Vulkan | 12.285 | 81.40 | 13.830 | 0.292 / 11.957 / 0.033 | 14,991.1 |

RTXDI 花时最多的是最终着色，DX12 4.581 ms、Vulkan 5.198 ms。两端的初始候选生成分别为 1.688 与 2.542 ms，候选可见性检查为 0.416 与 0.485 ms，属于 RTXDI 的子阶段。Tileink 的直接光路径以及实际资源与 Falcor 不同，以上适合定位各自的阶段热点。Falcor 场景内存的口径也与 Tileink 的设备用量峰值不同。

首版错误材质加场景缓存使用了 1,523 个不透明实例，DX12 和 Vulkan 的平均 / P95 分别为 14.228 / 15.462 ms 和 16.029 / 16.950 ms。早期 Vulkan 烟测没有读共享缓存，使用首版材质与调整前的环境贴图方位，不透明实例 3,252 个，五帧平均 9.679 ms。重新导入修正材质后，如果 Vulkan 仍重用 Falcor 场景缓存，不透明实例只剩 1,527 个且直接光图再次变暗，平均 / P95 为 19.815 / 20.454 ms。正式结果使用重新导入的配置。这组变化同时涉及资产表示和实际工作量。

[Falcor 渲染图](../../../tests/falcor/README.md)另含 Vulkan PathTracer 预览，使用 Falcor 自带的 MinimalPayload 追踪和 AccumulatePass。上表计时是直接光图。Tileink 的完整帧、纯直接光帧及本机原始结果位于工作树的 `artifact/render-graph`。

### RTXDI 预览的暗区与噪点

首轮 RTXDI 预览直接把单帧 `RTXDIPass.color` 交给 ToneMapper。Falcor 的独立 `RTXDIPass` 在首交对最终选中的光样本做一次可见性检查，再合成直接漫反射、直接高光和自发光。首交后没有继续追踪透射、镜中场景或间接反弹。 [Falcor 9.0 RTXDI 示例](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/scripts/RTXDI.py) · [最终着色](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/RTXDIPass/FinalShading.cs.slang)

DX12 960 × 540 对照固定相机、重新导入的材质、灯表和曝光。单帧显示图中 48.1% 的像素 RGB 全为 0，线性累积 192 帧再走相同 ToneMapper 后为 18.5%。零反弹 PathTracer 用独立 NEE 直接估计也保留了深色橱窗和门洞。该检查把单样本波动与首交后的光路覆盖分开。

另关闭循环内的解析灯与网格灯照明，只比较天空直接光。各图累积 768 帧，取 EXR 区域平均线性亮度，下表单位为 `0.001`。

| 位置 | 默认 Basic | 带可见性查询的 RayTraced | 关闭时空复用 | PathTracer 零反弹 NEE |
| --- | ---: | ---: | ---: | ---: |
| 店面外墙 | 0.82 | 1.64 | 1.65 | 1.62 |
| 阴影路面 | 1.25 | 1.60 | 1.60 | 1.58 |
| 拱门左侧石墙 | 1.41 | 1.97 | 1.95 | 1.88 |

Falcor 9.0 的 Basic 在做复用归一化时假定样本可见。Bistro 中带可见性校正的 RayTraced 与关闭时空复用的结果接近，确认默认复用在这些区域额外压低了能量。帧时表仍对应最初测试的默认选项。 [Falcor 9.0 RTXDI 选项](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/RTXDI/RTXDI.h)

DX12 原生 1920 × 1080 同帧对照接入 Falcor 的 NRD ReLAX。使用 RTXDI 已拆分的漫射、高光和自发光，接 G-buffer 的视深、世界法线与粗糙度、世界空间运动矢量，降噪后乘回反射率并加上自发光。预热 96 帧。相同曝光下，输出 RGB 全为 0 的比例从 44.3% 降至 12.1%，但没有加入间接光与首交后的反射和透射。此次对照用于辨别噪点，最终预览走完整的 Falcor PathTracer。

### Falcor 最终输出与计时

[Bistro 最终图](../../../tests/falcor/bistro.dx12.final.png)来自 Falcor 官方 PathTracerNRD 图，启用 RTXDI RayTraced、1 SPP、最多六次反弹和 NRD ReLAX。保留漫射／高光、镜面反射及透射三路降噪，以原生 1920 × 1080 合成并做色调映射。RTXDI 在 PathTracer 内负责首交直接光。最终图和早期直接光计时图是不同配置。

RTX 4090、DX12，固定相机与曝光。渲染 96 帧预热，用 Falcor 分析器的最后 60 帧统计。完整 GPU 图平均 **36.20 ms**，P95 **37.24 ms**，GPU 等效 **27.62 FPS**。其中首交 G-buffer 平均 1.11 ms，PathTracer 32.48 ms（包含 RTXDI 更新 2.77 ms），NRD 与两路运动矢量计算共 2.35 ms，合成 0.23 ms，色调映射 0.04 ms。从开始提交首帧到截屏调用返回约 30.69 秒，含预热与采集流程，场景导入在此之前。

## 依据及署名

- NVIDIA GameWorks，Falcor 9.0，2026。参考帧图的输出可达性、显式执行依赖和拓扑调度。Tileink 的 Rust 图和现有原生录制接口是独立实现。Falcor 自身在独立工作目录构建和运行。 [RenderGraphCompiler](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/RenderGraph/RenderGraphCompiler.cpp) · [RTXDI 示例](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/scripts/RTXDI.py) · [NRDPass](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/RenderPasses/NRDPass/NRDPass.cpp) · [PathTracer 示例](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/scripts/PathTracer.py)
- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn 与 Wojciech Jarosz，2020。用 ReSTIR 原论文核对时空复用和有偏估计的前提，再用 Falcor 默认模式、带可见性查询的复用与初始采样验证 Bistro 偏暗。 [Spatiotemporal Reservoir Resampling for Real-time Ray Tracing with Dynamic Direct Lighting](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)
- NVIDIA RTX 团队，NRD。用官方信号约定核对拆分光照、世界空间导向和合成。最终图调用 NVIDIA GameWorks 的 Falcor 9.0 官方渲染图，在独立实验脚本配置 RTXDI 与原生分辨率输出。 [NVIDIA NRD](https://github.com/NVIDIA-RTX/NRD) · [Falcor PathTracerNRD 示例](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/scripts/PathTracerNRD.py)
- Khronos glTF 工作组，glTF 2.0。按标准交换基本 PBR 材质、几何和解析灯。 [glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) · [KHR_lights_punctual](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_lights_punctual)
- Khronos glTF 工作组，[KHR_materials_pbrSpecularGlossiness](https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Archived/KHR_materials_pbrSpecularGlossiness/README.md)。查阅两种 PBR 流程的贴图通道和线性色彩转换。NVIDIA GameWorks，Falcor 9.0 的 [Assimp 导入器](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/plugins/importers/AssimpImporter/AssimpImporter.cpp)与 [StandardMaterial](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/Materials/StandardMaterial.slang)用于核对实际载入的纹理、因子和材质参数。
- Amazon Lumberyard，*Amazon Lumberyard Bistro*，2017，经 NVIDIA ORCA 发布。使用本地的 RTXPT Bistro 衍生场景。 [ORCA 署名与许可](https://developer.nvidia.com/orca/amazon-lumberyard-bistro) · [RTXPT-Assets 美术素材许可索引](https://github.com/NVIDIA-RTX/RTXPT-Assets/blob/main/ArtLicenses.txt)
