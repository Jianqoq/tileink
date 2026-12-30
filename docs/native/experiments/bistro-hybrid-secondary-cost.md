# Bistro 次级着色的重复工作

2026-12-30。基线是 `fdee379c6` 加上[恢复材质、裁切和顶点特化的工作区版本](bistro-hybrid-rebuild-performance.md)。上一轮的派发计时显示，级联网格耗时约 1.4 ms，而探针的场景求交、反射和透射续追占 GPU 帧时的大部分。本轮检验这些阶段中的冗余工作。之前的 [Bistro 光学验证与性能记录](bistro-hybrid-transport.md) 在较早的探针着色器中测过复用命中三角形。重建后探针和光学续追共用 `follow_h`，需要在当前实现下重新验证。

## 改动

- 硬件或软件求交保留命中实例、三角形、重心坐标和距离。次级材质读取当前姿态的三个顶点时，同时由原几何例程重建射线锚点和几何法线。这省去一次重复读取。已经定位的屏幕命中，以及先读几何再决定是否着色的查询，沿用原有做法。
- 先算次级命中在选中灯方向上的未遮挡贡献。如果三个通道都恰为零，并且没有重投影有效性或镜面接收点距离要记录，跳过这次可见性查询。分数覆盖、玻璃透射、背面照明和 MIS 仍按原路径求值。
- 反射入口可以后续遇到闭合玻璃并正常传播。仅移除从相机透射入口发起的多分层采样状态，包括入口发光分解和分层漫射状态。统一入口和透射入口保留这些分层。光学事件、透射层数、方向数、灯候选数和降噪配置相同。

## 测量条件

Windows、RTX 4090、NVIDIA 621.47。与上轮相同 Bistro Outside 回放，1920 × 1080、固定曝光和相机、7,386,522 个三角形、191,446 个 OMM 三角形、硬件求交、四级级联、32 个初始方向、间距 0.03125、两路 REBLUR 和 DLAA。光学上限六次，透射四层。DX12 加载 Agility 620，非 SER 的混合入口使用 DXC 1.8.2502。测试过程没有额外的完整路径、阴影或可见性查询，零贡献短路只可能减少实际可见性查询，本轮没有单独计数。

## 方案快筛

DX12 短回放各预热 8 帧、计时 5 帧，开启阶段时间戳。由于短测的相邻基线也有波动，这组用于选取候选和定位派发变化。以无额外标记的长回放作为最终帧时依据。

| 候选 | 总 GPU ms | 探针 ms | 反射 ms | 透射 ms |
| --- | ---: | ---: | ---: | ---: |
| 当前基线 | 105.225 | 42.661 | 40.674 | 9.484 |
| 最近命中后复核离开面，失败时重跑原查询 | 105.712 | 42.047 | 41.660 | 9.943 |
| 推迟次级命中定位并复用顶点 | 97.841 | 37.546 | 39.796 | 8.731 |
| 零贡献短路 | 86.897 | 33.864 | 33.586 | 7.765 |
| 收窄反射入口的分层状态 | 92.894 | 35.605 | 36.252 | 9.009 |

最近命中后重跑的尝试保留原有自交检查与透射精度。额外启动遍历没有带来可确认的收益，撤回。仅修改反射入口的单项变体也伴有未修改的探针时间下降，因此不能把短测帧时差全算作单项效果。

## 双后端回放与回归

每组预热 60 帧，再计时 120 帧。DX12 先跑基线再跑候选。Vulkan 反向运行，两组采集都关闭逐派发时间戳。只计 GPU 渲染，最终读回单独执行。

| 后端 | GPU FPS 前 → 后 | GPU P95 前 → 后 | 本地显存峰值前 → 后 | 相对 Cycles 的静态 RGB MAE 前 → 后 |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 10.25 → 10.86 | 109.16 → 101.81 ms | 5.73 → 5.71 GiB | 21.35 → 21.67 |
| Vulkan | 10.81 → 11.95 | 104.19 → 94.07 ms | 6.63 → 6.62 GiB | 21.68 → 21.43 |

