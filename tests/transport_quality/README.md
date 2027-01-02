# 3D 小场景快照

[一个 Rust 测试](../transport_quality.rs)循环执行[场景列表](scenes.rs)。每个案例在 `tests/transport_quality/<场景>/` 保存一张固定的 `cycles.png`，以及每个后端、模式和采样档的实际 PNG。Git 逐张跟踪，测试只生成图。设备、SDK、渲染或文件操作出错才报告失败。底层光路、后端和 2D 正确性测试独立运行。

## 本地对照页

Windows 双击 tests 根目录的 [open.cmd](../open.cmd)。也可以在任一平台运行 `python3 tests/snapshots.py open`。脚本扫描现有 PNG、刷新 Git 状态并打开 [HTML 对照页](../index.html)。浏览器直接读取场景目录里的图片。生成本地索引后可直接打开 `tests/index.html`。文件新增、删除或 Git 状态改变后，重新运行打开脚本。

顶部可切换 2D SVG 和 3D 光路。用「Git 变更组 · 含暂存」「仅未暂存」或「仅已暂存」检查变化。页面比较提交、暂存区和工作区三个版本的 PNG 内容，删除的文件以名称显示。点击图片可放大，并拖动分隔线与同组参考比较。

3D 测试成功出图后更新所选场景的渲染 PNG。完整测试可用 Cargo 直接运行。Python 只用于本地对照页和终端取图。

[Windows SVG 脚本](../../scripts/ps1/run_svg_tests.ps1)和 [macOS SVG 脚本](../../scripts/mac/run_svg_tests.sh)读取 `src/svg/tests` 里的夹具，直接在 SVG 及 resvg 参考图旁更新 `*.native.png`。

## 终端查看与取图

在仓库根目录使用 [snapshots.py](../snapshots.py)。两条命令均接受 `2d` 或 `3d`。`--prefix` 按场景目录筛选，`--scope` 可选 `all`、`staged` 或 `unstaged`。

```powershell
python tests/snapshots.py diff 3d --scope unstaged --json
python tests/snapshots.py files 3d --changed --scope unstaged --json
python tests/snapshots.py files 3d --file room/dx12.path-1.png --at head
python tests/snapshots.py files 2d --prefix structure/image --at index
```

`diff` 的 JSON 给出相对于测试套件的路径、暂存和未暂存标记，以及三个版本的 Git 文件标识。删除的图仍会列出，缺失版本显示为 `null`。`files` 默认返回原始 PNG 的绝对路径。指定 `--at head` 或 `--at index` 时，从 Git 取出相应版本到 `artifact` 下的临时目录。

## 运行

在仓库根目录使用 release 和单线程。只启用所需模式。DX12 是默认后端。Vulkan 需要关闭默认 features。两端分开运行，两个模式可以一次开启。

```powershell
cargo test --release --features quality-hybrid,quality-path --test transport_quality render_snapshots -- --test-threads=1 --nocapture
cargo test --release --no-default-features --features vulkan,quality-hybrid,quality-path --test transport_quality render_snapshots -- --test-threads=1 --nocapture
```

| Feature | 文件前缀为 dx12 或 vulkan | 配置 |
| --- | --- | --- |
| `quality-hybrid` | `dx12.hybrid.png` | 硬件混合光追，使用 NRD 和原生 DLAA |
| `quality-path` | `dx12.path-1.png`、`dx12.path-4.png` | 全路径，RR F，原生 1、4 SPP，6 次反弹，开启路径轮盘 |

两项都关闭时不运行这批图。准备好对应的本机桥接库。混合模式用 `TILEINK_NRD`、`TILEINK_DLSS_SR`，路径模式用 `TILEINK_DLSS_RR`，可设为各自的 DLL 绝对路径。编译器按[原生工具发现规则](../../docs/native/toolchain-discovery.md)选择。常规运行无需 Blender。

用 `TILEINK_QUALITY_GROUP` 选择分类。可选 `lighting`（直接光和阴影）、`glass`（玻璃和水）、`mirrors`（镜面和运动）、`indirect`（间接光和网格灯）、`materials`（材质和贴图）、`foliage`（叶片透光）、`omm`（裁切微图）、`atmosphere`（大气）和 `volume`（体积散射）。`all` 或省略该变量时循环整个列表。还可以用 `TILEINK_QUALITY_CASES` 指定分类里的部分场景，多个名称用逗号分隔。

