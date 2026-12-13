---
title: Bevy 场景编辑器
---

# Tileink Studio

## 体验第三人称游戏 Cloudstep

从仓库根目录运行下方命令。第一条打开带有游戏组件的编辑器，第二条直接运行同一个关卡。

```powershell
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features desktop --bin game
```

点击 Play 并聚焦 Game 视口。用 WASD 移动，空格跳跃，按住鼠标右键环视，滚轮缩放，C 回正，R 重开。跳过浮岛，收集五枚棱晶并到达终点。停止后可编辑 Pip 的 Pilot 组件，调整移动和起跳速度。

角色和场景通过 Tileink 的 3D 通道绘制。天空与计分、计时、提示由 Canvas 绘制。游戏用同一份 Noto Sans 字体数据排版和提取轮廓，避免不同宿主使用不同的字形编号。

## 资源和视口

导入 glTF 或 GLB 时支持 Draco、Meshopt、Basis Universal 和未压缩 RGBA8 KTX2。贴图在 CPU 上转为 RGBA8，材质图集按槽位生成 mip。异步模型缓存会核对外部文件内容，损坏的重载不会替换正在显示的场景。

浮动面板与 File 菜单使用柔和阴影，面板停靠后去掉阴影。静态网格可以生成最多三级简化，像素误差为零时保留原模型。DX12 和 Vulkan 在开启阴影的大批量场景中可由 GPU 生成可见实例和间接绘制参数。

## 启动编辑器

Tileink Studio 在原生 gfx_ui 窗口里使用 Shadcn 控件。Bevy ECS 维护实体、层级和变换。Tileink 负责 3D 视口、界面合成与呈现。首次构建时 Cargo 会下载固定版本的依赖。从仓库根目录运行以下命令，Windows 默认使用 DX12，每次构建选择一个后端。

```powershell
cargo run --release --manifest-path viewer/Cargo.toml
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.glb"
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.tkscene"
cargo run --release --manifest-path viewer/Cargo.toml --no-default-features --features vulkan
```

## 工程与发布

**File → New project** 创建 Rust 工程。**Open project** 仅读取数据。**Build and open** 编译并运行工程代码，请只对可信工程使用。工程编辑器监听 `src` 中的 Rust 文件和根目录的 `Cargo.toml`。停止播放后，编译成功会在新进程恢复未保存的场景、选择、相机与分屏。撤销历史保留在原进程。编译失败时可从 **Build → First error** 定位错误。

**Hierarchy → Add** 可新建空场景，添加几何体、空实体、相机或点光源。拖动实体行改变父级，拖动面板标题可在窗口内停靠或浮动。用 **Create prefab** 将子树保存为 `.tkprefab`，用 **Insert prefab** 创建实例。**Apply to prefab** 在相同结构的实例之间同步属性，保留各实例修改过的值。

**File → Console and terminal** 提供构建日志、tracing 输出和命令行。选择 Terminal 后启动系统 shell。**Export game** 为当前平台编译独立游戏并导出新目录。请把资源放在工程资产目录，保存 `game.tkproject` 指定的启动场景，再一起分发整个目录。

## 预览和设置

点击视口工具栏的 **Play**，用当前场景和未保存的组件值启动独立的 Bevy 世界。**Pause** 暂停，**Step** 前进一个 1/60 秒的固定步，**Resume** 继续，**Stop** 返回原场景。内置瓷瓶有可编辑的 **Spin** 组件。底栏显示当前工具或播放状态。

点击 **File** 右侧的 **Settings**，在左侧搜索外观、视口、播放和快捷键选项。在 **Shortcuts** 里点按组合键框，再按 Ctrl 加字母，可选 Shift。设置跨页保留草稿，有改动时底部 **Save** 可用。**Cancel** 或 Esc 放弃未保存的设置。运行时打开设置会自动暂停。文字以物理像素对齐。

独立游戏和编辑器共用场景加载、组件与调度。可在仓库根目录直接启动游戏。

```powershell
cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene -- "C:\models\scene.tkscene"
```

## 选择与编辑

选择 **File → Open** 打开 glTF、GLB、OBJ 加 MTL 或 STL 文件。拖动旋转，滚轮缩放，选 **Pan** 后拖动平移。点击视口中的物体或左侧场景树选择实体，**Focus** 将相机对准所选子树。