结果取 GPU 时间戳的平均帧时倒数与最近秩 P95，峰值使用各后端本地显存计数。Cycles 图来自与上一轮相同的原机位线性参考，经同一固定曝光和 Hable 变换。RGB MAE 在 0–255 范围。此处图片是静态末帧，未定量覆盖动态闪烁。

同代码、同设置的基线复跑之间，末帧互比 RGB MAE 在 DX12 为 4.49，在 Vulkan 为 4.19。候选与各自基线互比为 4.41、4.24。逐像素变化与基线复跑的变动接近。镜牌区域相对 Cycles 的误差在 DX12 为 43.80 → 43.79，在 Vulkan 为 43.53 → 42.95。DX12 墙面菜单和门板相对 Cycles 的静态误差略升，噪点及缺光仍可见。

## 阶段复测

每次预热 30 帧、计时 12 帧，启动逐派发 GPU 时间戳。DX12 的次序为候选、基线，Vulkan 为基线、候选。各阶段与上面的无额外标记回放分别计量。

| 阶段 | DX12 ms 前 → 后 | Vulkan ms 前 → 后 |
| --- | ---: | ---: |
| 级联网格与写回 | 1.370 → 1.358 | 1.424 → 1.265 |
| 探针求交与次级着色 | 39.823 → 34.487 | 34.122 → 29.452 |
| 反射 | 40.540 → 36.672 | 35.715 → 33.474 |
| 透射续追 | 9.486 → 8.192 | 8.675 → 8.293 |
| 整帧 | 102.166 → 91.318 | 90.233 → 82.850 |

## 定向验证

双后端各跑完六个原生 1080p 小场景。叶片反射在两个后端都挂载 32 个微图三角形，同时保存 Alpha 裁切替代结果。运动场景核对的是连续移动后的到达帧。下表比较工作区原有 PNG、候选 PNG 和固定 Cycles 8192 SPP 参考。在此之前的 DX12 叶片 PNG 使用系统运行时，此次快照使用 Agility 620，不能把微图模式变化计作着色优化。

| 场景 | DX12 相对 Cycles MAE 前 → 后 | Vulkan 相对 Cycles MAE 前 → 后 |
| --- | ---: | ---: |
| `furnace_mesh` | 0.5971 → 0.6243 | 0.5971 → 0.6243 |
| `liquid_glass_emitter` | 0.2204 → 0.2204 | 0.2204 → 0.2204 |
| `mirror_rail_disocclusion` | 1.4222 → 1.4006 | 1.4223 → 1.4015 |
| `omm_leaf_reflection` | 1.4098 → 1.4098 | 1.4098 → 1.4098 |
| `textured_mesh_light` | 1.3830 → 1.3906 | 1.3771 → 1.3790 |
| `vitrine_clear_motion` | 2.7635 → 2.7601 | 2.7772 → 2.7630 |

探针特化、折射覆盖、焦散着色器的三项定向编译检查通过。两后端 release Clippy 都以现有警告完成，Rust 格式与工作区 diff 检查通过。

## 研究与署名

- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，PBRT 4e，[A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) 和 [Path Tracer Implementation](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation)。用于确认在发阴影射线前判断 BSDF 和光源贡献的条件。Tileink 独立实现，额外检查重投影所需的副作用。
- Samuli Laine、Tero Karras、Timo Aila，2013，[Megakernels Considered Harmful: Wavefront Path Tracing on GPUs](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)。NVIDIA，Juha Sjoholm 等，[Best Practices for Using NVIDIA RTX Ray Tracing](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/)。PBRT 4e，[Mapping Path Tracing to the GPU](https://www.pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Mapping_Path_Tracing_to_the_GPU)。用于判断融合重复顶点读取、隔离无用的光学状态和引入队列三者的权衡。本轮没有加入新队列，直接复用 Tileink 的原有几何解析函数。
- Microsoft DirectX 团队，[DXR Functional Spec](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery)。Khronos Vulkan 工作组，[Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)。Dirk Gerrit van Antwerpen，2023，[Solving Self-Intersection Artifacts in DirectX Raytracing](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/)。用于核对被接受的命中如何缩短遍历，以及射线起点与离开面精度的关系。最近命中复核变体和法线偏移均未采用。未引入第三方代码。
