---
title: API 总览
---

# API 总览

`Canvas` 适合 immediate 绘图；`RetainedScene` 适合事务更新。`NativeContext` 选择设备，`NativeRenderer` 提交到自有图像、纹理或宿主 render target。`TextFontSystem` 和 `TextContext` 准备文本；`Canvas::push_svg_with_options` 转换 SVG。主要错误类型有 `NativeError`、`RetainedSceneError`、`SvgError`。

## 3D 路径追踪插件

读取首交缓冲的插件应保留 `RayPlugin::needs_primary_hits()` 的默认值 `true`。内置 RR 直接从路径命中生成引导数据。若同一链路里的插件都不读取首交缓冲、屏幕材质和分离光照信号，且未启用自适应采样或路径引导，Path 可省去独立的首交渲染。相机和网格的姿态历史仍用于计算运动矢量。
