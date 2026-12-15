---
title: 用 Studio 编辑和运行 Bevy 游戏
---

# 用 Studio 编辑和运行 Bevy 游戏

Cloudstep 共用一份 `game.tkproject`、启动场景和 Bevy 游戏插件。Bevy 负责实体、输入、资产与动画。Tileink 负责 3D、Canvas 界面合成和呈现。Studio 的桌面控件使用 gfx_ui 和 shadcn。

在仓库根目录选择一条命令，第一条打开编辑器，第二条启动独立游戏。

```powershell
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features desktop --bin game
```

Windows 默认使用 DX12。验证 Vulkan 时，把 `--features editor` 换成 `--no-default-features --features editor,vulkan`，独立版同理使用 `desktop,vulkan`。

## 从场景到游戏

1. 在 Hierarchy 中搜索 Pip。选中根节点并在 Inspector 的 Pilot 组件中调整移动速度或跳跃速度。
2. 点击 Play。在 Game 视口点击 Start journey。用 WASD 移动，空格跳跃，按 E 释放脉冲。收集五枚棱晶，清除三名守卫，再进入终点。
3. 按 P 暂停游戏。Studio 工具栏的暂停还允许单步执行。点击 Stop 丢弃本次运行的状态。保存场景后，独立游戏也能读到修改。

## 使用编辑器

- 在层级中用 Shift 连选，Ctrl 或 ⌘ 增减选择。把 Materials 中的色块拖到选中的网格行，可一次替换多个实例的材质。撤销会恢复整组。
- 搜索 Fin，打开 Animator 查看守卫翅膀的局部变换关键帧。时间轴预览不会修改场景的静止姿态。状态切换可以在播放结束时自动发生，也可以通过游戏系统发出命名触发信号。
- 选择 Cloud guardian 查看 Avian 运动学球形碰撞体。游戏使用物理查询判定伤害，浮岛落地由单向平台控制器处理。
- 在 Render 中分别调整视口的抗锯齿和效果。屏幕空间反射只看得到当前画面内的几何。景深和雾默认关闭。
- 游戏 UI 的 Action 菜单显示项目已注册的事件。在 `GameProject::register` 中用 `Components::register_ui_action` 注册动作，然后在 Bevy 系统中读取 `UiClick`。Canvas 合成后的屏幕界面不参与 3D 景深。

## 分区、材质与性能

将层级、属性和资源面板拖到停靠目标上，或在工作区内浮动。通过视口上方的波形按钮打开 Profiler。选择 Scene 或 Game 并冻结一帧，再查看 CPU 录制与 GPU 执行时间、绘制数量和附件占用。

用 **File → Import model…** 载入另一个 `.tkscene`，或给空实体添加 **WorldCell** 让游戏按距离加载子场景。分区文件和它的资源放入项目资产目录。分区不能嵌套，卸载时不会保存临时状态。

在同一个锚点添加 **CellLod** 可以按距离切换资源。`scene` 指向可选的远景代理场景，留空时只降低纹理分辨率。`range` 从分区边界向外量，`texture_limit` 限制远景纹理的最长边。新层在后台解码，成功后替换旧层。需要保留的交互状态请放在锚点上。

在 **Material** 中编辑节点或输入受限的片元表达式。每张图最多 24 条指令。

在 **Render → Lighting → Ray tracing…** 选择光照模式。Scene 和 Game 共享模式，各自保留采样设置和历史。

- **Hybrid RT** 用光栅化确定可见表面。默认开启光追阴影，可独立开关反射和间接光。关闭阴影后不会使用阴影贴图。**Render → Shadows** 可调太阳视半径。
- **Path tracing** 从相机发射主射线，每像素每帧一条路径，最多计算三次表面命中。

两种模式都优先使用硬件射线查询，不支持时由 GPU 计算着色器求交。**Denoiser** 可选择关闭、NRD 或 DLSS RR，仅列出设备支持的选项。NRD 分开处理漫反射和镜面反射。DLSS RR 同时负责画面重建。关闭降噪时，路径追踪可在静止时累积，移动时容易看到颗粒。

