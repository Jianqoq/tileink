# 混合光追直接光分流与降噪对照

## 实现

基线为 `89976440`。默认选择第一盏有输出的方向灯作为主灯。也可以指定一盏方向灯，在符合条件时自动选择内置日光的太阳盘。软阴影使用最近遮挡距离和光源角半径构造 SIGMA 半影输入。背光样本写零，无遮挡样本写开放标记，彩色或部分透光使用其实际透过率。硬阴影直接使用可见性。接触阴影只补同一盏主灯。

主灯之外的方向光、点光、聚光、网格发光及环境光统一生成 ReSTIR DI 提议。选灯与灯面参数分开生成。空间复用后在当前接收点计算选中样本的可见性，直接漫反射和高光各自保留。完全遮挡时可额外查询最近遮挡距离作为漫反射降噪引导。二次命中的选灯和级联照明沿用自己的分支。

本机 NRD 4.18.0 通过可选桥接库接入。RELAX 的直接漫反射输入是线性 RGB 与绝对命中距离。REBLUR 使用 YCoCg 与按视深归一化的距离。两者用同一漫反射信号和同一 G-buffer 指引。光学反射的 REBLUR 单独运行。直接高光、级联间接光和主光在各自阶段合成。默认请求主方向光 SIGMA 与其余直接漫反射 REBLUR。`Settings.diffuse = Denoiser::Nrd` 时可用 `diffuse_filter` 复现 RELAX 对照。ABI 6 支持直接漫反射 REBLUR，内置空间滤波提供兼容回退。

## 测试方法

- RTX 4090、原生 1920 × 1080、硬件求交、DLAA，使用共享测试入口的场景、相机、级联和光学配置。使用固定曝光和统一显示变换。
- 日光用例只切换主灯遮挡滤波。面灯、彩色点光和发光贴图用例只切换 ReSTIR 直接漫反射滤波。各局部组保持 4 个新提议、最多 4 个空间邻居与原有历史上限。关闭该路滤波的组仍使用相同 DLAA。
- 前 30 帧用于预热。第 31 至 55 帧取固定像素区域读回线性亮度，记录相邻帧 RMS。每组六帧抽样间隔核对滤波前纹理的 SHA-256。与已有 Cycles 8192 SPP 降噪图比对最后一帧的全图 RGB MAE，单位为 8 位显示码值。日光比较在左侧平坦地面取原始可见性均值为 5% 至 95% 的像素，排除球面与轮廓，再检查可见性。日光天空模型在两端独立，日光全图误差包含天空差异。
- 依用户要求本轮做画质检查。NRD 官方的耗时适用于特定 GPU、分辨率和信号组合。当前画质结果不包含 Tileink 帧时或显存实测。

## 画质结果

各后端、各场景的抽查帧在降噪前逐位一致。表中为全图 RGB MAE，单位为 8 位显示码值。宽面灯另统计绿墙半影的固定斑纹。全图误差也包含其他区域和级联照明。

| 光源场景 | 后端 | 关闭该路降噪 | 空间滤波 | RELAX | REBLUR |
| --- | --- | ---: | ---: | ---: | ---: |
| 宽面灯 bounce | DX12 | 6.021 | 5.269 | 5.406 | 5.505 |
| 宽面灯 bounce | Vulkan | 6.091 | 5.312 | 5.371 | 5.486 |
| 红蓝点灯 colored | DX12 | 5.327 | 3.320 | 3.277 | 3.746 |
| 红蓝点灯 colored | Vulkan | 5.322 | 3.322 | 3.277 | 3.737 |
| 发光贴图 textured_mesh_light | DX12 | 2.682 | 1.963 | 1.535 | 1.578 |
| 发光贴图 textured_mesh_light | Vulkan | 2.684 | 1.966 | 1.534 | 1.577 |

宽面灯的固定斑纹用绿墙真实几何半影的 10% 至 90% 区域，共 42,851 个像素。把 25 帧的线性亮度均值与 Cycles 比对，再在墙面内以半径 3 和 22 像素的盒滤波差取得空间带通残差。RELAX 换到 REBLUR 后，DX12 的带通 RMS 从 0.000830 降到 0.000441，Vulkan 从 0.000834 降到 0.000444。两端分别减少约 47% 和 47%。相邻帧亮度 RMS 从 0.000437 到 0.000420（DX12），从 0.000502 到 0.000368（Vulkan）。近接触线有轻微软化。点灯对照中 RELAX 更接近 Cycles。REBLUR 的墙面颗粒少于关闭该路降噪和空间滤波的对照。发光贴图两种 NRD 的帧差接近，墙面都比空间滤波平稳。

