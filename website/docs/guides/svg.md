---
sidebar_position: 3
title: SVG
---

# SVG

Tileink 接收已经由 `usvg` 解析的 tree：

```rust
use tileink::{Canvas, SvgOptions};

let svg = std::fs::read("icon.svg")?;
let tree = usvg::Tree::from_data(&svg, &usvg::Options::default(), &usvg::Resolvers::default())?;
let size = tree.size();
let mut canvas = Canvas::new(size.width().ceil() as u32, size.height().ceil() as u32, 1.0);
canvas.push_svg_with_options(&tree, SvgOptions::default())?;
```

`push_svg` 使用默认 options；`push_svg_with_options` 可设置 transform、tolerance 等转换行为。无法表达的 SVG feature 返回 `SvgError`，`feature()` 给出名称。

SVG 会转换成 Tileink 的 path、brush、image、text/layer/filter 语义，之后与手写 Canvas 走相同 pipeline。仓库 `scripts/ps1/run_svg_tests.ps1` 按 filters、masking、painting、paint servers、shapes、structure、text 分类做像素回归。

小尺寸 UI 图标可通过 `SvgOptions { pixel_grid: PixelGrid::new(effective_dpi),
..Default::default() }` 开启像素拟合。`effective_dpi` 包含最终祖先节点的等比缩放，最终 Canvas
原点应位于物理像素边界。SVG 变换后的水平/垂直填充边缘和普通描边中心线会对齐，描边宽度取整
为物理像素且至少一个像素；曲线和斜线保留抗锯齿。旋转、倾斜和非等比缩放保持原始几何。
Pattern tile、嵌入图像和 filter image buffer 保留各自的坐标系统。插画、数据图和 SVG
参考渲染应保持默认的 `pixel_grid: None`。这是 UI 图标模糊覆盖的根因修复，不改变通用 SVG 语义。

手写图元也可使用同一拟合算法：`PixelGrid::fill_polygon([Point; N], transform)` 对齐闭合
多边形，`stroke_line([Point; 2], &Stroke, transform)` 对齐线段及描边宽度，`stroke_width`
只拟合曲线或 SDF 图元的宽度。固定顶点在栈上处理，无需创建路径再拆回顶点；变换和边缘语义与
`fill_path` / `stroke_path` 一致。

滤镜图按 SVG 节点顺序解析输入。省略滤镜原语的区域属性时，模糊和膨胀会继承输入的子区域。如需向外扩展，请显式设置 `x`、`y`、`width` 和 `height`。
