# H73 · 缩减次级命中的重复求值与介质状态

2026-12-30，基线 `fe4a9563b`。从 [Bistro 次级路径](bistro-hybrid-secondary-reuse.md) 与 [H72 整帧预算](bistro-hybrid-work-budget.md) 的既有分段结果选择探针、反射和透射共用的命中循环。先做正确性和图像验证，随后按用户要求在 Bistro 做整帧复测。

## 着色和光路

- 对同一个入射方向，同时求高光响应和反射方向 PDF。两者都需要半角向量、GGX 法线分布和视向的 Smith G1 项。光照项还按原来的乘法顺序算上灯光方向的 G1 项。MIS 沿用原来的方向 PDF 与分支概率。只有当前灯样本的方向可以复用。后续实际散射方向、介质总反射和光源的固体角分布各自求值。漫反射材料响应由当前命中传给连灯和镜面接收点重采样，同一个介质界面的无色 Fresnel 只求一次。
- 对无色散、无自定义点材质程序的混合探针与光学着色器，介质状态保存全部实例和当前折射率，支持八层嵌套。离开栈顶且仍处在嵌套介质时，凭下层实例找回其材质折射率。离开被覆盖的介质时，活动介质仍取原栈顶。Blender Glass BSDF 的局部界面比率独立于这个栈状态。每份介质状态少存七个浮点值，嵌套跨界时有材质读取。色散及程序材质继续携带各次入射取得的值。
- 空栈且没有闭合界面的推断出口时，段透射为一，省去 Beer 指数运算。相机或次级光线从实体内部出发的推断出口仍用该界面材质的介质参数。闭合介质吸收、体积散射顺序和光路预算保持原定义。

以上改动增加零条完整路径、额外可见性查询和阴影查询。运行时寄存器分配取决于目标和驱动，介质字段数的变化不能直接换算成寄存器占用或速度。

首轮 DXIL 编译拒绝对 `TiVolume` 结构体使用三元运算符。换成显式分支后重跑，首轮没有生成快照。

## 已排查的替代方向

[H61](bistro-hybrid-rebuild-performance.md) 已让 Bistro 的重复贴图走现有 CoreRepeat 图集目录。为通用材质增加贴图位掩码，覆盖不到这个场景中已经特化的次级命中。[H62](bistro-hybrid-secondary-cost.md) 的原生最近命中复核在歧义时须再遍历，实测没有明确收益。[H63](bistro-hybrid-30fps.md) 试过向量介质栈、空中和闭合介质分类以及同帧缓存，部分成本来自额外的列表和重放。本轮集中降低同一 GPU 调用中的活跃状态和重复求值。

## 正确性和画质

RTX 4090，驱动 621.47。DX12 实际加载 Agility SDK 620。DX12 和 Vulkan 各以单线程 release 快照循环生成 13 个 1920 × 1080 场景，采用硬件求交、DLAA、NRD 和六个光学事件上限。Cycles 对照沿用仓库的 8192 SPP 降噪参考。逐图查看了 HDR 聚光、路缘镜面反光、纹理网格灯、移动镜面、叶片裁切、移动展柜、毛玻璃和液态玻璃、嵌套水体、双壳、棱镜色散内反射和雾中软阴影。双端叶片各实际挂载 32 个微图三角形，叶片反射和雾中软阴影与各自仓库图逐像素相同。其余 22 张混合 PNG 已更新。

在水下视角和移动展柜上，以同配置从 `fe4a9563b` 重新生成对照，区分旧快照与当前改动。数值为显示 RGB 的平均绝对色阶差。两端与新对照的 P99 均为 1 色阶，局部最大差为 30–41 色阶。对照中未看到接缝错位或折射轮廓退步。

| 场景 | DX12 对照与候选 | Vulkan 对照与候选 | DX12 相对 Cycles 前 → 后 | Vulkan 相对 Cycles 前 → 后 |
| --- | ---: | ---: | ---: | ---: |
| `water_entry_submerged` | 0.04890 | 0.05280 | 1.92725 → 1.92162 | 1.91937 → 1.92940 |
| `vitrine_clear_motion` | 0.05159 | 0.05998 | 2.76691 → 2.78333 | 2.76495 → 2.77067 |

水下视角旧快照与现渲基线的平均差为 1.45 色阶，其主要差异早于本轮改动。上轮记录的展柜右侧地板亮度在新的 DX12 基线里已从 69.209 回到 60.735，候选为 61.731。同区 Vulkan 为 59.738 → 57.846。测试比较固定到达帧，未评估更长的时间序列。

