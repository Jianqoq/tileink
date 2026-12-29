# Tileink 渲染引擎架构与开发路线图

## 项目长期目标

**Tileink 的 3D 渲染器同等重视高质量离线渲染和实时游戏渲染。** 两种用途都可以与高质量 2D 绘制和合成共用 GPU 基础设施，应用也可以按需独立使用各项能力。

- **高质量离线渲染**关注光照与材质的准确性、细节保留，以及达到目标画质所需的时间和显存。
- **实时游戏渲染**关注动态场景中的画质、帧时间、帧稳定性和显存占用。

**建议的架构方向**　让创作者用同一份场景和资产完成离线出图与游戏渲染。两种模式共享渲染核心和材质定义，按各自的质量与时间预算选择算法。Blender 及其插件可用于内容制作，Tileink 读取生成的场景数据，游戏运行时保持独立。

**游戏接入**　[Lumenfold 与 Minecraft Java 版](docs/native/minecraft-plan.md)已验证宿主 Vulkan 设备、区段增量和原版 HUD 合成。实体光追及本机 Paper 生存流程仍需验证。

## 0.2 至 1.0 阶段记录

**状态**　本次交付范围为 0.2 至 1.0。功能已实现，Windows DX12 与 Vulkan 已实测。平台验证边界见第 5.1 节。版本号用于规划，尚未发布新版本。

**后续研究**　1.x 不在本次交付范围内，算法选型与验证另行安排。

**该阶段的 3D 基线**　使用无光照基础色、深度与透明合成。保留水体模拟、天空、云和雾。Studio 和游戏运行时共用这条路径。重新引入光影前，先以独立场景验证每一步。

**代码基线**　`0.1.2`，仓库提交 `93529ce4`

**阶段目标**　让同一套 GPU 基础设施支持高质量 2D、实时 3D 和两者的组合，应用可以只使用其中一部分。

Tileink 的职责从接收绘制命令、渲染场景和 GPU 资源开始，到交付图像、纹理或宿主目标及其同步信息结束。GUI 框架、CAD、设计工具、模型查看器和游戏引擎都可以作为宿主。

第一项可以独立交付的能力是**让 Canvas 直接采样同一设备上的 GPU 纹理**。宿主可以先用自己的 3D 渲染器生成画面，再由 Tileink 完成裁剪、滤镜、文字和合成。这个用例可以先验证资源共享的设计，随后接入 Tileink 自己的 3D 管线。

## 下一阶段　Bevy 场景编辑器与独立渲染后端

