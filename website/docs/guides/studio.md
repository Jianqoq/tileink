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

在 **Material** 中编辑节点或输入受限的片元表达式。每张图最多 24 条指令。**Render → Lighting** 可开启点光和聚光灯阴影，或烘焙静态漫反射与局部反射。移动光源后请重新烘焙。探针只捕获材质常量和未变形的静态几何。

Cloudstep 标题页按 **1** 或 **2** 选择路线。第二关 Moonrise 在起跳后按 **Shift** 冲刺，按 **E** 发出脉冲。下次启动可从已保存的岛屿继续。

## 无窗口测试

用 `studio.game_app()` 构建可直接调用 `App::update` 的游戏。添加宿主插件时用 `studio.game_app_with` 在初始化结束前配置。两者都保留当前未保存的编辑，首次更新才运行 Startup。桌面游戏由窗口运行器完成初始化。
