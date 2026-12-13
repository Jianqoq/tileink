---
title: Debug 与增量统计
---

# Debug 与增量统计

`NativeRenderer::set_profile_capacity(n)` 按时间顺序保留最近 n 次成功提交的 `FrameProfile`。
用 `frame_profiles().back()` 读取最新样本。容量为零时释放样本并关闭计时，这是默认设置。
每条记录包括场景更新、准备、编码、提交四段 CPU 时间，以及对应帧的 `IncrementalRenderStats`。
复用已完成帧时提交次数和编码、提交耗时均为零。采样不会强制等待 GPU 或读取像素。

`set_scroll_reuse(true)` 为渲染器自有历史开启滚动像素复用。只有保留场景的全部内容按相同的整数物理像素平移时才尝试复用。当前支持纯色矩形、圆、线段和 K 线。固定兄弟节点、独立裁剪、文字、特效、历史失效或强制全量重绘均使用常规路径。
`stats.scroll_reuse` 记录复制源点、目标点和尺寸。`changed_tiles` 是原始变动范围，`dirty_tiles` 是最终重绘量。

`NativeRenderer::incremental_render_config` 和 `incremental_render_stats` 提供 retained 重绘决策与计数。`set_incremental_render_config` 可调整策略；外部状态使输出历史失效时，调用 `invalidate_retained_history`。排查设备或 shader 问题时，启用 API validation，并在 release 模式单线程运行测试。
