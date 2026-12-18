# Vulkan 队列提交复测工具

Windows x64，Vulkan 1.3 和 synchronization2。运行时不需要管理员权限、Vulkan SDK、场景或 Tileink。独立的 Cargo 工程只依赖 ash。工具不更改驱动、队列优先级或系统设置。

## 直接复测

在解压后的目录打开 PowerShell。下列命令启动三个新进程。输出文件必须尚不存在。

```powershell
.\vulkan-submit.exe base.csv NVIDIA 65536 base
.\vulkan-submit.exe two.csv NVIDIA 32768 two
.\vulkan-submit.exe empty.csv NVIDIA 16384 empty
```

在源码仓库根目录也可以直接构建并运行。需要 Rust 2024 工具链。

```powershell
cargo run --release --locked --manifest-path scripts/vulkan-submit/Cargo.toml -- base.csv NVIDIA 65536 base
```

参数依次为 CSV 路径、显卡名中的一段文字、总提交次数和模式。显卡名匹配忽略大小写，选取第一个匹配项，建议在多卡机器上指定完整型号。默认选择 NVIDIA、65,536 次、`base`。每条队列至少 4,096 次。显卡名称和原始 Vulkan 驱动版本会打印到标准错误流。输出文件存在时程序会拒绝覆盖。

| 模式 | 测量内容 |
| --- | --- |
| `base` | 在图形和计算通用队列上重复提交一个录制完毕、无指令的主命令缓冲 |
| `submit2` | 同样的命令缓冲，改用 vkQueueSubmit2 |
| `two` | 两条通用队列交替提交，队内独立统计。需要同族至少两条队列 |
| `compute` | 支持计算、不支持图形的队列 |
| `transfer` | 支持传输、不支持图形或计算的队列 |
| `four` | 一次调用传入四个 VkSubmitInfo，各引用同一允许同时使用的命令缓冲 |
| `empty` | 一个不带命令缓冲的 VkSubmitInfo |
| `zero` | submitCount 为 0，仍提供围栏 |

## 读数

`n` 是全局调用序号，`queue` 从 0 开始，`ordinal` 是每条队列自己的序号，从 1 开始。每次提交返回后才等待并重置围栏。记录在内存中，全部结束后才写文件。

- `us` 为提交调用耗时，单位为微秒。`post_us` 是调用返回到下一次准备就绪的时间，包含第二次周期计数读取、围栏等待与重置。它不能代表纯 GPU 耗时。
- `cycles` 为本线程的周期计数差，包含两次 QPC 调用。不能直接按标称 CPU 频率换算时间。
- `tid`、`qpc_hz`、`begin`、`end` 便于与独立的 Windows ETW 跟踪对齐。工具自身不采集系统跟踪。
- 命令行列出超过 500 µs 的调用总数，按队内序号对 1,024 取模，找出慢调用最多的一组。`first in top phase` 给出这组第一次慢调用的队内序号，`hits` 给出慢调用数与该组总数。
- `recurring at 1024 true` 表示该组至少 4 次命中、至少一半机会命中，且占所有慢调用的过半数。此项用于提示集中出现的 1,024 周期。阈值仅用于分析，所有调用都写入 CSV。即使为 false，也应检查其他周期、零散峰值和 `post_us`。退出码 0 表示采集成功。

推荐在同一台机器逐一运行所有模式，用同一工具比较驱动版本。保留首次调用，记录设备和驱动版本。图形队列建议至少测 65,536 次。核对双队列时，应查看队内序号。示例实测见[诊断报告](../../docs/native/vulkan-submit.md)。
