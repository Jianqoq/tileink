# Falcor 9.0 渲染预览

**最终图**　[DX12 · Falcor RTXDI + PathTracer + NRD](bistro.dx12.final.png)。原生 1920 × 1080、1 SPP、最多六次反弹。RTXDI 对首交直接光启用带可见性查询的 RayTraced 校正，Falcor 的官方图合成间接光、反射与透射，并调用 NRD ReLAX。RTX 4090 实测完整 GPU 帧时平均 36.20 ms、P95 37.24 ms。

以下是同机位的诊断图。两张 RTXDI 原始输出只含直接光与自发光。Vulkan 路径追踪预览使用 Falcor 的 PathTracer 与 AccumulatePass。3D 快照测试读取各场景的固定 Cycles 参考图。 [性能与转换记录](../../docs/native/experiments/hybrid-render-graph.md) · [Falcor 9.0](https://github.com/NVIDIAGameWorks/Falcor/releases/tag/9.0)

| 后端 | Falcor 输出 |
| --- | --- |
| DX12 | [RTXDI 直接光原始输出](bistro.dx12.rtxdi.png) |
| Vulkan | [RTXDI 直接光原始输出](bistro.vulkan.rtxdi.png) · [路径追踪预览](bistro.vulkan.path.png) |

场景取自 NVIDIA RTXPT 的 Bistro 衍生场景，基于 Amazon Lumberyard（2017）通过 ORCA 发布的 *Amazon Lumberyard Bistro*。这次为 Falcor 重新导出了 glTF 基本材质和解析灯。 [ORCA 署名与许可](https://developer.nvidia.com/orca/amazon-lumberyard-bistro) · [RTXPT-Assets 美术素材许可索引](https://github.com/NVIDIA-RTX/RTXPT-Assets/blob/main/ArtLicenses.txt)
