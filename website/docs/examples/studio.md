---
title: 实时 3D 查看器
---

# Tileink Studio

在 Tileink 仓库旁放置 `gfx_ui_shadcn`，从仓库根目录运行原生桌面示例。Windows 默认使用 DX12。可选 Vulkan，同时只启用一个后端。

```powershell
cargo run --release --manifest-path viewer/Cargo.toml
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.glb"
cargo run --release --manifest-path viewer/Cargo.toml --no-default-features --features vulkan
```

选择 **Open** 打开静态 glTF、GLB、OBJ 加 MTL 或 STL 文件。拖动旋转，滚轮缩放，选 **Pan** 后拖动平移。左侧场景树控制选中和可见性，**Focus** 将相机对准所选子树。**Material** 和 **Transform** 分别编辑共享材质与节点局部变换。

## 每个视口独立抗锯齿

为每个视口创建独立的 `Renderer3D`，可以共用同一个 `NativeContext`。在 `render_lit` 或 `Scene3D::render` 前选择模式。最后通过 `Canvas::push_viewport` 把已处理的纹理与 UI 合成。界面文字、图标和按钮独立绘制。

```rust
let mut left = Renderer3D::new(&context);
let mut right = Renderer3D::new(&context);
left.set_anti_aliasing(AntiAliasing::Fxaa);
right.set_anti_aliasing(AntiAliasing::Off);
```

在 **Render** 面板点击 **AA** 切换 FXAA、SMAA 1x High、硬件支持的 MSAA 2×、4×、8×、TAA 和关闭。查看器默认使用 FXAA，渲染库默认关闭。SMAA 使用正交和对角线搜索、查找表及拐角处理。通过 `context.supports_msaa(Msaa::X4)` 查询设备能力，`pbr::Scene::msaa` 设置采样数。

TAA 通过稳定的 `motion_id` 跟踪物体和相机运动，对重新露出的表面拒绝错误历史，并按邻域颜色范围抑制拖影。物体平移、旋转、缩放时保留历史。镜头跳切、替换模型或突变材质和灯光后调用 `reset_history()`。混合透明像素只使用当前帧，暂不跟踪骨骼形变。查看[画质、运动误差和性能实测](https://github.com/Jianqoq/tileink/blob/main/docs/native/aa-comparison.md)。

## 材质与变体

支持基础色、金属度、粗糙度、法线、遮蔽、自发光、透明裁切和半透明混合。每个贴图可独立选择 UV 和变换。有材质变体的模型可在 **Material** 面板点击 **Variant** 循环切换。

如果模型包含多组顶点色，可在 **Material → Vertex colors** 切换，默认使用 `COLOR_0`。导入时按需用 MikkTSpace 补齐切线。贴图支持 mipmap，默认三线性过滤在斜视时沿长轴最多采样 8 次。金属高光使用查找表补偿微表面多次散射。

**Render → Contact radius** 控制动态接触遮蔽，默认取场景包围球半径的 8%。只计算屏幕可见的不透明深度。设为 0 后仍保留材质贴图中的遮蔽。

半透明面按像素深度剥离，在统一色调映射前用线性 HDR 合成最近 8 层。更深的层会被截断，深度相同的面无法分离。玻璃折射只读取不透明场景，越界时采样环境，不会沿多层玻璃连续追踪。暂不支持骨骼动画和直接导入 FBX。详见[材质实现与限制](https://github.com/Jianqoq/tileink/blob/main/docs/native/surface-materials.zh-CN.md)。
