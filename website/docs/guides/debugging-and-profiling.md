---
title: 调试与性能分析
---

# 调试与性能分析

## 间隔采集 GPU 时间

交互应用可以只给抽样帧写时间戳。在创建 3D 渲染器和纹理前，先从显示用的上下文克隆独立句柄。

```rust
let mut scene = display_context.clone();
let clock = scene.gpu_timing_control()?;
let renderer = tileink::scene3d::Renderer3D::new(&scene);
clock.set_enabled(sample_this_frame);
```

在每帧提交前切换开关。用这个句柄创建的场景资源会一起切换，原显示上下文保持原来的设置。
计时取决于提交时的开关。提前提交一帧时，随帧保留采样标记，再对相应的提交调用
`wait_with_gpu_time()`。驱动必须支持 `gpu_timestamps`。内部计时与显式逐命令分析单独控制。
间隔采集适合监看，测量 P95 和最慢帧时应连续采集整个测量区间。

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