设备、驱动和本地运行库通过 NGX 检测后才会显示 **DLSS Ray Reconstruction**。单独开启时，在原生分辨率重建整张 HDR 画面，跳过 NRD 和后处理抗锯齿。模型偏好可选 **Auto、D、E、F**，运行库决定最终模型。切换后会重建当前视口的历史。换到不支持的设备时，优先使用 NRD。Cloudstep 的暂停菜单也能选择并保存该偏好。安装步骤见源码中的 `docs/native/ray-lighting.md`。


在 DX12 和 Vulkan 上，调高 **LOD error (px)** 可让大型静态不透明模型按屏幕误差选择网格簇层级。建议先对比 0 与 1 px。每一层都会按共享边重新分组，简化时考虑法线、切线、顶点色和四组 UV。阈值估算几何与属性变化，不能保证每个像素的颜色都相同。共享细节页就绪前会保留粗网格，快速转镜时可能短暂看到较粗的轮廓。各层级共享原始顶点，只为细节页额外加载索引。调试时可在 `SceneStats` 中比较候选簇数 `meshlets` 和每个通道的间接绘制命令数 `meshlet_commands`。

**Render → GPU diagnostics…** 可切换场景视口的诊断画面。点 **Lit** 返回正常渲染。诊断显示不写入场景文件。DX12 和 Vulkan 的几何诊断临时使用单采样和流式几何，LOD 误差为零时按 1 像素预览。普通索引模式下，首次预览需要另建一份几何数据。灰色表示该表面没有参加流式可见性计算，例如透明表面或骨骼变形。

| 视图 | 读图方法 |
| --- | --- |
| Meshlets | 用不同颜色区分当前可见三角形所属的网格簇，同一簇的颜色不随物理槽位变化 |
| LOD | 蓝色是最细层，红色表示相差六层或更多 |
| Pages | 橙色是固定根页，青色是可替换的已驻留子页。未命中的页不绘制，屏幕显示实际参与绘制的父级 |
| Overdraw | 在深度测试前统计每个像素覆盖的三角形，蓝色为一次，红色为六次或更多。不含透明、阴影等其他通道 |
| Material cost | 按贴图槽、材质图指令和额外光照项估算，蓝色较少，红色较多。实际 GPU 时间请查 Profiler |

需要测试 GPU 全层级选择时，用 `cargo run --release --manifest-path viewer/Cargo.toml --features streamed-geometry` 启动 Studio。在 DX12 或 Vulkan 上打开至少有 8192 个三角形的静态不透明图元，关闭 MSAA，设置正的 **LOD error (px)**。检查 `SceneStats.streamed_instances` 确认生效。GPU 从根页开始逐层选择细节，通过计算着色器确定每个像素可见的三角形，再读取材质属性。相机可见性通道无需常驻原始顶点和索引，但每个网格最多另配 160 MiB 子页，根页、可见性缓冲和临时精确网格需单独计入。阴影、平面反射、透明、蒙皮或 MSAA 等路径仍可能用到原始网格。此模式默认关闭，实际收益随视角、硬件和场景而变。

渲染器可用 `Mesh::streamed_on_disk` 将精确几何和细节页暂存到磁盘。子页异步读取时继续绘制常驻父页。第一次需要精确几何的通道可能等待读盘。每个视口最多保留 256 MiB 常用精确网格，独立于子页预算。

Profiler 中的 `Visibility + depth` 或其他 `Visibility + …` 行包含几何可见性计算和紧接着的相机通道。两者共用一次提交，比较旧录制时请合计旧的两行。多个实例共享一个网格的分页请求位图，并合并到同一组计算调度，各实例仍按自己的变换选择细节。超过存储或调度上限时自动拆分。原生应用可通过 `NativeContext::set_geometry_page_budget` 调整跨网格的子页预算，默认 512 MiB，不含根页和等待 GPU 完成的旧分配。如果只容纳根页或已经载入全部页，该网格就无需回读请求。

**Ray tracing…** 中的 **Export image…** 使用 Scene 相机，冻结可见的已加载模型、骨骼与形变姿态、四组 UV、当前顶点色、天空或 HDR 全景，以及启用的海面。增加每像素采样数可减少噪点，增加最大表面命中次数可保留更长的光路。PNG 应用当前曝光，EXR 保留线性 HDR。水面使用高度场求交和单次散射近似。导出不包含编辑器叠层、粒子、Alpha 混合层、自定义着色图和视口后处理。

