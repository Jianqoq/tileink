# 清玻璃的接收面重建

[后续修复](hybrid-vitrine-edges.md)把次级返回中被遗漏的随机光照接入同一次 REBLUR。本页保留初版与其对照数据。

对照重建分支 b8325aa5 上完成 [H35](hybrid-vitrine-transport.md) 后的工作树。H35 修正了闭合玻璃后的光输运，64 帧线性累积显示顶部灯影、球轮廓和接触处都有信号。逐帧重建仍用首交玻璃的平面法线和运动处理整个透射层，无法定位灯影轮廓或区分球和后墙。本次沿用[历史检查](../snapshot-review.md)中 D93 对确定性发光的能量分离和 D104 的近轴虚像深度。

## 光路和重建

1. 沿清玻璃的主要折射路径找到第一个纯漫反射接收面。记录采样前的平面界面序列、相对折射率和接收面的位置。每像素至多追溯六个光学事件；实际光路仍由原有配置限制。
2. 只把这个接收面及其后续路径的光照交给已有的一次镜面 REBLUR。直接看见的灯体，以及只经过理想反射和折射便看见的灯影，走画面合成。主光路之外的次要内部返回保留原始能量，也在这里合成。
3. 沿相机射线累计按相对折射率缩放的距离，得到接收面的近轴虚像深度。相邻两个一像素射线沿同一组平面和 Snell 折射，接收面切平面映到虚像空间，用差分求法线。镜像和透射图层保持实际着色时的几何和 BSDF。
4. 根据接收面上一帧的重心位置与上一帧的玻璃位姿重放平面交点。用屏幕坐标里的二维牛顿迭代寻找同一个接收点的旧像素位置。把相机抖动从运动中抵消。找不到可靠位置时提供越界运动，让现有 REBLUR 丢弃该处历史。无独立历史缓冲，也无额外场景求交。有位移的实例使用保留的上一帧位姿。符合条件的画面分配两层 RGBA32F 暂存，原生 1080p 为 63.3 MiB。

初版只在光路从进入闭合介质开始、当前介质栈没有嵌套或推断出口、界面光滑且平面、无散射和光谱分离时启用。磨砂、波纹、嵌套介质和其他不符合条件的光路继续用 H35。近轴虚像深度在斜视时是近似值，平面重放也无法独立验证上一帧的遮挡。可见性变化仍由 REBLUR 的常规引导处理。默认的直接光和最终 DLAA 各自使用现有管线。

## 验证

使用 RTX 4090，DX12 Agility 620 和 Vulkan，原生 1920×1080，硬件求交，DLAA，六次光学事件。已有的 Cycles 8192 SPP 降噪图保持原样。新的移动测试测到达帧，其中相机平移并向前，红球同时移动。接收面能量和窄灯影在 release 光路检查中另行验证。未进行性能测试。

### 定量对照

同一工作树关闭或开启折射 PSR。按同一显示变换后的 8 位 RGB 码值计算平均绝对误差。

| 画面或区域 | DX12 | Vulkan |
| --- | ---: | ---: |
| 清玻璃整图 | 4.091 → 2.758 | 4.090 → 2.752 |
| 顶部灯影 | 6.874 → 2.154 | 6.870 → 2.156 |
| 红球边缘 | 7.090 → 4.841 | 7.078 → 4.838 |
| 球底区域 | 14.105 → 8.939 | 14.110 → 8.895 |
| 移动到达帧 | 6.865 → 3.503 | 6.861 → 3.499 |

灯具的多排倒影重新有了明确边缘，红球外侧不再出现前一版的大面积红色晕染。底部软阴影仍比 Cycles 稍宽，次要内反射可见少量原始采样颗粒。

| 相邻场景 | DX12 | Vulkan |
| --- | ---: | ---: |
| `vitrine_open` | 0.892 → 0.890 | 0.895 → 0.892 |
| `vitrine_frosted` | 5.023 → 5.022 | 5.023 → 5.021 |
| `vitrine_water` | 2.241 → 2.220 | 2.194 → 2.183 |
| `vitrine_liquid_glass` | 3.468 → 3.470 | 3.469 → 3.463 |
| `solid` | 0.565 → 0.565 | 0.565 → 0.565 |
| `water_entry_air` | 1.583 → 1.583 | 1.583 → 1.583 |
| `water_entry_wall` | 2.149 → 1.605 | 2.124 → 1.591 |
| `water_entry_submerged` | 2.627 → 2.628 | 2.618 → 2.622 |

相机在夹层机位可看到一部分符合平面折射条件的接收面，因此该机位也有改善。完全潜入后的画面在同版本对照中误差差异最多为 0.0042 个码值。它相对重建分支更早的快照仍有阴影与透射差异。

窄灯影检查比较滤波开启和关闭的红色通道，覆盖只有内反射能看到灯的区域以及灯影外的暗区。四项相关光路检查和每端的十个 1080p 快照都按单测试线程运行。

## 文献和署名

- Alexey Panteleev，NVIDIA，2020。PSR 将降噪引导归属于反射或折射后的接收面。参考其信号归属，独立实现折射接收面重放。文章的棋盘式双视场 CSFR 需要为另一视场另行重建，这次用一个 REBLUR 信号。 [Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)
- Henning Zimmer、Fabrice Rousselle、Wenzel Jakob、Oliver Wang、David Adler、Wojciech Jarosz、Olga Sorkine-Hornung、Alexander Sorkine-Hornung，2015。参考分别处理具有不同运动的光输运项和在路径空间求对应点的思想。这里的求解器只针对有限个平面。 [Path-Space Motion Estimation and Decomposition for Robust Animation Filtering](https://rgl.epfl.ch/publications/Zimmer2015Path) · [Disney Research](https://la.disneyresearch.com/publication/pathspace-decomposition/)
- Homan Igehy，SIGGRAPH 1999。参考沿镜面和折射传播像素足迹，使用有限差分形成虚像法线。 [Tracing Ray Differentials](https://graphics.stanford.edu/papers/trd/)
- Zheng Zeng、Shiqiu Liu、Jinglei Yang、Lu Wang、Ling-Qi Yan，Computer Graphics Forum 40(2)，2021。参考跟踪视觉效果的生成路径和拒绝无对应的历史。复核其针对镜面、阴影和遮挡的运动构造后，采用既有光路上的平面重放。 [Temporally Reliable Motion Vectors for Real-time Ray Tracing](https://diglib.eg.org/items/61447b4d-4f4d-4f43-bea9-d909bf17b2d4) · [Temporally Reliable Motion Vectors for Better Use of Temporal Information, Ray Tracing Gems II, 2021](https://link.springer.com/chapter/10.1007/978-1-4842-7185-8_25)
- NVIDIA RTX 团队，NRD 4.18.0。核对主表面替换的虚像法线、深度和运动，以及 REBLUR 的归一化命中距离。复用项目已接入的可选 SDK。 [NRD 中的 PSR 接入约定](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements)