- 右侧 **Inspector** 跟随选中的实体。**Transform** 编辑局部 XYZ 位置、旋转角和分轴缩放。数值按回车提交。**Material** 编辑第一个图元的共享材质，并列出受影响的实体数量。
- **Duplicate** 复制子树。副本有独立变换和可见性，与原物体共享网格及材质。**Delete** 删除子树。用 **Undo** 和 **Redo** 撤销、重做。
- 选择 **Move**、**Rotate** 或 **Scale** 后拖动手柄，沿实体局部轴操作。一次拖动对应一次撤销。网格是独立绘制的辅助线。
- **Add component** 列出已注册的自定义 Bevy 组件。可编辑文本、数值、布尔值和嵌套字段。集合按 JSON 输入。详见[注册示例](https://github.com/Jianqoq/tileink/blob/main/viewer/README.md#component-inspector)。
- **File → Import model** 把模型追加到当前场景。左下角的工程资源列表可定位已有实例，用加号再次放置同一模型。
- **Save** 和 **Save as** 写入编辑器的 `.tkscene` 文件，保留层级、变换、材质修改、光照与渲染设置。工程可引用多个源模型和 HDR 环境。移动工程时请一起移动模型、贴图和全景图。
- 打开 HDR 或 EXR 全景图会替换环境光。**Render** 页控制整个视口。**Fill and rim** 调节补光和轮廓光，**Shadows** 可切换单张阴影图、四级阴影和关闭。

## 动画

播放 glTF 或 GLB 时，Bevy 求值动画图和骨骼姿势，Tileink 在 GPU 上先应用 Morph，再执行蒙皮。每个顶点最多 4 个关节影响，最多 256 个 Morph 目标。首个片段自动循环。暂停后用 **Next clip** 切换片段，也可以前后跳转 0.1 秒。

## 每个视口独立抗锯齿

为每个视口创建独立的 `Renderer3D`，可以共用同一个 `NativeContext`。在 `render_lit` 或 `Scene3D::render` 前选择模式。最后通过 `Canvas::push_viewport` 把已处理的纹理与 UI 合成。界面文字、图标和按钮独立绘制。

```rust
let mut left = Renderer3D::new(&context);
let mut right = Renderer3D::new(&context);
left.set_anti_aliasing(AntiAliasing::Fxaa);
right.set_anti_aliasing(AntiAliasing::Off);
```

在 **Render** 面板点击 **AA** 切换 FXAA、SMAA 1x High、硬件支持的 MSAA 2×、4×、8×、TAA 和关闭。编辑器默认使用 FXAA，渲染库默认关闭。SMAA 使用正交和对角线搜索、查找表及拐角处理。通过 `context.supports_msaa(Msaa::X4)` 查询设备能力，`pbr::Scene::msaa` 设置采样数。

TAA 通过稳定的 `motion_id` 跟踪物体和相机运动，对重新露出的表面拒绝错误历史，并按邻域颜色范围抑制拖影。物体平移、旋转、缩放时保留历史。镜头跳切、替换模型或突变材质和灯光后调用 `reset_history()`。蒙皮和 Morph 使用各视口的上一帧顶点进行重投影，混合透明像素只使用当前帧。查看[画质、运动误差和性能实测](https://github.com/Jianqoq/tileink/blob/main/docs/native/aa-comparison.md)。

## 材质与变体

支持基础色、金属度、粗糙度、法线、遮蔽、自发光、透明裁切和半透明混合。每个贴图可独立选择 UV 和变换。有材质变体的模型可在 **Material** 面板点击 **Variant** 循环切换。

如果模型包含多组顶点色，可在 **Material → Vertex colors** 切换，默认使用 `COLOR_0`。导入时按需用 MikkTSpace 补齐切线。贴图支持 mipmap，默认三线性过滤在斜视时沿长轴最多采样 8 次。金属高光使用查找表补偿微表面多次散射。

**Render → Contact radius** 控制动态接触遮蔽，默认取场景包围球半径的 8%。只计算屏幕可见的不透明深度。设为 0 后仍保留材质贴图中的遮蔽。

半透明面按像素深度剥离，在统一色调映射前用线性 HDR 合成最近 8 层。更深的层会被截断，深度相同的面无法分离。玻璃折射只读取不透明场景，越界时采样环境，不会沿多层玻璃连续追踪。暂不支持直接导入 FBX。详见[材质实现与限制](https://github.com/Jianqoq/tileink/blob/main/docs/native/surface-materials.zh-CN.md)。
