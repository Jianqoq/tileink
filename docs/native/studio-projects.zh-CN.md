# Tileink Studio 工程、动画与发布

## 运行可信项目

**File → New project** 创建工程。**Open project** 仅读取文档与资源。对自己开发或已审核的工程使用 **Build and open**，Cargo 构建脚本与游戏插件会以当前用户身份运行。新项目默认用 Hover 演示注册组件和游戏系统。

1. 在 `src/lib.rs` 的 `GameProject::register` 注册可编辑组件，在 `Plugin::build` 安装系统。工程编辑器能在 Inspector 中看到注册的组件。游戏系统只在游戏世界运行。
2. 保存 `src` 下的 Rust 文件或工程根目录的 `Cargo.toml`。编辑器合并 450 毫秒内的事件，在结束播放、关闭设置和完成手柄操作后增量编译。**First error** 尝试在 VS Code 定位首个工程内错误，失败时复制位置。
3. 成功后新进程从临时文档恢复未保存的值、选择、脏标记、相机与分屏。新窗口挂载并订阅源码后，旧进程检查文档状态再关闭。失败时旧窗口继续工作。撤销栈和游戏模拟状态属于进程内数据，不跨重启保存。Windows 在构建目录内轮换独立的可执行副本，避免占用 Cargo 下一轮需要替换的文件。
4. **File → Console and terminal** 的 Build 展示 Cargo 日志，Console 接收 tracing 事件。选择 Terminal 才会在工程根目录启动 shell。支持逐行提交、保留命令状态、中断和结束会话。当前终端显示 132 列、7 行文本，适用于命令行构建，不提供全屏交互应用所需的逐键输入。

## 组织场景

- **Hierarchy → Add** 可新建空场景、空节点、立方体、球、平面、圆柱、相机或点光源。几何体按生成参数保存，重复放置使用同一网格。新顶层几何体放到已有几何体旁边。拖到实体行可改变父级，拖到层级标题可移到根层。无法表示为平移、旋转和缩放的剪切变换以及循环关系会被拒绝。
- 拖动 Hierarchy 或 Inspector 标题可在窗口内浮动或交换停靠位置。布局与工程数据分开保存，**File → Reset layout** 恢复默认布局。
- **Create prefab** 将子树保存为 `.tkprefab`，**Insert prefab** 放置一个实例。**Apply to prefab** 更新模板文件。同步时比较上次基准值、本地值和新模板值，保留实例已覆盖的字段。位移与缩放按轴合并，四元数整体合并。仅支持同结构的属性同步。撤销场景操作不会回滚外部模板。模型、预制体和环境贴图应随工程一起移动。

## 游戏与渲染器分工

| 层 | 职责 |
| --- | --- |
| Bevy 和共享运行时 | 游戏时间、输入、动画图、曲线采样、关节层级、局部与世界变换。每次播放进入独立的游戏世界 |
| bevy_tileink | 提取 Mesh3d、Surface3d、可见性、最高优先级的活动透视 Camera3d、方向光、点光和聚光。求出网格局部关节矩阵，传递形态权重，按姿势更新保守包围盒 |
| Tileink | GPU 先应用形态目标增量，再进行线性混合蒙皮，更新位置、法线与切线。深度、阴影和表面绘制共用变形流。各视口独立保留上次绘制的顶点用于 TAA 重投影 |

材质使用 Tileink 的 `SurfaceMaterial` 和 `Surface3d` 句柄。核心渲染 crate 不依赖 Bevy。项目不需要启动 Bevy 渲染插件。主窗口由一个呈现者管理，Studio 的 Scene 和 Game 共用一次模拟，独立控制 AA、分辨率和相机。

播放 glTF 或 GLB 时首个片段循环，支持 STEP、LINEAR 和 CUBICSPLINE。暂停后可以前后跳转 0.1 秒或选择 **Next clip**。导入上限为每顶点 4 个关节影响和每网格 256 个形态目标，实际容量还受设备纹理尺寸与可用显存限制。自动取景使用保守范围，可能比逐顶点拟合更宽。混合透明表面使用当前帧颜色。

## 发布当前平台的游戏

将所有启动资源放入工程的资产目录。检查 `game.tkproject` 的 `scene` 指向已保存的启动场景。旧工程请先按[当前模板](../../tileink_runtime/src/project/template.rs)更新 `src/bin/game.rs`，使用 `Project::runtime` 在可执行文件旁查找工程清单。

使用 **File → Export game** 指定一个新目录，或在仓库根目录执行以下命令。

```powershell
cargo run --release --manifest-path viewer/Cargo.toml -- --export-game MyGame MyGame-Release
```

导出编译当前平台与图形后端的 Release 游戏，暂存可执行文件、清单、启动场景和资产目录，检查场景的直接文件引用，再整体移入新目录。已有目录、链接资产和越界的场景引用会被拒绝。模型内部的外部纹理、缓冲区和游戏代码自行读取的文件仍需随资产一起放置。请整体分发发布目录。打包不包含安装器或签名。

[代码复审、性能数据和验证边界](audits/studio-projects.md) · [Studio 使用说明](../../viewer/README.md) · [原生组件测试](../../bevy_tileink/tests/native.rs)
