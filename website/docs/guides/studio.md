---
title: 用 Studio 编辑和运行 Bevy 游戏
---

# 用 Studio 编辑和运行 Bevy 游戏

将私有仓库 [bevy_tileink](https://github.com/Jianqoq/bevy_tileink)、[tileink_runtime](https://github.com/Jianqoq/tileink_runtime) 和 [tileink_viewer](https://github.com/Jianqoq/tileink_viewer) 与 `tileink` 并排检出。游戏模型保存在本地。以下命令从 `tileink` 根目录运行。

Cloudstep 共用一份 `game.tkproject`、启动场景和 Bevy 游戏插件。Bevy 负责实体、输入、资产与动画。Tileink 负责 3D、Canvas 界面合成和呈现。Studio 的桌面控件使用 gfx_ui 和 shadcn。

在仓库根目录选择一条命令，第一条打开编辑器，第二条启动独立游戏。

```powershell
cargo run --release --manifest-path ../tileink_runtime/games/cloudstep/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path ../tileink_runtime/games/cloudstep/Cargo.toml --features desktop --bin game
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
- 在 Render 中分别调整视口的抗锯齿和效果。在 Sky 和 Water 中分别控制天空与水面。景深和雾默认关闭。
- 游戏 UI 的 Action 菜单显示项目已注册的事件。在 `GameProject::register` 中用 `Components::register_ui_action` 注册动作，然后在 Bevy 系统中读取 `UiClick`。Canvas 合成后的屏幕界面不参与 3D 景深。

## 分区、材质与性能

将层级、属性和资源面板拖到停靠目标上，或在工作区内浮动。通过视口上方的波形按钮打开 Profiler。选择 Scene 或 Game 并冻结一帧，再查看 CPU 录制与 GPU 执行时间、绘制数量和附件占用。

用 **File → Import model…** 载入另一个 `.tkscene`，或给空实体添加 **WorldCell** 让游戏按距离加载子场景。分区文件和它的资源放入项目资产目录。分区不能嵌套，卸载时不会保存临时状态。

在同一个锚点添加 **CellLod** 可以按距离切换资源。`scene` 指向可选的远景代理场景，留空时只降低纹理分辨率。`range` 从分区边界向外量，`texture_limit` 限制远景纹理的最长边。新层在后台解码，成功后替换旧层。需要保留的交互状态请放在锚点上。

在 **Material** 中编辑节点或输入受限的片元表达式。每张图最多 24 条指令。

网格直接显示材质基础色。在 **Render → Sky** 设置天空背景，在 **Render → Water** 调整波浪、泡沫和吸收。天空和水面可以分别开关。

在 DX12 和 Vulkan 上，调高 **LOD error (px)** 可让大型静态不透明模型按屏幕误差选择网格簇层级。建议先对比 0 与 1 px。每一层都会按共享边重新分组，简化时考虑法线、切线、顶点色和四组 UV。阈值估算几何与属性变化，不能保证每个像素的颜色都相同。共享细节页就绪前会保留粗网格，快速转镜时可能短暂看到较粗的轮廓。各层级共享原始顶点，只为细节页额外加载索引。调试时可在 `SceneStats` 中比较候选簇数 `meshlets` 和每个通道的间接绘制命令数 `meshlet_commands`。

**Render → GPU diagnostics…** 可切换场景视口的诊断画面。点 **Lit** 返回正常渲染。诊断显示不写入场景文件。DX12 和 Vulkan 的几何诊断临时使用单采样和流式几何，LOD 误差为零时按 1 像素预览。普通索引模式下，首次预览需要另建一份几何数据。灰色表示该表面没有参加流式可见性计算，例如透明表面或骨骼变形。

| 视图 | 读图方法 |
| --- | --- |
| Meshlets | 用不同颜色区分当前可见三角形所属的网格簇，同一簇的颜色不随物理槽位变化 |
| LOD | 蓝色是最细层，红色表示相差六层或更多 |
| Pages | 橙色是固定根页，青色是可替换的已驻留子页。未命中的页不绘制，屏幕显示实际参与绘制的父级 |
| Overdraw | 在深度测试前统计每个像素覆盖的三角形，蓝色为一次，红色为六次或更多。不含透明等其他通道 |
| Material cost | 按贴图槽和材质图指令估算，蓝色较少，红色较多。实际 GPU 时间请查 Profiler |

需要测试 GPU 全层级选择时，用 `cargo run --release --manifest-path ../tileink_viewer/Cargo.toml --features streamed-geometry` 启动 Studio。在 DX12 或 Vulkan 上打开至少有 8192 个三角形的静态不透明图元，关闭 MSAA，设置正的 **LOD error (px)**。检查 `SceneStats.streamed_instances` 确认生效。GPU 从根页开始逐层选择细节，通过计算着色器确定每个像素可见的三角形，再读取材质属性。相机可见性通道无需常驻原始顶点和索引，但每个网格最多另配 160 MiB 子页，根页、可见性缓冲和临时精确网格需单独计入。透明、蒙皮或 MSAA 等路径仍可能用到原始网格。此模式默认关闭，实际收益随视角、硬件和场景而变。

渲染器可用 `Mesh::streamed_on_disk` 将精确几何和细节页暂存到磁盘。子页异步读取时继续绘制常驻父页。第一次需要精确几何的通道可能等待读盘。每个视口最多保留 256 MiB 常用精确网格，独立于子页预算。

Profiler 中的 `Visibility + depth` 或其他 `Visibility + …` 行包含几何可见性计算和紧接着的相机通道。两者共用一次提交，比较旧录制时请合计旧的两行。多个实例共享一个网格的分页请求位图，并合并到同一组计算调度，各实例仍按自己的变换选择细节。超过存储或调度上限时自动拆分。原生应用可通过 `NativeContext::set_geometry_page_budget` 调整跨网格的子页预算，默认取几何池的剩余额度（初始 2048 MiB），不含根页和等待 GPU 完成的旧分配。如果只容纳根页或已经载入全部页，该网格就无需回读请求。

进入 **Render → Output → Sampling…**，选择 Scene 或 Game。**Custom** 提供原生 FSR、DLAA、MSAA、SSAA 和关闭。可用选项由设备和本地运行库决定。原生 FSR 和 DLAA 在输出分辨率下重建画面。

在 **Render → Output → Sampling…** 选择原生抗锯齿或 FSR、DLSS 超分辨率。可用选项取决于设备和已安装的运行库。

Cloudstep 标题页按 **1** 或 **2** 选择路线。第二关 Moonrise 在起跳后按 **Shift** 冲刺，按 **E** 发出脉冲。下次启动可从已保存的岛屿继续。

## 山谷项目与可视化创作

在仓库根目录执行以下命令。第一条打开包含项目组件的 Studio，第二条直接启动游戏。

```powershell
cargo run --release --manifest-path ../tileink_runtime/games/windglass/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path ../tileink_runtime/games/windglass/Cargo.toml --features desktop --bin game
```

点击 **Play** 并把焦点放在 Game。按 **E** 与 Mira 交谈，沿沙路寻找三座风铃塔，靠近后按 **E** 点亮，再回营交付。**WASD** 移动，**Shift** 奔跑，空格跳跃，按住鼠标右键旋转相机，滚轮缩放，**R** 重开。

- 拖动面板标题到中心合为标签页，到边缘拆分。点标题栏右端的箭头可移到独立窗口。DX12 和 Vulkan 在后台预热材质图。编译过程中编辑器先显示基础材质。
- 选择 **Add → Terrain**，在 Transform 下导入灰度高度图，或用笔刷雕刻、混合地表和散布树木。松开鼠标提交一次可撤销的笔画。分区单独保留网格和纹理，默认 512 MiB 预算只估算流送资源。
- 选中角色的腿并打开 **Animator**。拖动状态之间的连线，按播放位置添加事件，调整一维混合阈值。在 **Lantern arm → TwoBoneIk** 下打开 **Skeleton** 检查手臂的目标点和弯曲方向。
- 风铃塔的 **ParticleEmitter** 允许调整速度、拖尾、颜色、半径和透明度曲线。游戏在交互后开启发射器。每个视图最多 32 个发射器，每个最多 128 个粒子。
- 选中未旋转、未缩放的地形，点击 **Bake navigation**。在右侧地图点选起点和终点。运行时 **Walker** 会绕过 **Obstacle**，工具栏的 **AI** 切换查看各角色的行为树记录。当前网格按地形表面寻路，不支持同一位置有多层可行走楼板。

## 在 Breakwater 群岛试航

```powershell
cargo run --locked --release --manifest-path ../tileink_runtime/games/breakwater/Cargo.toml --features editor --bin editor
cargo run --locked --release --manifest-path ../tileink_runtime/games/breakwater/Cargo.toml --features desktop --bin game
```

在 Studio 里点击 Play，聚焦 Game 视口。用 W、S 控制前进和倒车，A、D 转向。49 座岛屿之间有 6 艘渡船往返。选中 Launch 可调整 Pilot 的航速。暂停会同时冻结船只和天气时钟。岛屿使用圆形浅水区限制靠岸，船体起伏由程序驱动。

在码头附近按 **E** 登岸，W、S 前后移动，A、D 转向。到灯塔前按 E 点灯，回到码头按 E 登船。T 切换 12 小时，B 切换天气。按 G 打开画质菜单，方向键选择和调整选项，Enter 应用，Esc 取消。画质菜单只显示设备可用的重建选项。128–1024 MiB 预算仅用于分区资源。

在 Profiler 中冻结一帧，切换到 **Resources** 查看各通道使用的资源及上一次写入它们的通道。**GPU max** 标出计时最长的通道。临时资源和上传量按绑定大小统计，重复使用的内存可能出现多次，不能相加当作实际显存占用。

场景天气控制昼夜、云量、风和雾。开启异步天空后，设备可同时更新天空和水体模拟。

## 用 Rust 窗口漫游 Blender 场景

在 Windows 的 [tileink_demo](https://github.com/Jianqoq/tileink_demo) 中按 **F12 → Rendering → Scene → Open scene**，直接选择本机可信的 `.blend` 或 `scene.json`。也可用 **Add folder** 添加文件夹。选择工程后，Demo 在后台启动本机 Blender，禁用脚本自动运行，按渲染可见性和最终修改器导入保存时的当前帧。请设置居中的透视相机并提前烘焙模拟。可以自由移动相机，几何和流体停留在导入的姿态。

在 Demo 的 **F12 → Rendering → Reference** 启用 **Progressive** 后，停下相机即可逐步生成参考图。点击 **Select region** 拖框，拖动 **Wipe** 分界或切换 **Error heatmap** 检查差异。用 **Noise heatmap** 或 **Confidence** 判断参考图是否稳定，点选 **Pixel Inspector** 可查看并导出单像素数据。详见[交互式参考渲染](../architecture/sampling.md#交互式-reference)。

Demo 会查找 Windows 文件关联和常用安装目录。也可以把 `TILEINK_BLENDER` 设为 `blender.exe` 的绝对路径，把 `TILEINK_BLENDER_EXPORTER` 设为 `scripts/blender/export_player.py` 的绝对路径。大型工程需要数 GiB 临时空间。仅转换桥接支持的材质节点。相机射线单独使用天空时，导入器使用照明分支作为背景。

本地静态导入支持为无 UV 的规则四边形网格烘焙程序底色。部分不支持的调色节点下也可以保留唯一的 UV 底色贴图。烘焙只在 Blender 导入时执行，额外贴图会增加载入时间和显存用量。已有场景包需要重新导出。导出命令加上 `--no-static-materials` 可使用原来的材质转换方式。

经常打开的场景可以先导出到空目录，之后无需启动 Blender。保留 `scene.json` 同目录中的网格和贴图。

```powershell
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec "D:/Scenes/Demo.blend" --python-exit-code 1 -P scripts/blender/export_player.py -- target/scene-player/Demo --render-graph
cargo run --release --manifest-path ../tileink_demo/Cargo.toml -- target/scene-player/Demo
```

将私有仓库 `tileink_demo` 也检出到同级目录。省略场景路径后，在空画面点击选择本地文件，或按 F12 添加文件夹。默认使用 DX12、全路径追踪、1 SPP 和六次反弹，Vulkan 构建加上 `--no-default-features --features vulkan`。配置本地 RR 桥接后，可以在场景路径后加 `--rr` 启用 RR F。按住鼠标右键转向，WASD 移动，Q/E 升降，Home 回到初始机位。

在播放器中按 **F12** 打开或关闭设置面板。用鼠标在 **Rendering** 页调整重建模式、每像素样本数、反弹上限、光照像素比例、路径轮盘、缓存、Reflex 和提前提交。**Save PNG** 只保存场景画面。Blender 自身的 F12 渲染键保持不变。

**3D GPU** 取最近采样的场景 GPU 平均耗时换算帧率，包含重建和显示变换，排除面板绘制与呈现。**Presented** 按实际呈现调用间隔统计，包含界面与等待。**Tuning & timing** 页提供分阶段 GPU 耗时、P95、曝光和缓存参数。在 **Tuning & timing** 中用 **Sample interval** 调整采样间隔。可独立固定两个帧率，关闭面板后仍在左上角显示。**Run benchmark** 连续计时 30 帧，另有 30 帧预热。仅切换面板不会重置 RR 历史。

可在启动时指定 `--reflex` 或 `--reflex-boost`。默认关闭，驱动不支持时继续关闭。Boost 可能增加功耗。

如果 Blender 场景保留了 glTF 导入后的 UV、模型和材质名，可在导出命令后加 `--rtxpt-scene "D:/Assets/demo.scene.json"`。在材质上设置 `RTXPTModel`，改过名的材质还要填写原名 `RTXPTMaterial`。导出器优先读取场景专用材质，再查同级 `Materials` 库。匹配的材质使用原始 BC7 贴图层级和正面发光，未匹配的沿用 Blender 材质。匹配的 SampleGame 集合保留初始姿态、灯光开关、半径和聚光衰减。播放器循环播放阶跃式自发光关键帧，物体和解析灯的控制器保持初始状态。

实时 Path + RR 使用 NEE-AT 时，单独改变网格灯的发光颜色或强度会更新当前照明，并保留相机历史。灯光开关时，未变化的灯按实例和三角形继续使用选灯反馈。切换镜头或改动表面材质时仍会重置。

播放器和 Blender 渲染进程按光线在表面覆盖的范围选择切线空间法线贴图层级，层内使用双线性过滤。近景保留原始分辨率。光照和 RR 引导使用同一份过滤后的法线，已有导出场景无需重新导出。

## 在 Blender 使用 Tileink

Image Texture 的 Color 输出可直接连接到 Principled 的 Emission Color 或 Emission 节点的 Color。使用默认 UV、平面投影和重复寻址，强度乘在线性颜色上。带发光贴图的网格也参与直接光采样。采样点与光线命中点都按实际 UV 读取发光颜色。

在 Windows 仓库根目录运行 `./scripts/ps1/build_blender.ps1 -Blender "F:/Blender/blender.exe"`，按本机安装位置调整路径。在 Blender 偏好设置中从磁盘安装 `target/blender/tileink-windows-x64.zip`，将渲染引擎切换为 Tileink。选择 DX12 或 Vulkan，使用透视视口的渲染模式预览，或用 F12 输出全帧。当前支持居中的透视相机、方形像素和部分 Principled BSDF 输入。

Blender 运行生成器、修改器和模拟。Tileink 从依赖图读取求值后的网格与实例，包括 Geometry Nodes、Ocean、布料和刚体的几何结果。多个集合实例可以共用同一份网格。Studio 内的海洋和船体物理模拟独立运行。

超大动态网格会在材质槽内分批上传。每批最多 1,398,101 个三角形，固定簇和手动指定的簇保持完整。分批保留全部三角形、法线和 UV。顶点对应关系稳定时，各批次的姿态标识会跨帧复用。总显存需求仍取决于完整场景。

制作树叶时，可将同一张贴图的颜色接入 Principled BSDF 的基础色，将 Alpha 通过数学节点 Round 接入 Alpha，按 0.5 裁出轮廓。启用 Thin Wall 后，桥接将次表面权重映射到薄片漫透射。两项可以独立控制。直接连接 Alpha 时，首个可见表面仍按光追的阈值判定（默认 0.5），阴影按连续透明度衰减。相机尚不逐层混合半透明表面的颜色。阴影、反射、折射和间接光继续用光追计算。

Studio 的场景和游戏相机开启 Path 后，可在 **Ray geometry** 选择 Tileink 或 RTX Mega Geometry。Blender 扩展 0.1.5 也提供同一选项。默认保留 Tileink。RTX 模式需要支持簇加速结构的 NVIDIA 设备和驱动，速度取决于场景。切换模式会重建光追结构并重新开始降噪历史。

**Top level** 单独选择实例的顶层加速结构，Blender 扩展从 0.1.7 起也提供此选项。默认使用 **TLAS**。对于实例很多且每帧只有部分区域在动的场景，可在支持的设备上试用 **PTLAS**。设备不支持时会提示错误。切换后需要重建并重新积累历史。两种结构使用相同的几何和动画。PTLAS 不会合并枝条运动或停止远景动画。

**Geometry detail** 可在两种光追模式下独立设置，Blender 扩展从 0.1.6 起也提供这项选择。默认的 **Original (no LOD)** 为相机、阴影、反射和间接光保留原始几何，适合制作参考图。**Continuous LOD** 根据投影误差选择细节。**LOD error (px)** 设为零恢复原始几何。Blender 0.1.8 新建场景的连续 LOD 误差默认是 1 像素。**Idle LOD cache (MiB)** 默认 64，仅控制空闲几何页和对应的静态光追加速结构。设为零会释放空闲页。

Blender 0.1.8 在 **Render Properties → Tileink** 下提供 **Tileink Mega Geometry**。启用 RTX 或连续 LOD 后可见，选项随模式显示。自动分簇默认每簇最多 128 个三角形和 128 个顶点。连续 LOD 默认以 32 簇为一组，空间树的节点宽度为 8。**CLAS pool** 和 **Geometry pool** 各为 2048 MiB，按需分配。减小预算会优先释放闲置资源，正在使用的内容可超过预算。修改预算不重置 RR 历史。

Blender 选择 RTX 后，可通过 **Cluster source** 指定分组。默认读取求值后网格上的整数面属性 `tileink_cluster`。同一材质槽内相同的非负编号归到同一簇，未标注的网格自动按空间分组。也可选择 **Automatic** 忽略属性，或选择 **Fixed size** 按连续三角形分组。分组保留原始三角形和光追效果，不会自动降低远景精度。

原生分辨率的 DLSS RR 需要本地运行库。Off 直接输出未降噪的图像。视口还需要导出场景和回读图像，帧率与原生渲染有差异。

在 Blender 中选择 **Samples → 1**、**Bounces → 2 或更高** 和 **Lighting pixels → 100%**。**ORCA** 和 **SHaRC** 是独立的实验性开关，默认均关闭。**ORCA seed pixels** 手动指定完整采样的种子像素比例，初始值为 6.25%。**ORCA cell size** 决定最细网格在场景中的边长，初始值为 0.0625。两项都不会随帧率自动调整。

以 1080p 为例，6.25% 选出 129,600 个种子像素。所有像素仍独立追踪相机光线。满足材质条件的次级命中可以复用种子的间接光，查不到就继续追踪。该选项可能损失局部间接光细节。ORCA 只复用当前帧。SHaRC 允许在连续帧之间复用世界空间间接光。两者同开时共享一批种子路径。将 ORCA 比例调为 100% 只会绕过 ORCA。需要独立路径时请关闭两个缓存，RR 仍可使用自身历史。

### RTXPT 引导

在 Blender 的 **渲染属性 → Tileink → Ray filter** 中选择 **RR · RTXPT** 或 **RR · RTXPT (F)**。升级后请重新选择滤镜，并同时更新工作进程及 ABI 5 的 `tileink_rr.dll`。

由 Tileink 追踪光线。它按 [RTXPT 的输入方式](https://github.com/NVIDIA-RTX/RTXPT/blob/303b408ab81790a5051abd7573830b7a4112eb8e/Rtxpt/Sample.cpp#L3712-L3776) 将主表面、反射和透射信息合成一套引导，每帧调用一次 RR。命中距离只在着色器内计算，输出不做亮度残差修正或阳光回填。Path 在多个采样下也使用一个抖动的引导位置。

在 Path 模式下使用 RR 时，每个相机样本只沿一条光路计算玻璃的光照。RR 仍会分别追踪反射和透射方向，获取重建所需的位置和材质信息。材质的分层设置只影响引导。在 1 SPP 下，深色内饰和玻璃倒影可能出现噪声或串色。需要更稳定的细节时可提高 SPP。

## 无窗口测试

用 `studio.game_app()` 构建可直接调用 `App::update` 的游戏。添加宿主插件时用 `studio.game_app_with` 在初始化结束前配置。两者都保留当前未保存的编辑，首次更新才运行 Startup。桌面游戏由窗口运行器完成初始化。

## 时域重建与海岸场景

在 Windows 上运行 `./scripts/ps1/install_fsr.ps1 -InstallDir target` 安装 FSR。需要 DLSS 超分辨率时，先阅读 DLSS SDK 许可并安装 Vulkan 头文件，再运行 `./scripts/ps1/build_reconstruction.ps1 -AcceptDlssLicense -InstallDir target`。

在 Studio 打开 `../tileink_runtime/games/headland/game.tkproject`，用 W、S 前进或后退，A、D 转向，左 Shift 跑动，E 激活三座灯塔。T 切换昼夜，B 改变天气。树林和海岸扫描模型按角色位置流送。项目中的相机、区块和角色行为由 Headland 插件注册。

在 **Scene effects** 或 **Game effects** 中调节 **Fog density**。天气系统会取视口浓度和天气浓度中的较大值。Headland 的天气会给出 0.006 到 0.027 的浓度，单独把视口滑块降为零仍可能有雾。

**Fog quality** 控制体积雾网格分辨率。将 `effects.volume_range` 设为正值即可启用网格。解析雾不依赖网格。

## 海面和近岸交互

在 **Render → Water** 中打开 **Ocean surface**。默认使用 FFT 海浪。**Wave trains (experimental)** 会改用局部叠加的波列，相同的风速和时间会得到不同的波形。**Contact spray** 控制水花粒子，关闭后仍会计算泡沫和船体对水面的影响。

在 Breakwater 中按 W 靠岸，按 E 系泊后按空格进入码头旁的浅水。按 W 或 S 走动，再按空格回到码头。换船时请在项目里调整船体接触点和船尾位置。换岸线时需要提供海床形状，单独导入模型不会自动生成海床和浮力。