开启 `quality-hybrid` 时，`TILEINK_QUALITY_GI` 可选 `orca-sharc`（默认）、`restir-gi`、`nrc` 或 `off`（关闭漫射间接光）。不同方案写出独立 PNG，复用同一 Cycles 参考。ReSTIR GI 需要 `TILEINK_RTXDI_INCLUDE`，NRC 需要 `TILEINK_NRC`。所选方案初始化失败时，测试报告错误。

设置 `TILEINK_QUALITY_HYBRID_RAW=1` 可关闭混合光追快照的 NRD 和抗锯齿，文件名在 GI 模式后增加 `-raw`。例如 `TILEINK_QUALITY_GI=restir-gi` 生成 `dx12.hybrid-restir-gi-raw.png`，仍使用同一张 `cycles.png` 作参考。

混合模式设置 `TILEINK_QUALITY_STILL_FRAMES` 可在常规快照后保持最后一个机位、场景姿态和时域历史，额外保存指定数量的连续 PNG。路径由测试输出，位于 `artifact/transport-still-*`。例如选择 `TILEINK_QUALITY_CASES=near_mesh_light_occlusion`、`TILEINK_QUALITY_GI=restir-gi`、`TILEINK_QUALITY_STILL_FRAMES=48`，即可离屏检查固定机位的灯旁闪斑。

`environment` 检查 HDRI 环境采样，`geometry` 检查蒙皮与 LOD。LOD 用例在同一机位保存 `before`、`switch`、`after` 三帧，共用一张原模 Cycles 参考。点击任一帧放大后，可以切换滑动对照的左图。全路径改变屏幕误差预算，交给生产选级器。混合光追接收由调用端切换的网格，沿用同一实例 ID。PNG 适合看轮廓和阴影变化，连续闪烁还需要逐帧分析。

```powershell
$env:TILEINK_QUALITY_GROUP = 'omm'
cargo test --release --no-default-features --features vulkan,quality-hybrid --test transport_quality render_snapshots -- --test-threads=1 --nocapture
Remove-Item Env:TILEINK_QUALITY_GROUP
```

## 新场景与固定参考

出现新画面问题或未覆盖的光路，先用尽可能少的几何和光源复现。把场景追加到 `scenes::list()`，用唯一目录名。改变几何、材质、光照或目标机位时另建场景。已有参考图不随渲染器变化。保留能复现问题的原图和修复后的 Git 差异。

新增场景时才指定本地 Blender 可执行文件。此命令只补缺失的参考图，已有文件不会被覆盖。然后清除环境变量，按上面的命令生成受影响的 Tileink PNG。将新增或更新的 PNG 逐张纳入 Git。

```powershell
$env:TILEINK_BAKE_CYCLES = 'F:\Blender\blender.exe'
try {
    cargo test --release --features quality-path --test transport_quality render_snapshots -- --test-threads=1 --nocapture
} finally {
    Remove-Item Env:TILEINK_BAKE_CYCLES
}
```

