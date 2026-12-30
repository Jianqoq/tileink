# 清玻璃的局部折射覆盖

[上一版 H39](hybrid-refraction-shadow-history.md#红球与底板接缝之间的颗粒) 的接缝位置已经对齐。它在折射接收面和玻璃运动冲突处使用一次当帧采样，暴露了在同一个像素内反复切换接收面的阶梯和 REBLUR 后剩余的颗粒。

## 实现

沿用 H39 的筛选范围。对被标记的像素，在固定的未抖动像素足迹内查询四条相机光线。使用当前帧的实际几何、原有介质栈和界面 BSDF 跟踪平面折射链。每个有效的接收命中只复用同一透明物体、同一接收实例、同一介质侧且在其附近的颜色。双线性邻域没有有效样本时查局部最近的兼容命中。任何子像素无法取得兼容着色时使用 H39 的当帧值，避免用其他接收面的颜色补齐。覆盖只用于原生 DLAA 的边界合成。透射、阴影和折射引导仍使用原有的光照路径。

光学通道在本帧记录接收位置与标识。PSR 已使用 NRD，因此可以复用空间滤波的暂存纹理。没有额外的光照或阴影采样、跨帧资源，以及 DLAA 或光学 REBLUR 调用。额外工作是最多四条受光学事件上限约束的可见性链，采样不足时提前返回。该方法用于有可匹配接收面的平面清玻璃。现有的粗糙、散射和色散光学处理不变。

## 复测

H39 基线是重建分支 `0054d628` 上已验证的本地修改。RTX 4090，原生 1920 × 1080，硬件求交，六次光学事件，DLAA 和光学 REBLUR。DX12 使用 Agility 620。移动用例预热后推进六步，保存到达帧。参考沿用同一姿态的 Cycles 8192 SPP 降噪图。所有结果用同一显示变换。没有测帧率和单阶段时间。

| 1080p 指标 | DX12 旧版 → 新版 | Vulkan 旧版 → 新版 |
| --- | ---: | ---: |
| 移动展柜整图 RGB MAE | 3.042 → 2.967 | 3.041 → 2.963 |
| 球底 1–3 像素高频残差 RMS | 5.582 → 2.868 | 5.559 → 2.854 |
| 接缝高频残差 RMS | 5.463 → 2.178 | 5.431 → 2.168 |
| 五处接缝中心最大偏差，像素 | 0.414 → 0.063 | 0.415 → 0.060 |
| 红球移动后阴影裁区 RGB MAE | 6.927 → 6.904 | 6.962 → 6.894 |
| 静止清玻璃整图 RGB MAE | 2.603 → 2.601 | 2.600 → 2.603 |
| 磨砂展柜整图 RGB MAE | 4.081 → 4.080 | 4.081 → 4.073 |
| 穿入水族箱壁整图 RGB MAE | 1.628 → 1.627 | 1.615 → 1.614 |

RGB MAE 对照显示值。高频残差先减去 Cycles 的亮度，再用左右相邻像素的均值去除缓变项。球底沿参考轮廓取其下 1–3 像素，接缝用 x=365–481、y=808–813。五处水平窗以接缝两端亮度的中点做亚像素定位。阴影区域沿用 H39 的 x=230–379、y=835–879。结果显示球底和接缝的颗粒减少，保留了接缝位置与此前对移动阴影残留的改善。细条亮度和部分覆盖仍与参考存在差异。

第一版使用视距作为覆盖光线的相机裁剪距离，移动展柜双端的球底 RMS 已降到约 2.86。最终改用原投影远平面上的各射线距离，兼容偏轴像素。把两个版本的硬件结果保存在本地 artifact/vitrine-line/H40，初版静止清玻璃的 Vulkan 整图 MAE 为 2.599，末次 2.603。最终截图、局部与整图对照分别在 tests/transport_quality 与 artifact/vitrine-line/H40。

DX12 和 Vulkan 的四场景 release 渲染通过。硬件和软件求交的覆盖着色器均通过 DXIL 与 SPIR-V 编译检查。Rust 格式、双后端 release Clippy 和最终 diff 检查通过。

## 来源与署名

- Jonathan Ragan-Kelley、Jaakko Lehtinen、Jiawen Chen、Michael Doggett、Frédo Durand，2011。参考密集可见性采样与低频着色采样的分工。局部 Snell 路径、采样位置和接收面匹配是独立实现。 [Decoupled Sampling for Graphics Pipelines](https://people.csail.mit.edu/jrk/decoupledsampling/)
- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，PBRT 第四版。参考分层布置避免样本聚集。本实现使用固定旋转四点，避免把全帧相机抖动带入当前覆盖。 [Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler)
- Alexey Panteleev、NVIDIA，2020。参考 PSR 中透射面与真正被照明的接收面分开处理，沿用项目已实现的折射引导。 [Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/)