进入 **Render → Output → Sampling…**，选择 Scene 或 Game。**Custom** 提供原生 FSR、DLAA、MSAA、SSAA 和关闭。可用选项由设备和本地运行库决定。原生 FSR 和 DLAA 在输出分辨率下重建画面。

需要降低渲染分辨率时，选择 FSR 或 DLSS 的 Quality、Balanced 或 Perf.。超分辨率优先于原生抗锯齿。DLSS RR 在混合光追下可以同时重建光照和分辨率。切换后当前视口会重建历史，UI 始终按原生尺寸合成。

Cloudstep 标题页按 **1** 或 **2** 选择路线。第二关 Moonrise 在起跳后按 **Shift** 冲刺，按 **E** 发出脉冲。下次启动可从已保存的岛屿继续。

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

## 在 Breakwater 群岛试航

```powershell
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features editor --bin editor
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features desktop --bin game
```

在 Studio 里点击 Play，聚焦 Game 视口。用 W、S 控制前进和倒车，A、D 转向。49 座岛屿之间有 6 艘渡船往返。选中 Launch 可调整 Pilot 的航速。暂停会同时冻结船只和天气时钟。岛屿使用圆形浅水区限制靠岸，船体起伏由程序驱动。

在码头附近按 **E** 登岸，W、S 前后移动，A、D 转向。到灯塔前按 E 点灯，回到码头按 E 登船。T 切换 12 小时，B 切换天气。按 G 打开画质菜单，方向键选择和调整选项，Enter 应用，Esc 取消。画质菜单只显示设备可用的重建选项。128–1024 MiB 预算仅用于分区资源。

在 Profiler 中冻结一帧，切换到 **Resources** 查看各通道使用的资源及上一次写入它们的通道。**GPU max** 标出计时最长的通道。临时资源和上传量按绑定大小统计，重复使用的内存可能出现多次，不能相加当作实际显存占用。

场景的 `weather` 保存时刻、昼夜时长、云量、风和雾。示例中 12 分钟为一天。`async_sky` 默认关闭。在有额外队列的设备上可尝试让天空与阴影并行计算。对比时请看整帧耗时，并行通道的时间会重叠。

## 无窗口测试

用 `studio.game_app()` 构建可直接调用 `App::update` 的游戏。添加宿主插件时用 `studio.game_app_with` 在初始化结束前配置。两者都保留当前未保存的编辑，首次更新才运行 Startup。桌面游戏由窗口运行器完成初始化。

## 时域重建与海岸场景

在 Windows 上从仓库根目录执行 `./scripts/ps1/install_fsr.ps1 -InstallDir target`，将 `TILEINK_FSR_DIR` 指向这个目录。FSR 与 DLSS 独立检测。安装 NRD 和 DLSS 的步骤见 `docs/native/ray-lighting.md`。

在 Studio 打开 `games/headland/game.tkproject`，用 W、S 前进或后退，A、D 转向，左 Shift 跑动，E 激活三座灯塔。T 切换昼夜，B 改变天气。树林和海岸扫描模型按角色位置流送。项目中的相机、区块和角色行为由 Headland 插件注册。

在 **Scene effects** 或 **Game effects** 中调节 **Fog density**。天气系统会取视口浓度和天气浓度中的较大值。Headland 的天气会给出 0.006 到 0.027 的浓度，单独把视口滑块降为零仍可能有雾。

用 **Fog quality** 独立选择雾中主光源阴影的采样次数。Low、Medium、High 和 Ultra 每条视线分别采样 8、16、32 和 64 次。默认 High。游戏中按 G 打开画质菜单，选好整体预设后可以单独调整这一行，再按 Enter 应用。切换整体预设会重新指定雾质量。调节雾质量保留雾浓度和天气。无雾或没有太阳阴影贴图时会跳过这组采样。

设置视口的 `effects.volume_range` 可启用体积雾，数值为体积网格覆盖的米数。默认 0 使用解析高度雾。体积模式可叠加局部雾和多光源散射。相机路径以首个命中点为雾的终点，包括程序化海面。