体积光、折射覆盖、焦散和 Split RC 的四项定向着色器编译检查通过，涉及 DXIL、SPIR-V 和硬件、软件遍历变种。Rust 格式检查及两端 release Clippy 通过，Clippy 输出仍有现有警告。

## Bistro 整帧复测

同一台 RTX 4090 和同一套 Bistro Outside 场景、机位、曝光和灯光时刻。原生 1920 × 1080，DLAA，漫反射与镜面的 NRD REBLUR，硬件求交，7,386,522 个三角形和 191,446 个 OMM 三角形。四级 32 方向，六个光学事件和四层透射。每个后端依次跑基线、候选、候选、基线，每组 60 帧预热、120 帧计时。八组的输入 JSON 逐字节一致并核对实际渲染配置。DX12 实际加载 Agility 620，保留自动 DXC 选择。候选的缓存 DXIL 显示编译器为 DXC 1.8.2502.8，采用普通 RayGen。关闭逐派发计时，仅累加每帧渲染提交的 GPU 时间。末帧读回在计时之后。

| 后端 | GPU FPS 前 → 后 | 平均 GPU ms 前 → 后 | P95 ms 前 → 后 | 显存峰值 MiB 前 → 后 |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 15.564 → 16.119（+3.57%） | 64.252 → 62.040 | 73.817 → 68.730 | 5887.8 → 5875.5 |
| Vulkan | 17.377 → 17.785（+2.35%） | 57.547 → 56.226 | 63.164 → 62.027 | 6742.4 → 6700.4 |

每个版本在每端合并两组共 240 帧。GPU FPS 取平均 GPU 帧时的倒数，P95 取最近秩，显存取两组采样的最大本地占用。按两次相邻对照单独观察，DX12 为 15.167 → 15.874 和 15.981 → 16.371 FPS，Vulkan 为 17.336 → 17.800 和 17.419 → 17.771 FPS。整段混合光照提交 DX12 从 63.808 降到 61.603 ms，Vulkan 从 57.113 降到 55.794 ms。这个粒度只能将收益归到混合光照提交，无法分摊给三项改动。

每个版本的两张末帧与 Cycles 平均 RGB MAE 在 DX12 是 20.756 → 20.778，在 Vulkan 是 20.850 → 20.801。DX12 基线和候选的末帧均见局部偏亮。基线第一张在右侧路缘有偏绿亮块，候选两张分别在菜单和铺地出现不同位置的亮区。每版仅两张末帧，无法比较闪斑发生频率。完整表、整图和裁切对照留在本机 `artifact/bistro-regression/h73`，原始读数按 `h73-measure-*` 保存。

## 资料与署名

- Eric Heitz，2018（2019 修订），[Sampling the GGX Distribution of Visible Normals](https://jcgt.org/published/0007/04/01/)。用于核对可见 GGX 法线的法线分布、遮蔽和转换到反射立体角后的概率密度。保留 Tileink 的既有波瓣定义，独立复用共享因子。
- Matt Pharr、Wenzel Jakob、Greg Humphreys，PBRT 4e，2023，[Roughness Using Microfacet Theory](https://pbr-book.org/4ed/Reflection_Models/Roughness_Using_Microfacet_Theory)、[Rough Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Rough_Dielectric_BSDF)、[Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF)。用于核对法线分布、反射/透射分支和实际采样 PDF 的关系。[Media](https://pbr-book.org/4ed/Volume_Scattering/Media) 用于区分真空与有介质的段。[Path Tracer Implementation](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation) 用于对照次级着色和阴影查询可以分离的边界。本轮无需引入额外阴影队列。
- Juha Sjoholm，NVIDIA，2022，[Best Practices for Using NVIDIA RTX Ray Tracing (Updated)](https://developer.nvidia.com/blog/?p=50632)。Samuli Laine、Tero Karras、Timo Aila，2013，[Megakernels Considered Harmful](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)。用于评估活跃状态、遍历期间着色器工作的成本和额外队列的取舍。此处按 Tileink 的材料实例合同独立缩小状态。
- Microsoft DirectX 团队，[DXR Functional Spec](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery)。Khronos Vulkan 工作组，[Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)。用于复核可提交的候选、不透明标志和 OMM 的合同。几何和可见性验证沿用原查询。
- Microsoft Direct3D 团队，[Timing (Direct3D 12 Graphics)](https://learn.microsoft.com/en-us/windows/desktop/direct3d12/timing)。Khronos Vulkan 工作组，[vkCmdWriteTimestamp](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdWriteTimestamp.html) 和 [Timestamp queries](https://docs.vulkan.org/samples/latest/samples/api/timestamp_queries/README.html)。用于核对现有回放器采用 GPU 查询及队列周期换算的测量口径。
