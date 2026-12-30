# H66 · Bistro 残余黄斑与全路径薄片暗框

## 薄片暗框

复用 `thin_sheet_mesh_light`。在 RTX 4090 的 Vulkan 上，用同一机位、原生 1920 × 1080、RAW、32 SPP、零反弹设置测试首个漫反射表面对面灯的直接连接。保留上一轮的 Cycles 8192 SPP 降噪参考。

全路径的 `ti_connect` 仅对 delta 或只能由显式连灯命中的光源启用带色薄片查询。网格面灯走普通遮挡查询，完整薄片在这里挡住了射线。于是面灯只能靠低概率的 BSDF 续射补回，实时快照出现沿薄片投影边界的暗框。诊断编译仅把网格灯和环境切到已有的逐薄片彩色可见性查询。在该零反弹对照中，地面选区对 Cycles 的平均绝对 RGB 误差从 24.902 降至 1.004。完整暗框在 RAW 输入中已经存在。

诊断只用于验证直接连灯路径。正式的多跳方案需要同步确定显式连灯与 BSDF 命中的权重，否则打开彩色可见性也会改变两种估计的重叠范围。本轮保留现有全路径逻辑和用于复现的 PNG。

## Bistro 黄斑

沿用 H65 修复后的渲染器和 Bistro Outside 机位。原生 1080p，Vulkan 硬件求交、REBLUR、DLAA、六个光学事件和四层透射。从同一帧把漫射直接光、直接高光、探针原始辐射、级联输出、反射、透射和合成前后的图像读回。第 27 张读回图的 `(1130, 964)` 为 RGB 235/198/66。该点的直接光和直接高光均为零，级联线性 RGB 为 0.607/0.257/0.0076。附近 `(1117, 966)` 的一个原始探针样本为 53.266/22.423/0.391，首段长约 14.81 m。合成前已有这块亮斑。

第二次诊断保存 48 帧的原始探针路径类型、首跳深度和光源键。多处黄斑附近的同色高能探针来自首交表面对光源 `154671` 的显式连灯。渲染器的光源表确认该键对应 HDR 环境，在次级光源总提议中的质量为 26.96%。再读回 18 帧并标记实际高光份额，按亮度排序的前 23 个暖色首交天空样本全部以 GGX 高光为主，全部来自环境重要性采样分支。最强原始探针线性 RGB 约为 160.61/64.09/0.0073，首段约 14.91 m。每像素的探针发射方向遇到高光响应与低日角天空集中方向的交集时，单个样本的影响被级联合并扩散到周围。该结论针对读回的黄斑，其他峰值还包括少量经镜面反射后直接看到天空的路径。

## 最小复现

在 `environment` 分类新增 `sky_bounce_behind_screen`，以八个三角形布置漫反射地面、粗糙金属小板、挡住地面直射的黑色屏和屏后的竞争面灯。低角度暖色 HDR 光斑照到小板，再被反射进阴影。测试沿用原生 1080p 固定机位、生产着色器和既有降噪设置。

Vulkan 上记录第 15 至 30 帧，帧号从零开始。对地面选区 `x=560..1239, y=325..649`，计算每个位置的显示红减蓝值相对其时间中位数的偏差，再在 9 × 9 窗口内取九点均值。正常管线的绝对偏差 P99.9 为 7.44 个色阶，峰值为 10.89。在只移除探针显式天空高光的诊断版，P99.9 为 0.89，峰值为 1.06。正常管线的峰值位于第 24 帧 `(1125,445)`，同位置的局部 RGB 相对时间中位数约增加 11.0/7.1/0.3 个色阶。

固定参考用 Blender 5.3.1、RTX 4090、OptiX、Cycles 8192 SPP 与 OIDN 一次生成。Cycles 在屏右侧保留真实的暖色反光，正常混合光追快照中的暖光更宽。阴影内左侧地面 `x=300..699, y=420..469` 的平均显示红减蓝为 DX12 16.79、Vulkan 17.12、Cycles −13.38。两个混合后端该帧全图平均绝对 RGB 差为 0.154 个色阶，DX12 实际加载 Agility 620。

