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

## 编辑游戏界面

在 Add 中选择 UI element。直接拖动控件可以定位，切换 Scale 可调整尺寸，Esc 取消本次拖动。一次拖动生成一条撤销记录。Inspector 可修改文字、动作、锚点、布局、字体和颜色。父节点支持行、列和叠放布局，子节点按父节点的边界裁切。

游戏用 `bevy_tileink::ui::UiNode` 表示按钮、文字和进度条。在 Interface 的 On click 列表里选择 No action 可关闭按钮交互。Hide this element 和 Toggle children 内置了隐藏自身或切换直接子控件显示的操作，停止播放后不保留修改。Send click event 自动发出 `activate` 事件。游戏可在 `GameProject::register` 里调用 `catalog.register_ui_action("resume_game", "Resume game")?`，让设计者直接选择项目动作。只有 Custom event… 需要输入自定义事件名。通过 `MessageReader<UiClick>` 在 Update 中处理操作。按下和松开时必须是同一个实体和操作，失焦会取消。双视口中只有 Game 负责交互。字体由游戏的字体库排版，再作为轮廓画在 Tileink Canvas 上。

点击颜色块会在原位置旁打开取色器，可调节色相、饱和度、明度、透明度或输入十六进制色值。Apply 写入一次修改。Esc、Cancel 或点击外部会放弃草稿。光源只使用 RGB。

将 Space 切换成 World 可让标签跟随实体的位置和相机远近，Pixels per unit 控制尺寸。标签面向相机，超出近远裁剪平面会隐藏，在可见范围内仍会覆盖前方几何体。

## 批量编辑场景

在层级面板输入名字片段或 `#ID`。Shift 选择搜索结果中的连续区间，Ctrl 或 ⌘ 增减单个选择。Ctrl+A 全选结果，Ctrl+D 复制，Delete 删除。输入框保留文字编辑快捷键。复制父节点及其已选子节点只产生一份子树。批量操作可一次撤销。变换手柄和 Inspector 编辑主选中对象。

**In scene** 为已导入场景的模型渲染缩略图，独立预览相机复用 GPU 网格和纹理。**Files** 列出项目文件。把 **Materials** 色块拖到已选网格所在行，整组选中网格共用该材质。若组中有空节点则整次拒绝。**Restore asset material** 恢复资产原有的材质槽。

## 动画和碰撞

给实体添加 Animator，按时间记录局部变换，拖动时间轴查看插值姿态。可直接编辑关键帧的位移、旋转和缩放。添加状态后，通过 **Link here** 选择目的状态。设定片段结束时自动跳转，或在游戏代码中调用 `Player::trigger` 触发。混合时长以秒为单位。导入的骨骼和形态动画继续由 Bevy 播放。

