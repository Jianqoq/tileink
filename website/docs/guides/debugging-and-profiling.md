---
title: 调试与性能分析
---

# 调试与性能分析

## 检查单帧

```rust
renderer.set_profile_capacity(120);
renderer.set_scroll_reuse(true);
renderer.render_retained(&scene)?.wait()?;
if let Some(frame) = renderer.frame_profiles().back() {
    println!("{:?} / {} tiles", frame.cpu_time(), frame.stats.dirty_tiles);
}
```

工程内运行 `cargo run --release --example frame_inspector -- report.html`，用浏览器打开本地报告。
选择时间线上的帧可以查看各阶段耗时、GPU 上传量和复制区域。报告用同一张热图和 K 线分别测试逐个与批量录制，
再交替运行常规重绘和滚动复用。整帧时间含等待执行完成，不含窗口显示。应用持续提交时可直接读取采样，无需专门等待。
需要固定显卡时，设置环境变量 `TILEINK_NATIVE_GPU` 为设备标识。

滚动优化使用一张临时纹理保护重叠区域，只重新上传与边缘瓦片相交的图元。
仅在场景范围和上次输出可验证、重绘瓦片减少且比例低于配置阈值时复用。建议按实际场景比较开启前后的整帧表现。

使用 `NativeContextOptions { validation: true, ..Default::default() }` 请求 API validation。渲染提交显式返回凭据；需要 CPU 图像时，调用 `render_to_image(...).readback()`。Retained 场景通过 `incremental_render_stats()` 检查 full redraw、dirty tiles、上传量和复用情况。评估性能改动时，固定物理设备、场景、尺寸和工具链，测量实际应用的整帧耗时，并在完成后移除临时测量代码。

`IncrementalRenderConfig` 提供 `mode`、`full_redraw_ratio`、`capture_active_tiles`
和 `retained_texture_budget_bytes`。重绘比例接受 `(0, 1]` 内的有限值；
原生 retained 纹理缓存默认预算为 256 MiB。启用 `capture_active_tiles`
可在统计中采集实际 active tile ID 和范围。