以下保留项目的实现记录。Tileink 仓库维护 2D 和 3D 渲染器。[Bevy 适配](https://github.com/Jianqoq/bevy_tileink)、[Studio](https://github.com/Jianqoq/tileink_viewer)、[运行时与游戏](https://github.com/Jianqoq/tileink_runtime)和[独立演示与性能测试](https://github.com/Jianqoq/tileink_demo)分别维护在私有仓库中。

**已接入**　[Tileink Studio](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md) 从独立 Viewer 演进为 Bevy 场景编辑器。gfx_ui 和 Shadcn 负责原生窗口、自定义标题栏与控件。Bevy App、ECS 和 TransformPlugin 维护实体、父子关系与变换。Tileink 在同一设备上绘制 3D、合成界面并呈现。原有直接打开模型的方式保留，核心 crate 不依赖 Bevy 或编辑器。

**运行时**　[bevy_tileink](https://github.com/Jianqoq/bevy_tileink/blob/main/README.md) 提供独立后端。[tileink_runtime](https://github.com/Jianqoq/tileink_runtime/blob/main/README.md) 让编辑器预览和独立游戏使用同一份场景、反射组件与 Bevy 调度。游戏窗口由 Bevy Winit 驱动。Tileink 负责 GPU 资源、绘制、合成和呈现。

| 顺序 | 交付内容 | 验收依据 |
| --- | --- | --- |
| P0 已实施 | 审查原生资源生命周期、失败回收和纹理反馈。缓存管线与 Metal 着色器库，按连续实例合批，按需运行辅助通道。Viewer 固定远程依赖 | [审查与实测](docs/native/audits/studio-integration.md)。Windows 验证 DX12 和 Vulkan。Metal 真机后续单独验证 |
| P0 编辑器首版 | 场景树与视口拾取联动，支持局部变换、共享材质、复制与删除子树、撤销重做、保存和重开 `.tkscene` | [场景测试](https://github.com/Jianqoq/tileink_viewer/blob/main/tests/editor.rs) 检查 ECS 传播、资产引用与无效文件。窗口测试覆盖拾取、编辑、缩放和 AA 切换 |
| P0 已实施 | 独立适配 crate `bevy_tileink`。从 [native_window](examples/native_window) 提取同设备的呈现逻辑。Bevy 负责窗口事件，Tileink 负责图像获取、提交、呈现与重建 | 关闭默认绘制路径及其依赖的渲染插件。单窗口、单相机、一个旋转网格和 Canvas 叠加。验证缩放、最小化、恢复、重建与关闭，主循环无需 CPU 像素回读 |
| P0 已实施 | [复审与架构调整](docs/native/audits/bevy-runtime.md)。按实体代际提取变换、层级可见性、灯光和模型实例，跟踪 Bevy 资产更新 | [提取测试](https://github.com/Jianqoq/bevy_tileink/blob/main/tests/extraction.rs) 验证父子变换、删除与 ID 复用。桌面示例验证最小化、材质变更和恢复 |
| P0 已实施 | 编辑器与独立游戏共用场景入口，支持 Play、Pause、Step、Resume、Stop。设置页管理外观、视口、预览帧率及快捷键 | [运行时](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/game.rs) 和[播放测试](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/playback.rs) 验证场景一致性、固定步、停止隔离及重做历史 |
| P0 已实施 | 工程、输入、资源热重载和 Scene / Game 双视口 | [工程运行时](https://github.com/Jianqoq/tileink_runtime/blob/main/README.md)共用模拟和静态 GPU 资源，每个视口独立维护相机、分辨率、AA 与历史 |
| P0 已实施 | [架构复审](docs/native/audits/studio-projects.md)、Bevy 原生组件、场景创建与层级、可信工程的 Rust 自动重编译与会话恢复 | [组件测试](https://github.com/Jianqoq/bevy_tileink/blob/main/tests/native.rs)、[创建与恢复测试](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/creation.rs)覆盖原生网格、材质、相机、灯光、撤销及未保存文档 |
| 3D 基线 | 无光照材质、天空、雾和水体 | [材质与背景隔离测试](tests/surface_materials.rs) |
| P1 已实施 | 窗内停靠与浮动布局、预制体、动画预览、构建日志与终端、独立游戏目录导出 | [工作流和限制](docs/native/studio-projects.zh-CN.md)。预制体同步同一结构的值，发行目录包含启动场景与工程资源 |
| P1 动画已实施 | Bevy 求值关键帧、动画图和层级。适配层提取关节世界变换、逆绑定与形态权重。Tileink GPU 计算蒙皮矩阵，先做 Morph 再蒙皮，颜色、深度和运动通道共用变形结果 | [动画测试](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/animation.rs)与 [GPU 回读测试](src/native/scene3d/lifetime_tests.rs)。Windows DX12 与 Vulkan 已验证 |
| P0 已实施 | [本轮架构复审](docs/native/audits/studio-game.md)、柔和浮层阴影与第三人称游戏 [Cloudstep](https://github.com/Jianqoq/tileink_runtime/blob/main/games/cloudstep/README.md) | Studio 和独立宿主共用关卡、输入与 Canvas HUD。自动回放覆盖通关、掉落重生与重新开始 |
| P0 已实施 | Draco、Meshopt、Basis Universal 与 RGBA8 KTX2 导入，异步请求、依赖校验和共享模型缓存 | [压缩与缓存测试](https://github.com/Jianqoq/bevy_tileink/blob/main/tests/compression.rs)。已支持 BC1–BC7、ETC2、EAC 和 ASTC LDR 原生块采样、保留源 mip、按设备能力选择 Basis 转码格式。[限制与回退](https://github.com/Jianqoq/bevy_tileink/blob/main/README.md) |
| P0 已实施 | 实例合批、逐通道视锥剔除、静态模型最多三级简化、DX12 和 Vulkan 上的大批量间接绘制 | [可见性回读测试](tests/scene_scale.rs)。GPU 生成可见实例和绘制参数，大批量不透明场景由 GPU 选择 LOD，CPU 负责网格绑定。小场景及 Metal 使用直接绘制 |
| P0 已实施 | [资源与间接绘制审查](docs/native/audits/studio-resources.md)、Canvas 游戏 UI 和可视化编辑、1 万到 10 万实例压力测试 | [交互与编辑测试](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/ui.rs)、[分项耗时与显存](docs/native/audits/scene-stress.md) |
| P1 已实施 | 每视口独立控制 Bloom、景深、运动模糊和体积雾 | [处理顺序与限制](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md#viewport-effects)、[像素回读测试](tests/core_materials.rs) |
| P1 已实施 | Avian 碰撞体、刚体与角色控制，局部变换时间轴和状态切换，缩略图、多选、搜索与拖放材质 | [物理](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/physics.rs)、[关键帧与混合](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/timeline.rs)、[批量操作](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/batch.rs) |
| P2 已实施 | [Cloudstep](https://github.com/Jianqoq/tileink_runtime/blob/main/games/cloudstep/README.md) 第三人称游戏 | [真实输入回放](https://github.com/Jianqoq/tileink_runtime/blob/main/games/cloudstep/tests/game.rs)覆盖移动、脉冲战斗、受伤重试、暂停与通关。守卫使用物理查询与关键帧动画，游戏共用 Canvas 菜单和合成音效 |
| P0 性能 | [内置 Profiler](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md#profiler)、持久化绘制与增量上传、GPU LOD、当前帧 Hi-Z、批量姿态与动画 LOD | [双后端测量和回退边界](docs/native/audits/studio-production.md#measurements) |
| P0 审查 | [热重载与历史、输入、动画缓存、角色控制和视口隔离](docs/native/audits/studio-production.md) | [重载](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/reload.rs)、[视口](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/views.rs)和[变换操作](https://github.com/Jianqoq/tileink_viewer/blob/main/tests/gizmo.rs)回归测试 |
| P1 工作区 | 三面板停靠、调整尺寸、层级树折叠与右键菜单、资源缩略图网格、[可视化材质图](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md#material-graph) | 节点编辑和自定义片元表达式共享 24 条指令的有界程序，接入预览、存档和游戏执行 |
| P1 场景 | 异步叠加场景、嵌套预制体、按相机或角色加载世界分区 | [场景合并](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/layers.rs)、[分区与卸载](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/partition.rs)、[预制体](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/prefab.rs) |
| P2 游戏 | [Cloudstep 第二关 Moonrise](https://github.com/Jianqoq/tileink_runtime/blob/main/games/cloudstep/README.md)，加入冲刺、俯冲守卫、粒子、配乐和存档 | [按键回放](https://github.com/Jianqoq/tileink_runtime/blob/main/games/cloudstep/tests/game.rs)从第二座收集岛中断并读档，随后完成全部目标和终点 |
| P0 已实施 | [8,227 行复审与依赖修复](docs/native/audits/studio-open-world.md)、材质图异步预热和磁盘缓存、分区独立驻留与预算、嵌套拆分与独立面板窗口 | DX12 和 Vulkan 空应用缓存时，材质图交互分别为 385 和 344 ms。最终着色仍需等待编译完成。多显示器迁移与 Metal 真机待验 |
| P1 已实施 | [地形编辑与分块 LOD](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md#terrain)、[状态机、混合树、事件与 IK](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md#animation-and-physics)、[GPU 粒子和导航](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md#particles-and-navigation) | [动态避障与行为跟踪](https://github.com/Jianqoq/tileink_runtime/blob/main/tests/navigation.rs)。适用于单层地形、直线拖尾和一维动画混合 |
| P2 已实施 | [Windglass](https://github.com/Jianqoq/tileink_runtime/blob/main/games/windglass/README.md) 开放山谷、向导、角色动画、探索与任务 | [按键通关回放](https://github.com/Jianqoq/tileink_runtime/blob/main/games/windglass/tests/quest.rs)覆盖非顺序激活、重复交互、交付、暂停与重开 |
| 编辑器已实施 | [Bevy 自定义组件反射](https://github.com/Jianqoq/tileink_viewer/blob/main/tests/inspector.rs)、[三轴操作](https://github.com/Jianqoq/tileink_viewer/blob/main/tests/gizmo.rs)与[多资源场景](https://github.com/Jianqoq/tileink_viewer/blob/main/tests/multi_asset.rs)。文件菜单统一管理打开、导入、保存和另存为 | 自定义数据组件按类型注册。局部手柄支持非等比父变换。工程按源文件区分同名资源，重复实例共用网格和贴图 |

**职责边界**　不在 Tileink 核心重复实现 ECS、游戏对象、通用资源服务器、动画状态机或编辑器交互。编辑器当前用 gfx_ui 驱动窗口，通用游戏宿主另由 Bevy 驱动。使用 Tileink 自己的 SurfaceMaterial，按组件提取 Bevy 网格、透视相机。保留 Tileink 现有的宿主自管输出契约，Bevy 后端由适配层统一管理呈现，同一窗口只能有一个呈现者。

**接口依据**　Bevy 的[默认渲染模块](https://docs.rs/bevy/latest/bevy/render/index.html)使用 wgpu。后端接入以 [窗口句柄](https://docs.rs/bevy/latest/bevy/window/struct.RawHandleWrapper.html)、[资产系统](https://docs.rs/bevy/latest/bevy/asset/index.html)、[动画图](https://docs.rs/bevy/latest/bevy/animation/graph/struct.AnimationGraph.html)、[关节与逆绑定矩阵](https://docs.rs/bevy/latest/bevy/mesh/skinning/struct.SkinnedMesh.html)和[形态权重](https://docs.rs/bevy/latest/bevy/mesh/morph/struct.MorphWeights.html)为数据边界。集成时固定实际验证的 Bevy 版本。

游戏 UI 已接入组件编辑与播放，见[工程指南](docs/native/studio-projects.zh-CN.md)。[大场景压测](docs/native/audits/scene-stress.md)覆盖双后端 1 万、5 万和 10 万实例，分开记录复杂材质、角色姿势、提交和显存。

## 1. 当前能力与缺口

| 领域 | 当前基础 | 接下来要补齐的能力 |
| --- | --- | --- |
| 2D | `Canvas` 即时记录、`RetainedScene` 事务更新、路径、文字、SVG、图层和滤镜 | 在新增 GPU 输入时继续保证局部重绘、缓存和绘制顺序正确 |
| GPU 后端 | 原生 DX12、Vulkan、Metal，构建时三选一。支持原生上下文和目标纹理互操作 | 明确设备能力、纹理用途、图形管线和深度附件 |
| GPU 计算 | `ShaderPipeline` 描述计算资源和有序 Pass，`NativeShaderBatch` 支持导入 GPU 纹理 | 在多个管线之间声明读写依赖，协调图形、计算和复制工作 |
| 图像输入与输出 | `NativeRenderer` 可以输出到宿主目标，`insert_image` 接收 CPU 侧的 `Image` | 让普通 Canvas 图像绘制也能引用 GPU 纹理，并跟踪内容更新 |
| 性能观测 | `FrameProfile` 记录 CPU 侧的准备、编码和提交等耗时，增量统计记录重绘工作量 | 单独测量 GPU 各阶段耗时、资源峰值和跨管线复制量 |

**目标纹理、计算资源、画布图像是三个不同的接口。** 现有纹理导入能力能支撑前两种用法。第三种用法还需要定义采样、颜色、内容版本和失效范围。向已有画面绘制 UI 时，也要明确选择覆盖还是混合，不能假设输出接口会保留底图。

现有实现可查阅 [原生输出契约](NATIVE_API_CONTRACT.md)、[增量场景](RETAINED_SCENE.md) 和 [Shader 管线](docs/native/shader-pipelines.md)。下文的模块名、接口名及版本安排均为建议。

## 2. 总体架构

2D 按绘制顺序、覆盖率和图层关系组织工作。3D 按视图、几何可见性、深度和材质组织工作。两条管线独立生成渲染任务，通过纹理交换结果，共享资源管理、执行调度和提交机制。

```mermaid
flowchart TD
    Host["宿主应用"] --> API["Tileink 公开接口"]
    API --> Two["2D 渲染器"]
    API --> Three["3D 渲染器"]
    API --> Mix["合成器"]
    Two --> Graph["渲染图"]
    Three --> Graph
    Mix --> Graph
    Graph --> GPU["GPU 资源、命令与同步"]
    GPU --> DX["DX12"]
    GPU --> VK["Vulkan"]
    GPU --> MT["Metal"]
```

### 2.1 模块与依赖

先按职责划分内部模块。只有当依赖方向稳定、需要独立编译或存在独立使用者时，再把相应模块拆为 crate。

| 建议模块 | 主要职责 | 引入时机 |
| --- | --- | --- |
| `tileink` | 公开入口、功能选择、错误与提交结果 | 沿用现有入口 |
| `tileink-gpu` | 设备、队列、缓冲区、纹理、管线、命令、同步和能力查询 | 先从现有运行时整理 |
| `tileink-graph` | Pass 依赖、资源状态、临时资源生命周期、执行计划 | 两条管线需要共享资源时 |
| `tileink-2d` | Canvas、RetainedScene、文字、SVG、分块光栅化和滤镜 | 保留现有 2D 语义 |
| `tileink-compositor` | 纹理采样、图层顺序、颜色转换、透明度与输出 | 优先验证 GPU 纹理输入 |
| `tileink-3d` | 视图、实例、可见性、深度、材质与后处理 | 基础图形管线可用后 |
| `tileink-shader` | 着色器编译、反射、绑定验证和缓存 | 按需扩展已有工具链 |
| `tileink-tools` | 帧分析、调试视图、离线渲染资产处理 | 随各阶段交付 |
| `tileink-geometry` | 网格处理、LOD、Meshlet 和虚拟几何体 | 大场景测量证明有需求后 |
| `tileink-lighting` | 阴影、反射、全局光照和降噪 | 从基础光照逐步扩展 |

依赖规则如下。

- GPU 层不引用 `Canvas`、`RetainedScene`、文字布局或 3D 场景对象。
- 渲染图只理解资源、访问方式和执行依赖。路径覆盖、图层融合、光照和材质算法归各渲染器所有。
- 2D 和 3D 都可以单独输出纹理，也可以通过合成器组合。只使用 2D 时不初始化 3D 管线、不分配深度缓冲、不要求设备支持光追。
- 宿主持有业务对象和世界状态。Tileink 只保留绘制所需的数据、缓存和资源引用。

### 2.2 GPU 层

以现有 `NativeContext`、`NativeTexture` 和提交凭据为起点，逐项提取可复用能力。

| 能力 | 首版范围 | 后续扩展 |
| --- | --- | --- |
| 资源 | 缓冲区、纹理、格式、用途、所属设备、生命周期 | 纹理子资源、显存预算、流式驻留 |
| 命令 | 图形、计算、复制，优先使用单队列保序 | 多队列调度、异步计算 |
| 图形管线 | 顶点和索引输入、光栅化、深度测试、混合 | 间接绘制、Mesh Shader |
| 同步 | 资源读写转换、宿主交接、提交后安全回收 | 跨队列依赖与并发执行 |
| 能力查询 | 格式支持、可用队列、资源限制、时间戳 | 可选的超分辨率功能 |

设备能力在创建时查询。调用方明确要求的能力不可用时，返回可诊断的错误。允许降级时报告实际选择的路径。后端可以保留专用实现，例如 Metal 的分块渲染优化。

### 2.3 渲染图

每个 Pass 声明它读取、写入的资源及用途。执行计划负责保序、状态转换和资源回收。以下示例展示3D 视口和独立 UI 如何合成一帧。

```mermaid
flowchart TD
    Scene["3D 场景"] --> Cull["可见性剔除"]
    Cull --> Opaque["不透明网格基础色"]
    Opaque --> Tone["后处理与色调映射"]
    Canvas["2D 场景"] --> UI["透明 UI 纹理"]
    Tone --> Composite["合成"]
    UI --> Composite
    Composite --> Target["输出到宿主目标"]
```

首版采用显式顺序和单队列，先保证正确性。仅在测量表明有收益后引入重排、显存别名或异步计算。

- **导入资源**由宿主提供。记录初始状态、允许用途和交还状态，不把它们当作临时资源回收。
- **帧内临时资源**在最后一次使用后才可复用。复用必须满足格式、尺寸、用途和 GPU 执行顺序约束。
- **跨帧持久资源**包括 2D 增量历史、缓存图层和 3D 时序历史。分别维护有效性，不能因帧结束而统一清空。
- **执行计划**按结构复用，逐帧更新资源绑定和参数。只改变文字颜色或实例矩阵时，不应无条件重新编译整张图。
- **错误处理**覆盖未初始化读取、循环依赖、非法读写别名和不匹配的设备。失败的提交不能推进历史版本。宿主输出、读回和同步等外部可见操作必须保留。

先让已有的 2D 记录过程作为整体接入，在管线之间声明依赖。只有在具体滤镜或图层需要跨管线调度时，才继续拆分内部 Pass。

## 3. 2D 与 3D 如何组合

| 使用场景 | 数据流 | 关键要求 |
| --- | --- | --- |
| 3D 画面上叠加 UI | 3D 输出颜色纹理，2D 输出透明 UI，合成器按顺序混合 | UI 未覆盖处保留底图，静态 UI 可以复用 |
| GUI 嵌入实时模型视口 | 3D 输出纹理，Canvas 按普通图像的位置绘制 | 支持变换、圆角、遮罩、透明组和滤镜 |
| 3D 模型显示文字或仪表 | 2D 绘制到纹理，3D 材质采样 | 只在仪表内容改变时更新纹理 |
| 接入外部渲染器 | 宿主交出可采样纹理，Tileink 消费后交还 | 明确设备身份、资源状态、等待信号和释放时机 |

### 3.1 第一项交付的纹理契约

首版限定同一逻辑设备、单层、单采样、单 mip 的 RGBA8 纹理。先定义清楚这些语义，再扩展 HDR、多重采样和其他格式。

1. **资源身份与内容分开。** 同一张纹理每帧都可能写入新画面。资源标识用于找到纹理，内容版本用于判断哪些绘制结果失效。不要复用输出历史标识来表示输入内容版本。
2. **绘制记录只引用稳定标识。** GPU 对象由渲染器绑定并保活。更换纹理、移除资源或复用标识后，旧的在途帧仍能安全完成。
3. **颜色契约显式化。** 首版明确颜色编码和预乘 Alpha 约定。与契约不匹配的输入应显式转换或拒绝。验收用例必须包含半透明边缘，防止重复预乘或错误混合。
4. **局部失效覆盖所有使用点。** 内容变化时更新每个可见引用，计入变换、裁剪和滤镜影响。视口移动或删除时同时清理旧位置。版本不可信时保守重绘受影响区域。
5. **GPU 同步和内容更新独立。** 内容版本不代表 GPU 已写完。生产者与消费者在同一队列上按顺序提交，外部队列必须显式交接。首版拒绝未经处理的同纹理读写反馈。
6. **动态底图单独合成。** 当相机移动而 UI 静止时，可复用透明 UI 纹理，但最终画面仍要重新合成。若 UI 有背景模糊，底图变化也要使相关滤镜输出失效。

验收时让一张纹理同时出现在两个不同裁剪区域，连续原地更新内容，再移动并删除其中一个引用。对比增量渲染和全新渲染，检查旧像素、滤镜边缘和重复引用。正常渲染期间，禁止把像素读回 CPU 后再上传。

## 4. 3D 渲染器

### 4.1 场景与管线

3D 采用独立的渲染场景。宿主既可以直接提交渲染数据，也可以把自己的场景或 ECS 提取成渲染器所需的资源和实例。

| 建议对象 | 职责 |
| --- | --- |
| `Scene3D` | 管理实例和渲染资源引用，记录新增、修改和删除 |
| `View` | 相机矩阵、投影、视口、目标尺寸和每视图历史 |
| `Mesh` / `Instance` | 分离共享几何与实例变换、包围盒、材质引用 |
| `Material` | 材质参数、纹理、采样和透明模式 |
| `Scenery` | 天空和水面参数 |
| `RenderSettings` | 质量策略、功能开关、资源预算与允许的降级方式 |

前向渲染处理索引网格、透视相机、深度和纹理。材质的基础色、顶点色与透明度决定网格颜色。

2D 的脏区算法不能直接套到 3D。相机、遮挡或材质变化可能影响整个视口。初期允许重绘完整 3D 视口，2D 侧只失效视口及其依赖范围。

### 4.2 虚拟几何

3D 可见性、细节选择和几何页流送独立运行。

| 方向 | Tileink 负责 | 宿主负责 | 建议起点 |
| --- | --- | --- | --- |
| 虚拟几何体，参考 Nanite | 离线网格分簇与简化、运行时误差选择、剔除、渲染页驻留与缺页反馈 | 提供资产来源、I/O 服务、世界加载策略和总预算 | 先做普通 LOD、Meshlet 和间接绘制，再评估分页 |

### 4.3 Blender 参考渲染与写实模型重制

[光照传输与参考积分](docs/native/reference-transport.md)已接通混合主命中、相机路径和独立参考三种入口。用工业展台、室内、汽车、机械与嵌套玻璃五套程序化场景核对 Cycles。保留卡通示例作快速回归。常规 Studio 视口、专用焦散求解和降噪仍需单独接入。

- **模型与材质**　按真实尺寸和构造重做模型，补齐倒角、接缝和装配细节。检查拓扑、法线、切线、UV 和纹理密度。用 PBR 贴图表现材质差异，在近景检查表面细节，在中远景检查轮廓和 LOD 切换。保留可编辑的 `.blend` 源文件、贴图、导出模型和素材授权记录。
- **参考渲染**　用[小场景快照](tests/transport_quality/README.md)对照 DX12、Vulkan 混合光追与全路径追踪。每个场景只生成一次 1080p、8192 SPP、降噪后的 Cycles 参考 PNG。2D 和 3D 快照按场景保存为独立 PNG，在同一页面查看逐图 Git 变更。
- **分阶段验证**　概率分布、权重、可见性和解析白炉独立检查。另对照 DX12、Vulkan 与 Cycles 的能量、像素误差和连续帧差分。参考积分器独立运行，常规视口保持无光照。

## 5. 版本路线图

以下版本号用于表达建议的交付顺序，不承诺发布日期。可先用现有接口做小型验证，再根据结果确定正式 API。

| 版本 | 主目标 | 完成标志 |
| --- | --- | --- |
| `0.2` | 稳定 2D 基线 | 有可复现的真实应用负载、像素对比和跨后端验证记录 |
| `0.3` | 整理 GPU 基础设施 | 资源身份、设备能力、用途和同步契约清晰，能独立运行计算与图形示例 |
| `0.4` | 引入渲染图 | 图形、计算、复制可以共享资源，保持已有 2D 局部更新的工作量 |
| `0.5` | 完成纹理互操作与合成 | 宿主纹理可嵌入 Canvas，UI 可叠加到动态底图，稳态无 CPU 像素往返 |
| `0.6` | 基础 3D | 内置 3D 渲染器能在 GUI 中显示带纹理、正确遮挡和基础光照的模型 |
| `0.7` | 材质与背景 | 基础色、纹理、透明合成和独立自然效果 |
| `0.8` | GPU 驱动渲染 | 通过间接绘制、GPU 剔除、Meshlet 或 LOD 改善实测瓶颈，避免可见物体丢失 |
| `0.9` | 大场景与稳定性 | 资源预算、长时间运行、多视图、改变尺寸和能力降级通过验证 |
| `1.0` | 稳定公开接口 | 2D、3D、组合渲染均有独立示例、文档、兼容性说明和回归基线 |
| `1.x` | 高级渲染 | 后续单独选型与验证 |

**1.0 的验收重点是稳定、可嵌入和可测量。** 高级渲染研究可以提前开始，发布进度独立安排。

### 5.1 本次交付记录（2026-12-13）

| 范围 | 实现与验证 |
| --- | --- |
| 0.2 | [图表基线](docs/native/texture-exchange.md#windows-chart-results)覆盖静止、滚动、文字局部更新和背景模糊。记录 CPU、GPU、上传量、脏块和提交后的进程显存采样。 |
| 0.3–0.5 | [原生纹理与渲染图](docs/native/texture-exchange.md)覆盖同设备生产、复制、合成、内容版本、局部失效、错误恢复与在途回收。 |
| 0.6 | `model_viewer` 和 `canvas_material` 演示两个方向的纹理交换。深度遮挡、裁剪和尺寸切换见[视口测试](tests/viewport.rs)。 |
| 0.7 | [基础色与透明材质](docs/native/surface-materials.md) | [语义验证](tests/surface_materials.rs) |
| 0.8 | [大场景基准](docs/native/scene-scale.md)采用 CPU 保守剔除和 LOD 选择，GPU 绘制选中的网格。528 个实例，DX12 与 Vulkan 整帧中位耗时分别下降 36% 和 55%。DX12 提交耗时 P95 上升 0.034 毫秒。 |
| 0.9 | 每个后端完成 16,384 轮双视图压力测试，覆盖四种尺寸、暂停、恢复和预算降级。两视图恢复后均与全新渲染逐像素一致。[测量记录](docs/native/benchmarks/scene-scale-windows-2026-12-13.json)包含分阶段显存采样。 |
| 1.0 | [兼容性与回归入口](NATIVE_API_CONTRACT.md#compatibility-and-regression-baselines)列出独立 2D、独立 3D 和组合示例。已补充中英文网站 API 文档和单线程 Release 回归测试。 |

**验证边界**　Windows 常规 Release 测试在 DX12 通过 1,089 项，Vulkan 通过 1,099 项。DX12 和 Vulkan 各运行 1,712 张 SVG。示例图及逐项对比见[回归记录](docs/native/texture-exchange.md#coverage)。Vulkan 验证层缺失。Linux 仅验证编译和静态检查。Metal 在隔离着色器生成后通过 macOS ARM64 Rust 检查，仍需在 Apple 设备上验证着色器、画面和性能。图表取自仓库应用，未采集外部生产宿主数据。显存为采样最大值，可能漏掉瞬时峰值。

**历史问题复核**　在独立目录中用提交 `93529ce4` 复现了无效输出矩形丢失增量历史、示例合成结果与内置滤镜相差一个通道单位两项问题。现已将输出校验提前到场景物化之前，并在写入 RGBA8 前显式取整。新增回归覆盖场景切换被拒、编辑提交失败后恢复滚动复用和 65,536 组前景、背景 Alpha 组合。`shader_graph` 与 `model_viewer` 的取整变化经人工复核并接受，单通道最大差为 1。

## 6. 近期执行计划

**执行记录（2026-12-12）**　下方勾选项对应近期实现。详见[原生纹理与视口指南](docs/native/texture-exchange.md)和[同机对照数据](docs/native/benchmarks/texture-exchange-windows-2026-12-12.json)。第 1 节描述提交 `93529ce4` 时的状态。

基线使用仓库的 `frame_inspector` 图表工作负载，后续已补充显存采样，见第 5.1 节。静态帧无 GPU 提交，改动前的版本没有 GPU 时间戳。DX12 聚焦用例启用了调试层。Vulkan 验证层未安装。Metal 仅完成隔离着色器生成后的 macOS ARM64 Rust 类型检查，仍需在 Apple 设备上编译着色器并验证输出与性能。

### 阶段一　建立基线，验证纹理共享

- [x] **任务 1　记录现状。** 选取真实应用中的静态界面、连续滚动、局部文字编辑和含背景模糊的弹层，记录 CPU 耗时、GPU 时间、脏块数、上传量和资源峰值。没有测量能力的指标标为待补。
- [x] **任务 2　验证 GPU 路径。** 用现有 `NativeShaderBatch` 生成有明显帧变化的纹理，验证同设备使用、生产者完成条件和提交后回收。将示例与正式 3D 开发解耦。
- [x] **任务 3　明确 Canvas 输入。** 先写内容版本、重复引用、替换、删除、跨设备误用和非法反馈的语义测试，再实现纹理绑定与采样。保留 CPU 图像路径。
- [x] **任务 4　接入增量场景。** 测试图层缓存、变换、滤镜扩边、背景依赖以及渲染失败后重试。比较局部重绘、强制全量光栅化和新建渲染器的输出。

**验收**　纹理原地更新时画布显示最新内容，静止时不重复上传，移除后无残影。先完成这个可以演示的用例，再确定需要抽取的共享接口。

### 阶段二　整理 GPU 层与渲染图

- [x] 从 `src/native/runtime` 识别设备、资源、同步和命令提交的共用部分。把路径、画刷、文字、滤镜等 2D 语义留在 2D 管线内。
- [x] 定义图形、计算、复制的访问声明和单队列执行计划，先运行一个带深度测试的离屏图形示例。
- [x] 覆盖资源读写冲突、未初始化读取、错误恢复和在途资源回收，验证后端状态转换。
- [x] 把现有 2D 记录流程作为整体接入，保留持久历史和空帧快速路径。用时间戳量化 GPU 开销。
- [x] 用外部颜色纹理与独立 UI 纹理验证合成。测试更换目标、窗口缩放、透明边缘和背景模糊。

**验收**　同一帧可完成图形输出、计算处理和目标交付。静态 2D 场景不会因增加渲染图而每帧重建或全屏重绘。

### 阶段三　交付首个内置 3D 视口

- [x] 加入顶点与索引缓冲、透视相机、深度缓冲、网格实例、基础纹理材质和方向光。
- [x] 用反转提交顺序的相交网格验证深度遮挡，覆盖近裁剪面、视口缩放、零尺寸暂停与恢复。
- [x] 把阶段一的纹理生产者换成内置 3D 渲染器，复用相同的 Canvas 采样与合成路径。
- [x] 制作模型查看器示例，包含旋转模型、圆角视口、透明文字覆盖和可开关的背景模糊。
- [x] 再做反向示例，把 Canvas 生成的仪表纹理贴到 3D 模型上，验证内容不变时复用。

**验收**　模型旋转时 UI 可以复用，修改 UI 时不重复上传几何。相机切换、窗口缩放、资源替换后画面正确，正常渲染路径无 CPU 像素回读。

## 7. 每个阶段的验证标准

| 验证项 | 执行方式 |
| --- | --- |
| 语义与边界 | 先跑聚焦的 Release 测试，再跑相关的完整 Release 测试，测试线程数固定为 1 |
| 像素正确性 | 同机、同后端对比改动前后结果。增量输出同时对照 `IncrementalRenderMode::ForceFull` 和全新渲染，防止共用缓存掩盖问题 |
| 现有场景 | 涉及渲染的改动运行完整 SVG 套件和示例。保留 PNG 差异并逐项人工复核，记录合理差异及其原因 |
| 性能 | 同硬件、同驱动、同输入与分辨率，区分冷启动与预热后运行。分别报告 CPU、GPU 的中位数和 P95，以及上传量、峰值显存和重绘范围 |
| 跨后端 | DX12、Vulkan、Metal 分别构建和验证。记录平台、驱动、功能路径和未验证项，不用一个后端的结果推断其他平台 |
| 维护与发布 | 检查模块依赖、格式、Clippy、示例与公开文档。删除临时诊断代码，保留可复现的回归用例 |

`FrameProfile` 只计量 CPU 时间。GPU 耗时使用 GPU 时间戳或平台分析工具单独采集。性能优化以真实应用负载为准，若结果回退，先定位原因再决定是否保留改动。

### 常用验证命令

在 Windows 的默认 DX12 配置下，从仓库根目录执行以下命令。具体脚本参数见 [PowerShell 脚本说明](scripts/ps1/README.md)。

```powershell
cargo fmt --all
cargo clippy --release --all-targets -- -D warnings
cargo test --release -- --test-threads=1
cargo build --release --examples
./scripts/ps1/run_svg_tests.ps1
./scripts/ps1/run_examples.ps1
```

其他后端需在支持的平台上单独运行，构建时只选一个后端。

```sh
cargo test --release --no-default-features --features vulkan -- --test-threads=1
cargo test --release --no-default-features --features metal -- --test-threads=1
```

### 技术参考

- [Epic Games 的 Nanite 虚拟几何体说明](https://dev.epicgames.com/documentation/zh-cn/unreal-engine/nanite-virtualized-geometry-in-unreal-engine)
- [Epic Games 的 Lumen 技术细节](https://dev.epicgames.com/documentation/zh-cn/unreal-engine/lumen-technical-details-in-unreal-engine)