为物体添加 Physics body，可选盒、球或胶囊碰撞体。静态、动态、运动学刚体和角色控制器都在播放世界中运行。游戏向 Motor 写入水平移动和跳跃请求。[控制器示例](../../tileink_runtime/README.md#physics)和 [Cloudstep](../../games/cloudstep/README.md) 分别演示角色滑移和感应范围检测。

## 多场景、分区和烘焙

用 **File → Import model…** 选择另一个 `.tkscene`，可以保留主文档，异步解析后把子场景作为可编辑子树加入。再次导入会复制一份独立材质表，资源库中的 **+** 共享材质并复制现有子树。要嵌套预制体，选择包含完整子实例的父级创建预制体。部分交叠和循环引用会被拒绝。

空实体可以添加 **WorldCell**。填写相对场景文件的子场景路径、世界坐标中的半尺寸、预加载距离和卸载余量。运行时按相机位置加载，也可插入 `StreamOrigin` 让分区跟随角色。子场景不能继续包含分区。每次驻留集合变化会重新组合模型，离开分区时游戏需要自行保存临时状态。发布时请把分区文件和引用的资源放在资产目录中。

**Render → Lighting** 提供局部阴影和后台烘焙。点光和聚光灯各用六个面，共享主光阴影图。默认烘焙 64 个探针，每个探针追踪 384 个方向。探针记录静态几何的一次反弹和局部反射，采用材质常量，不包含纹理细节、透明折射、动画变形和自定义片元程序。修改场景后重新烘焙。GTAO 只衰减环境光。具体算法和限制见[光照说明](../../viewer/README.md#baked-lighting)。

## 山谷项目与可视化创作

在仓库根目录执行以下命令。第一条打开包含项目组件的 Studio，第二条直接启动游戏。

```powershell
cargo run --release --manifest-path games/windglass/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/windglass/Cargo.toml --features desktop --bin game
```

点击 **Play** 并把焦点放在 Game。按 **E** 与 Mira 交谈，沿沙路寻找三座风铃塔，靠近后按 **E** 点亮，再回营交付。**WASD** 移动，**Shift** 奔跑，空格跳跃，按住鼠标右键旋转相机，滚轮缩放，**R** 重开。

- 拖动面板标题到中心合为标签页，到边缘拆分。点标题栏右端的箭头可移到独立窗口。DX12 和 Vulkan 在后台预热材质图。编译过程中编辑器先显示基础材质。
- 选择 **Add → Terrain**，在 Transform 下导入灰度高度图，或用笔刷雕刻、混合地表和散布树木。松开鼠标提交一次可撤销的笔画。分区单独保留网格和纹理，默认 512 MiB 预算只估算流送资源。
- 选中角色的腿并打开 **Animator**。拖动状态之间的连线，按播放位置添加事件，调整一维混合阈值。在 **Lantern arm → TwoBoneIk** 下打开 **Skeleton** 检查手臂的目标点和弯曲方向。
- 风铃塔的 **ParticleEmitter** 允许调整速度、拖尾、颜色、半径和透明度曲线。游戏在交互后开启发射器。每个视图最多 32 个发射器，每个最多 128 个粒子。
- 选中未旋转、未缩放的地形，点击 **Bake navigation**。在右侧地图点选起点和终点。运行时 **Walker** 会绕过 **Obstacle**，工具栏的 **AI** 切换查看各角色的行为树记录。当前网格按地形表面寻路，不支持同一位置有多层可行走楼板。

地形采用厘米高度与三通道覆盖率。导航按原始地形三角形检查坡度，在陡坡和外缘留出净空。A* 经共边网格寻路，动态圆形障碍阻断路径时重新规划。每个 `TraceLog` 条目记录本次固定更新访问的节点和剩余路径。粒子使用发射器局部坐标解析计算弹道，做深度测试和加法混合，适合火花与光迹。烟雾、碰撞和持久化的粒子状态尚未覆盖。

[本轮审查和性能测量](audits/studio-open-world.md)记录了真实材质图的首次响应时间和分区切换开销。Metal 真机与实际多显示器迁移仍待验证。

## 发布当前平台的游戏

将所有启动资源放入工程的资产目录。检查 `game.tkproject` 的 `scene` 指向已保存的启动场景。旧工程请先按[当前模板](../../tileink_runtime/src/project/template.rs)更新 `src/bin/game.rs`，使用 `Project::runtime` 在可执行文件旁查找工程清单。

使用 **File → Export game** 指定一个新目录，或在仓库根目录执行以下命令。

```powershell
cargo run --release --manifest-path viewer/Cargo.toml -- --export-game MyGame MyGame-Release
```

导出编译当前平台与图形后端的 Release 游戏，暂存可执行文件、清单、启动场景和资产目录，检查场景、分区和嵌套模型的文件引用，再整体移入新目录。已有目录、链接资产和越界的场景引用会被拒绝。模型内部的外部纹理、缓冲区和游戏代码自行读取的文件仍需随资产一起放置。请整体分发发布目录。打包不包含安装器或签名。

[代码复审、性能数据和验证边界](audits/studio-projects.md) · [Studio 使用说明](../../viewer/README.md) · [原生组件测试](../../bevy_tileink/tests/native.rs)