混合光追的相机光学路径也限制为 6 次反射或折射。进入、水箱内全反射和出射分别计次，透射层数保持原值。它仅约束连续光学事件，不等于混合光追计算了 6 次漫反射。见[验证记录](../../docs/native/snapshot-review.md#matched-optical-depth-at-grazing-angles)。

首批使用 Blender 5.3.1、RTX 4090、OptiX、Cycles 8192 SPP，固定种子 17，6 次反弹，关闭自适应和运动模糊。Open Image Denoise 使用高质量、精确预过滤、颜色、反照率和法线。参考图包含降噪处理，不能作为无偏的辐射度测量。首次生成需要带 OptiX 和 OIDN 的 Blender。

Rust 向 [Cycles 脚本](../../scripts/blender/bake_transport.py)传相同顶点、法线、材质描述、灯和目标相机。两端光照模型可能有差异。统一在 Rust 内把线性 RGB 按固定曝光逐通道压缩为 `x / (1 + x)`，再编码为 sRGB。1920 × 1080 原生分辨率。大气用例调用独立的 PBR 天空路径，采用默认显示变换。Cycles 大气使用同一太阳方向下的独立天空模型，适合比较天空、地平线与散射响应。取 30 帧预热后的静止帧、连续移动 6 帧的到达帧或切镜后的第一帧。移动对照只检查到达时的重建，不能代替逐帧闪烁测试。

## 看什么

| 场景 | 只改变少量条件来检查 |
| --- | --- |
| albedo、falloff、colored | 灰阶与颜色、点光距离衰减、双色遮挡 |
| hard、soft、slits、seal、sky | 硬阴影与半影、细杆、隔墙漏光、环境光接触阴影 |
| paper、pane、tint、blocked、layers | 从裸纸到单层、染色、额外遮挡以及双层玻璃，区分透射与受光 |
| coated、stripes、slide | 同时观察前表面反光和背后条纹，检查细线和运动 |
| solid、frost、rough | 实体玻璃球、磨砂薄板、五档金属粗糙度 |
| diodes、mirror、double | 直接看灯、一次和两次镜面反射，保持 2、6、18 像素三档角尺寸 |
| shell、mirror_shell、double_shell | 同样三条路径看小网格灯照亮漫反射球体，区分可见发光和接收到的光 |
| pan、cut | 同一目标机位，比较连续移动和切镜 |
| room、bounce | 室内反弹、彩色墙和直接光受遮挡时的间接光 |
| sparse_diffuse_bounce_motion | 相机移动时看灰地面上的红蓝漫反射，开阔半球中的未命中射线也计入采样预算 |
| large_triangle_gi_reuse | 镜头后大三角形反照可见墙面，同时检查间接连接的终点自交和紧贴反射面的真实遮挡 |
| separate、merged | 十块发光面分成十个网格与合成一个网格，三角形和功率不变 |
| textured_mesh_light | 同一双色发光贴图在直视、镜面倒影和漫反射墙地中的表现。暗像素用于检查光源采样与实际发光是否一致 |
| near_mesh_light_occlusion | 小网格灯同时照射红墙和木台，灯面部分被遮挡。连续帧用于检查固定机位下半影的亮度波动 |
| sparse_textured_mesh_light_motion | 发光细条避开三角形功率估计的四个点，检查低概率高能直射样本与相机移动时的残留 |
| local_light_diffuse_and_glossy_motion | 三个不同尺寸的网格灯照亮并排的漫射和粗糙金属面。观察移动遮挡的半影、漫射色噪和真实高光 |
| rough_mesh_light_grazing | 三个小面灯照亮低矮的粗糙介电表面，斜视检查超出反射追踪上限后的直接镜面颗粒 |
| mirrored_uv_normal | 同一张切线空间法线贴图施加给正常 UV 与镜像 UV 面板，检查高光方向和翻转的切线手性 |
| hdr_spot | 线性 HDR 全景中加入小面积高能量光源。观察镜面亮斑、粗糙表面与遮挡产生的软阴影 |
| skinned_mirror_shadow | 两关节 GPU 蒙皮逐帧弯曲，检查物体轮廓、投影和镜中形状是否同步 |
| geometry_lod_switch | 同一视角下从原模切换至低一级网格，记录切换前、当帧和后续一帧 |
| rigid_streaming_history | 相机横移时在最后一帧加入刚性物体，检查细条纹的历史是否保留以及新物体是否带入旧像素 |
| omm_leaf_shadow、omm_leaf_reflection | 块压缩裁切叶片的孔隙、遮挡与倒影，与普通 Alpha 裁切对照 |
| leaf_front_light、leaf_back_light | 同组漫反射叶片对照，分别从正面和背面照亮薄叶 |
| vitrine_open、vitrine_clear、vitrine_frosted、vitrine_water、vitrine_liquid_glass | 比较裸露物体、清玻璃、毛玻璃、水及弯曲的玻璃表面。观察内部物体、表面倒影和透射形变 |
| glass_replay_hdr | 两层闭合玻璃、HDR 环境和三盏灯，检查多级玻璃分支重放及灯光采样 |
| glass_refracted_receiver_motion | 相机前移经过单界面清玻璃，检查玻璃后两种深度的明暗交界及前表面的灯带反射。混合光追启用一个保持原材质响应的点材质程序，复现宿主的材质接入路径 |
| glass_receiver_point_texture | 横移经过半幅清玻璃，比较窗内与空窗的高反差点采样色条。连续帧检查折射底色颗粒，固定 Cycles 参考检查纹素边缘和窗缘 |
| glass_open_diffuse_bounce | 同一面白墙一半隔着有朝向的两面清玻璃。对照窗内外的红色反弹光，检查开启 NRD 后的墙面亮度有无格状台阶 |
| glass_dark_rough_receiver | 透过薄玻璃看两块不同亮度的粗糙介电板和两盏彩色面灯，检查深色板是否因反照率低而丢失接收面引导 |
| glass_transmission_receiver_layers | 横移经过半幅清玻璃，检查暗木顶、凸出接收面、可见灯边和玻璃前反射能否各自保留 |
| atmosphere_day、atmosphere_haze | 日间和低太阳高气溶胶。原始参考的天空沿 Z 轴向上。保留独立的 PBR 天空背景图，仅光追输出包含环境照明 |
| atmosphere_terminator | 单个低面数平滑哑光球。斜射阳光检查明暗交界是否沿三角面出现台阶 |
| atmosphere_horizon | Y 轴向上的物理天空，检查地平线、太阳位置、地面阴影和球面倒影 |
| fog_clear、fog_beams | 无雾对照和均匀介质散射，观察遮挡与体积光束 |
| fog_soft_shadow | 面积光照亮均匀介质，观察遮挡物产生的软阴影 |
| omm_sweep_start、omm_sweep_mid、omm_sweep_end | 相机和裁切叶片同时移动。保留三个时点，检查叶片孔隙、阴影和历史重建 |
| mirror_object_start、mirror_object_mid、mirror_object_end | 相机固定，物体沿镜后视线移动。比较倒影位置、背景细线与拖影 |
| mirror_rail_disocclusion | 前景细栏杆扫过镜面边缘，检查最后一帧刚露出的镜面条纹是否带拖影 |
| water_entry_air、water_entry_wall、water_entry_submerged | 视点依次位于玻璃水槽外、玻璃层内和水中。检查嵌套介质、折射和透射 |
| water_total_internal、glass_caustic | 水下斜视跨越全反射临界角。另用透明球和彩色光检查焦散 |
| glass_prism、glass_dispersion、glass_absorption_depth | 无色散时白线的折射位移，开启色散时 RGB 的相对位置，以及相同材质在三种厚度下的吸收。Cycles 色散参考采用三个独立折射率的 RGB 近似 |
| glass_dispersion_caustic | 从侧上方斜俯看。白光经狭缝照进透明三棱镜，在漫反射地面形成色散焦散。参考图使用 Cycles 5.3 Principled BSDF 的透射色散 |
| indirect_wall_leak | 分隔墙两侧的间接照明，检查不透光隔板的漏光 |

玻璃与水体的基准使用 Blender Glass BSDF，测试从同一材质定义选择相对界面折射率。带阿贝数的棱镜使用 Principled BSDF。保留原始折射率和相机位置，分别检查箱外、箱壁内部和水下的方向与通光量。见[折射率约定](../../docs/native/reference-transport.md#材质与介质)。

混合光追、全路径和渐进参考对启用了色散的透射材质分别追踪 RGB。检查 `glass_dispersion` 的彩色边缘和 `glass_prism` 的白线，并检查 `glass_dispersion_caustic` 地面的投影。后者包含漫反射接收面，单独修复观察方向的折射不能恢复彩色焦散。全路径和混合光追的间接光现在都会经过漫反射分色，离散的色带宽度和亮度与 Cycles 的连续光谱仍可能不同。测试运行成功只表示完成出图。

## 来源与实现

参见[研究与署名](../../docs/native/research-credits.md) D1、D59–D75、[日光测量 D96](../../docs/native/snapshot-review.md#lighting-from-a-physical-sky)。NVIDIA NRD 的稀疏信号说明与 PBRT 的镜面发光路径用于设计小灯对照。Mitsuba 的平行薄片模型和 Cycles 的背面折射率约定用于参考材质，PBRT 的点光通量关系用于换算光源。显示转换参考 three.js 与 W3C。离线浏览和变更组筛选依据 WHATWG 与 Git 文档独立实现。独立编写场景、导出与图像转换，使用本机 Blender 和已接入的渲染库。