再用 Vulkan 做独立对照，只旁路 [H27 的首交 GGX 角域正则化](hybrid-probe-lighting.md#glossy-probe-footprints)，保留天空光、材质分支、级联合并与相机设置。当前 32 个基级方向把平面小板的材质粗糙度从 0.13 等效抬到约 0.36。同一组 16 帧中，取每像素的时间中位数后，左侧地面的平均红减蓝从 16.35 降到 −11.69，接近 Cycles 的 −13.38。右侧真实反光变窄，也更集中。在右侧 `x=1250..1349, y=420..469` 的平均红减蓝从 37.54 升到 83.11，Cycles 为 69.09。地面选区的逐帧暖色波动 P99.9 从 7.44 升到 32.67。这验证了 H27 是这个小场景暖光铺宽的一个具体根因，同时解释了直接移除它会让局部斑点更重。

两种旁路均只用于诊断。当前已定位暖色瞬时峰值的输入与抹宽暖色能量的代码，尚未检出错误的概率密度或重复计能。正式快照保留生产逻辑。用 `TILEINK_QUALITY_GROUP=environment` 和 `TILEINK_QUALITY_CASES=sky_bounce_behind_screen` 可单独选择该用例。DX12 与 Vulkan 的混合模式、全路径 1 SPP、全路径 4 SPP 共六张快照均以单线程 release 测试生成并与固定参考目视核对。

## 资料与署名

- Matt Pharr、Wenzel Jakob 和 Greg Humphreys，2023，PBRT 第四版 [Thin Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF#ThinDielectricBSDF) 与 [A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)。薄片近似保持透射方向，显式连灯与 BSDF 的交集需要共同记账。
- Blender Foundation 与 Cycles 团队，[透明阴影积分器](https://github.com/blender/blender/blob/main/intern/cycles/kernel/integrator/shade_shadow.h)、[表面积分器](https://github.com/blender/blender/blob/main/intern/cycles/kernel/integrator/shade_surface.h)、[SVM 闭包](https://github.com/blender/blender/blob/main/intern/cycles/kernel/svm/closure.h) 以及 [Transparent BSDF PDF 变更](https://projects.staging.blender.org/blender/blender/commit/8d7ecd085631e1dc0e5e37c6de6c936f56d42e38)。用于核对直通传播、每交点的彩色可见性和离散透射的含义。诊断复用 Tileink 已有实现。
- Jack Tollenaar，[Split Radiance Cascades](https://www.jacktollenaar.top/articles/split-rc.html)。以实际探针输入和合并结果读回区分阶段。NVIDIA RTXDI 团队的 [FullSample 着色输出](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Samples/FullSample/Shaders/LightingPasses/ShadingHelpers.hlsli) 和 NVIDIA NRD 团队的 [4.18.0 信号约定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) 用作直接与镜面缓冲的对照。
- Eric Heitz、Stephen Hill、Morgan McGuire，2018，[Combining Analytic Direct Illumination and Stochastic Shadows](https://research.nvidia.com/publication/2018-05_combining-analytic-direct-illumination-and-stochastic-shadows) 和 Jeffrey Liu，2022，[Motivating Many Lights Sampling with a Light Tree](https://jebbly.github.io/blog/2022/motivating-light-trees/)。用于比较解析照明和选灯方差给诊断带来的不同特征。
- Benedikt Bitterli、Jan Novák、Wojciech Jarosz，2015，[Portal-Masked Environment Map Sampling](https://cs.dartmouth.edu/~wjarosz/publications/bitterli15portal.html)，与 PBRT 第四版 [Light Sampling](https://pbr-book.org/4ed/Light_Sources/Light_Sampling)。对照受遮挡的环境连灯和全局选灯方差。样本分类记录了实际可见的贡献、光源 ID 和高光份额，作为区分这些因素的依据。
- Philippe Weier、Marc Droske、Johannes Hanika、Andrea Weidlich、Jiří Vorba，2021，[Optimised Path Space Regularisation](https://onlinelibrary.wiley.com/doi/10.1111/cgf.14347) 讨论加宽粗糙度的偏差和方差权衡。Yusuke Tokuyoshi、Anton S. Kaplanyan，2021，[Stable Geometric Specular Antialiasing with Projected-Space NDF Filtering](https://jcgt.org/published/0010/02/02/) 提供投影法线分布过滤的背景。两项资料用于复查 H27 中 Tileink 独立实现的适用范围。
