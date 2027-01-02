# 混合光追的 NRD 与 DLSS Ray Reconstruction 离屏对照

基线 `78343a40e` 的当前工作树，包含未提交的渲染和用例变更。测试复用 [`near_mesh_light_occlusion`](lumenfold-hybrid-noise.md#网格灯固定机位离屏复现)，沿用同一张 8192 SPP Cycles 降噪参考。RTX 4090、驱动 621.47、Vulkan、1920×1080 原生固定机位。保持灯光、相机、采样档及几何。前一轮初始胜者遮挡和复用权重校正不参与这次实验。

原混合管线使用 NRD 和独立 DLAA。隔离原型关闭三路 NRD 及独立 DLAA，将场景线性 HDR、反照率、法线和粗糙度、反向硬件深度、去抖动运动打包为已有 NGX 桥的七个输入。只执行一次原生分辨率 RR，使用本机 `nvngx_dlssd.dll` 310.9.16.0，向 NGX 请求 F。实际验证 RR 会话创建成功和对应 GPU 阶段。原型为固定机位的漫射接收面保留普通运动，反射通道也填同一运动。此处没有重建动态虚像的运动，也没有接入玻璃后表面引导或独立发光合成。

每档正常预热后另采 48 张 PNG。红墙和木台的闪斑按 8×8 像素块计算相邻帧显示亮度差 P95。与 Cycles 的误差为 48 帧 RGB8 均值图的绝对误差。GPU 计时另跑，关闭画面读回，每档两轮各 90 帧，交换前后顺序。整帧是 GPU 提交区间之和，等效帧率由 `1000 / GPU ms` 换算。该小场景无主方向光，NRD 路径使用漫射及镜面 REBLUR，没有 SIGMA 派发。这组数字不包含游戏更新和呈现。

首轮原型传给 NGX 桥的相机抖动符号与全路径接口相反。检查两边投影和桥接参数后修正，随后重新执行画质和计时。错误符号的首轮留在本机 `runs` 目录，仅作失效记录。结果来源为 `validated` 目录。

## GPU 时间

表内均为 NRD + DLAA → RR。重建组计时包括额外引导打包和输出转换。NRD 栏只计本机 NRD 的 GPU 降噪派发，DLAA 的引导合成有一部分与画面合成同组。

| 间接光 | 整帧均值 ms | 整帧 P95 ms | GPU 等效 FPS | NRD 与 DLAA 重建组总均值 → RR 重建组 ms |
| --- | ---: | ---: | ---: | ---: |
| ReSTIR GI | 5.139 → 6.039 | 5.643 → 6.538 | 194.6 → 165.6 | 1.302 → 2.372 |
| Split RC | 5.437 → 5.501 | 5.943 → 5.992 | 183.9 → 181.8 | 1.350 → 2.322 |
| ORCA + SHaRC | 4.598 → 5.637 | 5.078 → 6.076 | 217.5 → 177.4 | 1.362 → 2.415 |
| NRC | 5.084 → 5.896 | 5.572 → 6.397 | 196.7 → 169.6 | 1.322 → 2.390 |

## 画质

表内均为 NRD + DLAA → RR。P95 和误差的单位为显示 RGB8 级。

| 间接光 | 红墙闪斑 P95 | 木台闪斑 P95 | 48 帧均值图对 Cycles 的全图 MAE |
| --- | ---: | ---: | ---: |
| ReSTIR GI | 0.115 → 0.269 | 0.256 → 0.515 | 1.519 → 2.161 |
| Split RC | 0.087 → 0.167 | 0.254 → 0.302 | 1.555 → 1.934 |
| ORCA + SHaRC | 0.087 → 0.228 | 0.253 → 0.331 | 1.501 → 1.903 |
| NRC | 0.088 → 0.255 | 0.257 → 0.306 | 1.500 → 1.920 |

检查同一固定机位的连续帧后，保留 NRD + DLAA 作为当前混合管线。修正抖动符号后，ReSTIR GI 的 RR 木台闪斑 P95 从 1.070 降至 0.515，NRD + DLAA 为 0.256。四种间接光配置下红墙和木台的波动均仍高于 NRD + DLAA。本实验没有分离残余斑块的成因。此前的直射分解显示，近场网格灯经过部分遮挡会产生空间上相关的采样误差。现有 REBLUR 接收分离的漫射和镜面信号及命中距离，RR 原型接收合成后的 HDR 与几何引导。是否能通过扰动蓄水池的复用模式缩小差距，需要保持引导不变另做对照。 [此前直射诊断](lumenfold-hybrid-noise.md#网格灯固定机位离屏复现) · [NVIDIA 白皮书第 10 节](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md#10-denoising-and-ray-reconstruction)

本地实验目录 `artifact/hybrid-ray-reconstruction` 保存隔离原型、`compare.html` 连续帧对照、`results.json` 汇总数据和 `validated` 运行日志。结论适用于 Vulkan 下的固定机位小场景。动态反射、玻璃、DX12 和游戏内帧率尚未验证。

## ReSTIR DI 时空复用扰动

为检验 RR 的残余闪斑是否对复用模式敏感，在同一隔离原型和固定机位重跑 NRD + DLAA、RR 原版和 RR 扰动版。场景仍用常量天空和 ReSTIR GI，保持初始 4 个候选、8 帧历史上限、4 个空间候选、12 像素半径、着色与可见性预算。48 帧画质和两轮各 90 帧的计时使用前述方法，三个版本在第二轮反序运行。复用同一张 Cycles 参考图。

- 时间复用。以帧种子扰动 2×2 交换和像素块起始位置，优先尝试重投影像素附近最多相差 1 像素的历史接收面。仍按原来的物体、材质行、法线、粗糙度和深度检查。越界或接收面不兼容时回退到原重投影像素。每个像素最多合入一个历史储样。
- 空间复用。原版在常量天空路径上已经按像素、按帧旋转整个采样盘。候选版保持径向分层，在旋转之外为每个邻居增加独立的逐帧角度扰动。保留现有目标函数与最终可见性测试。

| 版本 | 红墙亮度变动 P95 / RMS | 木台亮度变动 P95 / RMS | 全图对 Cycles MAE | GPU 均值 ms | GPU P95 ms | GPU 等效 FPS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| NRD + DLAA | 0.115 / 0.508 | 0.256 / 0.982 | 1.519 | 5.110 | 5.592 | 195.71 |
| RR 原版 | 0.269 / 0.997 | 0.515 / 1.665 | 2.161 | 5.940 | 6.482 | 168.34 |
| RR 扰动版 | 0.265 / 1.019 | 0.412 / 1.394 | 2.143 | 5.984 | 6.553 | 167.12 |

NRD + DLAA 和 RR 原版各 48 张 PNG 与上次采集逐字节匹配。RMS 以每个块相对其时间均值的偏差计算。扰动后木台帧间 P95 降低 19.9%，RMS 降低 16.3%，红墙 P95 降低 1.3%，RMS 升高 2.2%。显示均值红墙 62.729 → 62.791，木台 82.233 → 82.358。画面中两处仍有可见块斑。时间与空间扰动一起启用，不能用结果判断是哪一项改善了木台。

两轮 RR 原版与扰动版的整帧均值分别为 5.957 → 6.044 ms 和 5.924 → 5.923 ms。平均多 0.043 ms，量级很小，第二轮持平。试验留在隔离原型，当前混合管线继续使用 NRD + DLAA。固定机位单场景不覆盖运动和透射。`artifact/hybrid-ray-reconstruction/compare-di-reuse.html` 提供三路逐帧对照，`di-reuse` 保存 PNG、计时记录及 `results.json`。

参考 NVIDIA RTX 团队 2026 年《Real-Time Path Tracing in Games》第 10 节，目的是减少单个误差在时间和空间上的重复。对照 NVIDIA RTXDI Library `b67f61c` 的时间复用和储样寻址，以帧相位置换历史像素。空间复用示例用于核对邻域序列可与储样选择随机数分开。Tileink 的 2×2 交换和逐邻居角度扰动在隔离原型独立实现，保持 Tileink 的几何检查与估计器。 [白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md#10-denoising-and-ray-reconstruction) · [RTXDI 时间复用](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/b67f61c/Include/Rtxdi/DI/TemporalResampling.hlsli) · [RTXDI 储样寻址](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/b67f61c/Include/Rtxdi/Utils/ReservoirAddressing.hlsli) · [RTXDI 空间复用](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/main/Include/Rtxdi/DI/SpatialResampling.hlsli)

## RR 镜面引导接入修正

独立验证镜面引导，回到原版 DI 复用，保留原生 1080p、ReSTIR GI、RR F 和单次重建。同一桥接构建对照旧引导与修正后的引导。修正后镜面反照率复用 Tileink 全路径的 Smith GGX 方向反射积分，输入材质 F0、粗糙度和视角。镜面几何通道由原始反射记录的首段世界距离填充，送入 NGX `pInSpecularHitDistance`，沿用现有相机矩阵。镜面距离模式不绑定反射运动通道，沿用原先纠正的抖动符号。跳过的射线填零，环境未命中沿用 Tileink 的 65504 距离上限。没有为引导追加射线或独立时域历史。

本轮用于验证接入的场景为 `near_mesh_light_occlusion`、`mirror_object_mid` 和 `pan`。官方支持的距离方案可让 SDK 推断基于相机的反射运动，动态镜中物体的独立运动和折射接收面换位仍须单独处理。改动在 `artifact/hybrid-ray-reconstruction/tileink` 隔离构建，桥接 DLL 只在 `artifact/hybrid-ray-reconstruction/rr-bridge` 本地生成。

首次预检只指定 RR 桥接库时发现，实验入口仍由独立 DLAA 的可用性判断决定分辨率，会在选择 RR 前退到 TSR。修正后原生 RR 直接选择输出分辨率并由 RR 会话确认可用性。对照也走同一修正入口，使用旧引导格式。

Vulkan / RTX 4090。灯场景各取 48 张连续图，GPU 计时各两轮 90 帧，第二轮反序。新旧方案皆由同一 NGX 310.9.16.0 模型单次重建。

| 指标 | 旧 RR 引导 | 修正 RR 引导 |
| --- | ---: | ---: |
| 红墙帧间亮度波动 P95 | 0.269 | 0.274 |
| 木台帧间亮度波动 P95 | 0.515 | 0.480 |
| 灯场景均值图对 Cycles 的 MAE | 2.161 | 2.161 |
| 整帧 GPU 平均 / P95 ms | 6.035 / 6.521 | 6.043 / 6.605 |
| GPU 等效 FPS | 165.71 | 165.49 |
| 镜中球移动截帧对 Cycles 的 MAE | 1.856 | 1.859 |
| 相机横移截帧对 Cycles 的 MAE | 0.142 | 0.136 |

旧引导的 48 张灯图和前轮原版 RR 逐字节匹配。木台指标下降约 7%，红墙略升，灯旁残余斑块仍明显。两种引导一同修正，数值不能区分各自的贡献。相机横移与镜中球移动截帧视觉差异都很小。仍保留隔离实现，避免把灯旁直射斑和 RR 引导接入当作同一问题。逐帧对照在 `artifact/hybrid-ray-reconstruction/compare-rr-guides.html`，`rr-guides` 目录保存截帧、日志和 `results.json`。

共用计算提取后，Vulkan 全路径 `pan` 的 `path-1` 和 `path-4` 输出均与仓库中的对应 PNG 逐字节一致。此次仅测试 Vulkan。预检中有一次新版格式与渲染图描述符不一致，已将两种模式拆为独立的 RG16F 运动与 R32F 距离绑定后重跑。

参考 NVIDIA Streamline 团队的《Programming Guide for DLSS Ray Reconstruction》§4.1.8–9、§4.2.1 与《DLSS-RR Validation Checklist》明确反射几何输入、格式和互斥绑定，透明分层边界参考 NVIDIA RTX 团队 2026 实时路径追踪白皮书。方向反射积分复用 Tileink 已有实现，其拟合源自 Antti Hirvonen、Atte Seppälä、Maksim Aizenshtein、Niklas Smal 2019 年《Accurate Real-Time Specular Reflections with Radiance Caching》第 32 章。 [Streamline 指南](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS_RR.md) · [验证清单](https://github.com/NVIDIA-RTX/Streamline/blob/main/plugins/streamline-agent-skills/skills/integrate-dlss-rr/references/validation-checklist.md) · [NVIDIA 白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md#10-denoising-and-ray-reconstruction) · [Ray Tracing Gems 第 32 章](https://doi.org/10.1007/978-1-4842-4427-2_32)

## 相容邻居和灯面储样变异

基线 `46f3ab577` 的已修正 RR 离屏原型。Vulkan、RTX 4090、驱动 621.47、原生 1920×1080、RR F、ReSTIR DI + ReSTIR GI。`near_mesh_light_occlusion` 使用原来固定的相机、几何、常量天空和灯。维持 DI 的四个初始样本、历史上限八倍、四个空间复用槽和 12 像素半径。上一轮历史置换与邻居角度扰动关闭。两种方案先后测量，各自和同一 RR 基线配对。

- 相容邻居保留 12 像素半径和四个供样槽。将 32 点准随机圆盘逐帧转动，从有效主接收面中按 `max(0,n·n′)^8 × exp(−|x−x′|/s)` 加权选取四个不同位置，`s = distanceToCamera × sqrt(0.05 / π)`。用指数竞赛选择，不根据灯样本的值筛选。既有材质检查和最终储样计算继续执行。对照作者方案，Tileink 在同一阶段收集候选，固定 32 次检查并选无放回子集，未采用提前退出。
- 灯面储样变异每像素每帧最多提议一次。对初始和时间复用后胜出的网格灯三角形，在同一灯面正则 UV 域用对称、循环边界的位移提议。位移尺度对数均匀取 0.001–0.1。用当前接收面的无遮挡目标值比接受，并按旧、新目标的比值转换储样权重。该版改的是灯面参数，保持灯 ID，沿用 Tileink 的面积测度及最终连接。两种方案都没有新增专门的候选遮挡查询。

每组从同一预热长度取 48 张连续 PNG，按固定裁区的 8×8 块计算相邻帧显示亮度变化 P95。近灯漫射直射的线性均值另读回 768 帧，在原裁区每隔八像素取样，复用[既有独立面积积分](restir-di-visibility.md#画质与能量)的原灯面 12 个三角形、32 帧各 8 样本。近似区间用六个 128 帧分块和面积参考的四个分块估计。阴影计数为三个全屏帧的 ReSTIR DI 最终可见性查询。性能关闭插桩和读回，每项以基线、候选、候选、基线的顺序各测两次 90 帧 GPU 提交总时间。

诊断插桩改变了成片。基线带插桩时的木台 P95 是 0.420，上一轮 0.480。本轮另做不带直射诊断面的 48 帧出图，基线与上轮修正 RR 的 48 张 PNG 逐字节相同。画质表采用独立出图，长测直射和阴影计数仍用两组同样的诊断着色器。

| 模式 | 红墙显示波动 P95 / RMS | 木台显示波动 P95 / RMS | 近灯直射均值相对面积参考，红墙 / 木台 | 平均 DI 遮挡查询 / 帧 |
| --- | ---: | ---: | ---: | ---: |
| 当前 RR | 0.274 / 0.993 | 0.480 / 1.570 | +0.15% / −0.49% | 1,738,010 |
| 相容邻居 + RR | 0.299 / 1.024 | 0.556 / 1.940 | +0.42% / +0.63% | 1,738,013 |
| 单次灯面变异 + RR | 0.276 / 1.065 | 0.373 / 1.268 | +0.14% / −0.79% | 1,738,010 |

原灯面参考均值为红墙 0.371202、木台 0.532459。相容邻居的近似 95% 区间为红墙 [−1.40%, +2.24%]、木台 [−7.58%, +8.84%]。单次变异为红墙 [−4.10%, +4.39%]、木台 [−6.94%, +5.37%]。都未检出偏差，木台仍无法排除几个百分点的变化。两个方案都没有候选专用遮挡查询。相容邻居的三个采样帧总共多 9 次最终连接，单次变异三帧逐帧都与基线计数相同。

| 配对 | GPU 平均 ms | GPU P95 ms | GPU 等效 FPS |
| --- | ---: | ---: | ---: |
| 当前 RR → 相容邻居 | 6.291 → 7.299 | 6.668 → 7.663 | 158.95 → 137.00 |
| 当前 RR → 单次灯面变异 | 6.052 → 6.167 | 6.567 → 6.605 | 165.23 → 162.16 |

相容邻居增加约 1.01 ms，红墙与木台波动 P95 分别升 9% 和 16%。插桩的近灯直射滞后一帧块协方差在红墙升约 14%、木台升约 39%。此实现保留作负结果。单次灯面变异的木台波动 P95 降约 22%，红墙 P95 近似持平，红墙的时间 RMS 升约 7%。原始近灯块 RMS 与基线接近，成片波动改善没有对应大幅降低的原始直射方差。变异的 GPU 平均差 +0.115 ms，第一对 +0.237 ms、第二对 −0.008 ms，短测难将小差值精确归于接入成本。按用户复核结论，单次变异已否决，仅保留实验记录。两个方案都还能看见块斑，生产默认继续沿用既有路径。

本地 `artifact/hybrid-ray-reconstruction` 的 `compare-di-research.html` 包含 48 帧同步对比。`di-research` 保存原始画面、读回、日志和两个配对结果 JSON；`install-di-research.py`、`run-di-research.ps1`、`measure-di-research.py` 记录独立适配和采集。只有所影响的 `near_mesh_light_occlusion` 以 Vulkan release 重跑，未一般化到运动、玻璃或其他场景。

Orion Junkins、Markus Kettunen、Daqi Lin、Ravi Ramamoorthi、Chris Wyman（HPG 2026）的《Compatibility-Guided Neighbor Selection for ReSTIR》与 NVIDIA RTXDI PT 文档用于核对几何评分、参数和选择顺序。Rohan Sawhney、Daqi Lin、Markus Kettunen、Benedikt Bitterli、Ravi Ramamoorthi、Chris Wyman、Matt Pharr（TOG 2024）的《Decorrelating ReSTIR Samplers via MCMC Mutations》§3–4 用于核对变异时点、Metropolis–Hastings 接受及权重转换。两项均独立适配现有 Tileink 储样，没有移植论文仓库代码。 [相容邻居论文与作者](https://orion-junkins.github.io/CGNS/) · [RTXDI PT 说明](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirPT.md) · [储样变异论文](https://research.nvidia.com/labs/prl/publication/sawhney2024decorrelating/)

## 离屏原型归档

[源代码补丁](hybrid-ray-reconstruction.patch)保存测过的混合 RR、旧引导对照、命中距离桥接、DI 复用扰动及受控采集入口。在含本报告的干净检出中执行 `git apply --check docs/native/experiments/hybrid-ray-reconstruction.patch` 后，可在独立副本应用补丁。用本机可选的 DLSS SDK 按 `build/rr/CMakeLists.txt` 构建 RR 桥接库，将 `TILEINK_DLSS_RR` 指到该库的绝对路径，`TILEINK_RTXDI_INCLUDE` 指到独立安装的 RTXDI 头文件目录。SDK 和逐帧采集产物留在本地。

```powershell
$env:TILEINK_HYBRID_RR='1'
$env:TILEINK_QUALITY_GROUP='indirect'
$env:TILEINK_QUALITY_CASES='near_mesh_light_occlusion'
$env:TILEINK_QUALITY_GI='restir-gi'
$env:TILEINK_QUALITY_STILL_FRAMES='48'
cargo test --release --no-default-features --features vulkan,quality-hybrid --test transport_quality render_snapshots -- --test-threads=1 --nocapture
```

`TILEINK_RR_LEGACY_GUIDES=1` 复现旧引导。`TILEINK_DI_REUSE_TRIAL=both` 启用联合试验。`TILEINK_HYBRID_RR_TIMING=1` 选择无画面读回的计时并输出逐帧 GPU 数据。NRD + DLAA 对照清除 `TILEINK_HYBRID_RR`，另需本地 NRD 与 DLAA 桥接库。

RenderGraph 使用现有的 `Reconstruction` 节点，位于 `Compose` 之后。节点内先打包引导，再调用一次 NGX RR，写出 `ReconstructedHdr`。原始反射记录由当前帧执行器传给节点作距离引导；图当前显式声明的是主接收面、G-buffer、上一帧和合成 HDR 输入。两路 REBLUR 和独立 DLAA 在 RR 的离屏测试设置中关闭。

灯旁斑块的已测方案与候选研究见[网格灯闪斑研究](restir-di-visibility.md#网格灯闪斑研究)。

## 研究和署名

- NVIDIA Streamline 团队，《Programming Guide for DLSS Ray Reconstruction》（主线查阅于 2026-12）。用于核对原始 HDR、去抖动运动、深度、法线、粗糙度、漫射和镜面反照率，以及反射运动与命中距离两种引导输入。隔离原型独立实现混合引导打包，沿用 Tileink 已有 NGX 桥的反向硬件深度配置。 [Streamline RR 指南](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS_RR.md)
- NVIDIA 技术博客，《How to Integrate NVIDIA DLSS 4 into Your Game with NVIDIA Streamline》（2025）。用于核对 RR 模式完全关闭其他降噪器、正确提供 jitter 与相机重置、独立验收画质和性能。 [集成检查表](https://developer.nvidia.com/blog/how-to-integrate-nvidia-dlss-4-into-your-game-with-nvidia-streamline)
- NVIDIA RTX 团队，《RTX Path Tracing》以及《Real-Time Path Tracing in Games》（2026）。用于核对统一重建所需的引导与 ReSTIR 时空误差相关性，及玻璃、折射和透明特效的接入边界。原型复用 Tileink 自身的桥接和纹理格式，不移植第三方着色器。 [RTXPT](https://github.com/NVIDIA-RTX/RTXPT) · [NVIDIA 白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md)