日光在相同的 ReSTIR、RELAX 天光与 DLAA 下，只切换主光阴影。两个后端在 1,535 个地面窄半影像素有相同的可见性结果。

| 主光滤波 | 平均可见性 | 相邻帧可见性 RMS |
| --- | ---: | ---: |
| 关闭 | 50.35% | 0.694 |
| 内置空间 | 50.18% | 0.137 |
| SIGMA | 8.39% | 0.068 |

Vulkan 追加同机位诊断只关闭 SIGMA 时间稳定阶段（`stabilization_frames = 0`）。平均可见性回到 50.04%，相邻帧 RMS 为 0.400。这个对照把半影压暗定位到时间稳定阶段，空间输入和灯光采样在抽查帧逐位一致。该诊断保留在实验产物中。可通过主方向光的独立设置选择 SIGMA、内置空间滤波或关闭滤波。

DX12 质量对照使用系统 D3D12 运行时 616，Vulkan 使用硬件光线查询，两端均从报告确认实际硬件求交、NRD 通道和原生 DLAA。对照页和原尺寸图在本地的 `artifact/visual-review/direct-filters/index.html`。方向灯的逐帧诊断保留在 `artifact/inspect-v1/artifact/direct-sigma-check`。另有修正前期编译检查和测试前提的失败日志，失败运行未计入画质表。

## 默认配置快照

采用 SIGMA 与 REBLUR 后，从四个原有用例更新 DX12 和 Vulkan 的 8 张混合光追 PNG。Cycles 参考图保持一次烘焙的版本。第 31 帧的全图显示码值 MAE 如下。

| 光源场景 | DX12 旧 → 新 | Vulkan 旧 → 新 |
| --- | ---: | ---: |
| 日光 | 1.534 → 1.533 | 1.537 → 1.530 |
| 宽面灯 | 5.326 → 5.495 | 5.393 → 5.576 |
| 红蓝点灯 | 0.566 → 3.920 | 0.566 → 3.913 |
| 发光贴图 | 1.506 → 1.445 | 1.499 → 1.444 |

红蓝点灯的硬阴影边缘变软。旧基线在灯数不超过候选预算时逐灯求交，该用例的两盏零半径灯都是确定性贡献。新分流让它们共享一个 ReSTIR 样本和直接漫反射滤波。在相同新输入下，RELAX 组的误差也高于旧基线。用户确认先使用当前分流，回归留在记录中。日光地面窄半影的 SIGMA 时间稳定偏暗已在上节单独记录。

DX12 和 Vulkan 各通过 5 项定向 release 检查，覆盖多灯积分、天空分量、透明阴影、镜面和漫反射编码。Vulkan 桥接库 ABI 5 通过默认 REBLUR 回退验证。两端正式快照检查、Rust 格式检查与 Clippy 已完成。正式 DX12 快照实际加载 D3D12 Agility 620。对照页旁的 `default-dx12.png` 和 `default-vulkan.png` 展示现有参考、起点与当前正式快照。

## 研究与致谢

- NVIDIA RTX 团队，NRD 4.18.0。核对 SIGMA 的半影标记、RELAX 和 REBLUR 的输入、两者各自的快速历史与示例耗时。沿用本机二进制运行时。Tileink 独立生成几何与辐射信号，复用项目既有的 REBLUR 编解码。 [集成说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [信号编码](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/NRD.hlsli) · [参数](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h) · [SIGMA 空间阶段](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/SIGMA_Blur.cs.hlsl) · [时间稳定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/SIGMA_TemporalStabilization.cs.hlsl) · [许可](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/LICENSE.txt)
- Benedikt Bitterli 等，2020，*Spatiotemporal Reservoir Resampling for Real-Time Ray Tracing with Dynamic Direct Lighting*。依据储备池候选、时空复用及对当前接收点的目标重估。结合 NVIDIA RTXDI 团队样例核对选灯与灯面采样和漫反射距离约定。复用本项目的储备池和静态光源分布，无 RTXDI 源文件进入 Tileink。 [原论文](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [初始采样](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/main/Include/Rtxdi/DI/InitialSampling.hlsli) · [FullSample 着色](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Samples/FullSample/Shaders/LightingPasses/ShadingHelpers.hlsli)
- Christoph Schied 等，2017，*Spatiotemporal Variance-Guided Filtering*。区别原论文的时间累积、方差引导与现有的一帧几何引导空间滤波。本轮空间对照复用后者。 [论文](https://research.nvidia.com/publication/2017-07_spatiotemporal-variance-guided-filtering-real-time-reconstruction-path-traced)

此前诊断过的独立单面灯 SIGMA 与半影提议留在 [H31](hybrid-panel-penumbra.md) 和 [H32](hybrid-panel-sigma.md)。以 [H33](../research-credits.md) 登记本轮。
