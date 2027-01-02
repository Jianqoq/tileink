# Falcor 9.0 渲染预览

**最终图**　[DX12 · Falcor RTXDI + PathTracer + NRD](bistro.dx12.final.png)。原生 1920 × 1080、1 SPP、最多六次反弹。RTXDI 对首交直接光启用带可见性查询的 RayTraced 校正，Falcor 的官方图合成间接光、反射与透射，并调用 NRD ReLAX。RTX 4090 实测完整 GPU 帧时平均 36.20 ms、P95 37.24 ms。

以下是同机位的诊断图。两张 RTXDI 原始输出只含直接光与自发光。Vulkan 路径追踪预览使用 Falcor 的 PathTracer 与 AccumulatePass。3D 快照测试读取各场景的固定 Cycles 参考图。 [性能与转换记录](../../docs/native/experiments/hybrid-render-graph.md) · [Falcor 9.0](https://github.com/NVIDIAGameWorks/Falcor/releases/tag/9.0)

| 后端 | Falcor 输出 |
| --- | --- |
| DX12 | [RTXDI 直接光原始输出](bistro.dx12.rtxdi.png) |
| Vulkan | [RTXDI 直接光原始输出](bistro.vulkan.rtxdi.png) · [路径追踪预览](bistro.vulkan.path.png) |

场景取自 NVIDIA RTXPT 的 Bistro 衍生场景，基于 Amazon Lumberyard（2017）通过 ORCA 发布的 *Amazon Lumberyard Bistro*。这次为 Falcor 重新导出了 glTF 基本材质和解析灯。 [ORCA 署名与许可](https://developer.nvidia.com/orca/amazon-lumberyard-bistro) · [RTXPT-Assets 美术素材许可索引](https://github.com/NVIDIA-RTX/RTXPT-Assets/blob/main/ArtLicenses.txt)

## 灯桥镇 DX12 混合光追

连续玻璃与染色对齐后，以固定曝光和同一 ACES 曲线输出原生 1080p 图像。 [有玻璃](lumenfold.glass.dx12.hybrid.png) · [空窗](lumenfold.open.dx12.hybrid.png)

[lumenfold_glass.py](lumenfold_glass.py) 接收原始 Lumenfold 捕获目录和 Falcor glTF 目录，按 `import.json` 中的材质行和顶点染色生成透射图集。`python tests/falcor/lumenfold_glass.py <capture> <gltf>` 给该导出生成 `lumenfold-glass-*.png`。加载时连续窗格保留前后两个界面，底色 alpha 用于透射染色。植被等裁剪材质仍读取原来的遮罩阈值。 [首交验证与实测](../../docs/native/experiments/rough-glass-path-profile.md#灯桥镇玻璃差异的首交验证)

[lumenfold_hybrid_dx12.py](lumenfold_hybrid_dx12.py) 供本地 Falcor 9.0 混合光追原型在 Mogwai 中以 `--headless --device-type d3d12` 运行。`TILEINK_FALCOR_TOOLS` 指向本目录，`TILEINK_TOWN_GLTF` 指向已生成透射图集的场景目录，`TILEINK_TOWN_OUT` 指向输出目录。它使用本地 `TileinkTownHybrid` 版 RTXDI pass 加载透射、反射与间接光着色，写出线性 EXR、固定曝光 PNG 及 GPU 计时报告。窗格依赖 Falcor 本地材质着色器中的低粗糙度波瓣对齐。原始粒子、体积效果及 Lumenfold 的自定义天空着色仍由各自的渲染器处理。 [Falcor 9.0](https://github.com/NVIDIAGameWorks/Falcor/releases/tag/9.0)
