# Lumenfold 庭院的混合光追颗粒

用户在路径追踪与混合光追对照中发现，后者的砂岩、地砖及池沿有明显颗粒。本次以 `fd6d19011` 合并后的源码为基线，沿用[真实客户端的庭院配置](hybrid-garden-performance.md#minecraft-客户端复测)。RTX 4090／621.47、Vulkan、原生 1080p、6 区块、固定曝光与晴天。同一世界、机位和 239,408 个三角形。每档启用后等待至少 200 帧，再各记录两组 120 帧，取第二组后截图。GPU 时间为 Tileink 提交的最后 120 帧；客户端帧率由游戏帧起点计算。

## 分路定位

| 档位 | 实际配置或用途 | 客户端 FPS，两组 | GPU 均值 ms |
| --- | --- | ---: | ---: |
| 原版 | Split RC、三路内置空间滤波、原生 TSR | 182.14 / 183.88 | 5.195 |
| 关闭反射 | 隔离光学。直接光可能接管原来交给反射的高光 | 251.31 / 250.21 | 3.772 |
| 关闭间接 | 隔离 Split RC，保留反射 | 190.45 / 191.22 | 4.986 |
| 只请求漫射 NRD，旧桥 | 实际回退 Spatial，作为失败的对照 | — | — |
| 只开 RELAX | 基于官方 ABI 5，其他保持 Spatial | 112.32 / 112.67 | 8.518 |
| 只开 REBLUR | 基于官方 ABI 5，其他保持 Spatial | 164.35 / 164.03 | 5.822 |
| 三路 NRD | 实际启用 SIGMA、RELAX 和 REBLUR | 102.58 / 103.08 | 9.301 |

关闭级联后，砂岩颗粒和池壁亮点依然出现。只开 RELAX 时，砂岩和地砖的颗粒明显减弱，池壁仍有金色亮点。只开 REBLUR 时，池壁亮点减弱，砂岩残留颗粒。当前直接光在每像素着色一个经过重采样的灯点，随机可见性与灯面位置造成方差。内置路径对去材质后的直接漫射只做当帧邻域滤波，后续 TSR 接到的是已经合成纹理、阴影、间接光和反射的颜色。池壁的稀有高值主要出现在宽镜面反射信号。更重的 SDK 全开配置用于隔离原因和上限对照。

在只读诊断构建中，把 TSR 的实际重投影接收与权重写成颜色。渲染器历史在第 60、120、240、360 帧连续，砂岩、中央地砖和池壁三个裁切区中，诊断中的拒绝或部分覆盖像素均少于 1%。由此排除庭院静止时整帧重置或大面积深度误拒绝。该诊断只报告一帧局部情况，不代表快动或遮挡变化。

原始图、阶段日志和诊断构建位于本机 `artifact/hybrid-restart/artifact/minecraft-current`。关闭功能的两次测量用于定位，不能当作正常画质的性能结果。

## NRD 漫射迁移

曾试着给内置漫射增加短时重投影，但第一帧因历史浮点纹理未初始化而被宿主拒绝。该候选没有产出有效帧时或质量数据，现已移出候选。

旧 `codex/hybrid-rebuild` 的 `edd925938` 已比较过局部面灯与直接漫射的 RELAX 和 REBLUR。本轮复用当时的桥接案和当前项目的 YCoCg 转换，针对当前管线增加漫射直接路径和带间接光路径的打包。归一化用 NRD 实际收到的接收面视深，包括薄玻璃后的接收面。漫射和镜面各有独立的 REBLUR 会话，SIGMA 服务主方向光。ABI 6 识别新信号，旧 ABI 的漫射输出保留本帧样本。

移除自研的漫射和阴影滤波、反射邻域填补、探针的可选光照平滑以及 NRD 合成前的局部散点平滑。TSR、级联合并及 GTAO 的遮蔽积分保留。没有 REBLUR 或关闭命中距离重建时，所有符合条件的反射像素都发射光线。旧 `Spatial` 枚举值解释为请求 NRD，无法初始化的信号按关闭降噪合成。

| 庭院 Vulkan 1080p | 平均 FPS，两组 | P95 帧间隔，两组 | GPU 均值 | 设备显存读数 |
| --- | ---: | ---: | ---: | ---: |
| 原版内置空间滤波 + TSR | 182.14 / 183.88 | 6.35 / 6.18 ms | 5.195 ms | 2201 MiB |
| SIGMA、漫射及镜面 REBLUR + TSR | 105.23 / 105.81 | 10.69 / 10.73 ms | 9.022 ms | 2508 MiB |

涂色砂岩、中央地砖和暗色池沿三处统一裁切的四邻域高频残差中位数从 6.67、3.67、6.00 降到 1.67、2.00、1.67。测量使用 RGB8 三通道均值，保留原有材质纹理，因此它是局部颗粒指标，不能作为无偏光照误差。原始截图与 `courtyard-nrd-only-comparison.png` 在同一产物目录。初次两路 REBLUR 验证发现一个缺失的合并信号深度绑定，修正三种间接路径的参数表后可正常出图。保留自研辅助滤波的中间构建只用于图像诊断，该轮与 Cycles 烘焙重叠，帧时不进入结果表。

1080p 检查复用固定的 Cycles 8192 SPP 降噪参考，只为新增的 `local_light_diffuse_and_glossy_motion` 烘焙一次参考。DX12 和 Vulkan 的 `vitrine_clear` RGB8 MAE 均约 2.38，DX12 基线为 2.84。`textured_mesh_light` 两端约 1.28，DX12 基线为 1.00，暗线仍存在，误差小幅增加。新增用例两端约 15.74，宽反射与 Cycles 相比偏暗且范围偏窄。用例保留此差异供独立排查。`nrd-only-quality.png` 展示实际双后端结果。

## Minecraft 间接光选择

Lumenfold 在 F7 的「间接光」中保留 Split RC，新增 ReSTIR GI、NVIDIA NRC 和 ORCA + SHaRC。每次只运行选中的路径。三路降噪和 TSR 的配置与上表相同。仍用固定机位、晴天、6 区块和 239,408 个三角形，报告隔离客户端的第二组 120 帧。ReSTIR GI 使用默认的两段候选和一次空间重采样，轮盘保持关闭；其它方式也使用各自默认预算。分辨率保持 1920 × 1080。机器和机位相同的复测用于验证新客户端确实运行该路径。原始图和日志位于本机 `artifact/lumenfold-three-gi`。

首次启动隔离客户端时，游戏默认选择了 OpenGL。该轮无 Tileink GPU 结果，未计入测试。复制同一测试的 Vulkan 配置后，游戏日志确认启用了 `VK_KHR_get_physical_device_properties2` 和 `VK_EXT_memory_budget`。随后收到的 NRC 帧报告仍为 `false`。该轮实测约 106 FPS，实际运行 Split RC。

用 NRC 0.16 自带的 Vulkan 要求查询核对了四个设备扩展、一个实例扩展和两种布局功能。诊断构建确认导入能力及场景边界均有效，失败发生在 Windows 加载桥接库时。同一绝对路径混用斜杠时加载失败，改为 Win32 路径分隔符后返回桥接 ABI 1。Tileink 在 Windows 加载入口用 `std::path::absolute` 规范化调用方已经提供的绝对路径，继续使用 DLL 所在目录解析依赖。 [Microsoft LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw) · [Rust std::path::absolute](https://doc.rust-lang.org/std/path/fn.absolute.html)

另用不存在的 NRC 桥接库和 RTXDI Include 目录各启动一次。两次均完成正常渲染，报告使用 Split RC，分别约 106.04 和 106.12 FPS。两条回退的计时只用于确认客户端有效。

桥接库加载后，NRC 实际启用，初测前 33 帧的 CPU 渲染提交在最初启动之后仍约 0.5 秒。诊断确认每帧都替换 NRC 会话，配置部分约 18–22 ms，`EndFrame` 约 0.005 ms，训练计数不断回到 1。其余差额未单独归因到 SDK 内部阶段。修复使用现有几何继承关系与当前网络的边界检查，让混合模式继续训练同一网络。切换世界代数、尺寸、越出训练体积或切到无关场景时才重新配置。全路径仍按原来的精确场景身份选择网络。最终生产构建验证 `Report::nrc=true`，前两组为 139.02 和 138.12 FPS，首次 CPU 渲染提交仍约 2.09 秒。

| 实际间接光 | FPS | 客户端 P95 | GPU 均值 | 设备显存读数 |
| --- | ---: | ---: | ---: | ---: |
| Split RC | 104.96 | 10.64 ms | 9.091 ms | 2492 MiB |
| ReSTIR GI | 135.50 | 8.49 ms | 6.979 ms | 2673 MiB |
| ORCA + SHaRC | 134.70 | 8.44 ms | 7.056 ms | 2613 MiB |
| NVIDIA NRC | 138.12 | 8.40 ms | 6.838 ms | 2795 MiB |

同一取景下，四档的池沿和地砖裁切四邻域残差的中位数均为 0.58 RGB8 级。该指标包括材质纹理，用于描述局部颗粒，不能判定间接光的准确度。按相同曝光，池沿和地砖裁切的 RGB8 均值按表格顺序为 128.33、126.57、127.44、127.33。游戏离线启动时随机分配第一人称皮肤，裁切避开手部和 HUD。本轮固定机位的图像不足以判断移动相机后的时域稳定性。

## 漫射 REBLUR 的增量开销

沿用 `fd6d19011` 上的 NRD-only 诊断构建，在隔离的 Minecraft Vulkan 庭院用同一构建串行测两档。保留 RTX 4090／621.47、原生 1080p TSR、239,408 三角形、6 区块、同一机位和曝光、三层默认 Split RC、SIGMA 和镜面 REBLUR。只切换漫射 REBLUR，显式检查实际状态为 Off 和 Nrd，自适应屏幕探针两档均关闭。表中帧率和 P95 取第二次连续 120 帧窗口，GPU 项取最后 120 帧均值。有阶段标记的帧时与前文无标记结果分开记录。

| 阶段 | 关闭漫射 REBLUR | 开启漫射 REBLUR |
| --- | ---: | ---: |
| 探针追踪 | 0.901 ms | 3.599 ms |
| 合并级联区间 | 0.093 ms | 0.089 ms |
| 漫射信号打包 | — | 0.263 ms |
| 漫射 REBLUR 滤波 | — | 0.401 ms |
| 环境遮蔽与工作队列 | 0.559 ms | 0.305 ms |
| GPU 整帧 | 6.153 ms | 9.188 ms |
| 客户端 FPS / P95 | 153.27 / 7.53 ms | 103.41 / 10.87 ms |
| 设备显存读数 | 2380 MiB | 2508 MiB |

整帧增加 3.035 ms，其中探针阶段增加 2.698 ms，信号打包与漫射 REBLUR 合计 0.664 ms，其他阶段净省约 0.33 ms。层数、探针间距、方向数和表容量与漫射开关独立。Tileink 的 `hy_support` 允许关闭漫射 NRD 的相容接收像素借用 2×2 邻域内同一粗细层格子的样本。启用后，降噪范围内的接收面禁止这种借用，为逐像素信号提供独立样本和相应的击中距离。特别是玻璃后接收面和局部灯光也有随开关生效的处理，分阶段记录不能区分探针阶段内各项耗时。没有额外读回光线数或命中后着色次数。原始日志为本机 `artifact/hybrid-restart/artifact/minecraft-current/diffuse-compare-{off,reblur}-hybrid.log`。

NVIDIA NRD 4.18.0 把发射密度和降噪的处理分辨率列作独立控制。它支持棋盘格发射并在全分辨率降噪，也支持低分辨率降噪结合全分辨率的引导重建。NVIDIA 的 Vulkan 示例为便于阅读同时追踪漫射与镜面完整输入，生产建议用分层概率在预算内选择一个光瓣。逐像素独立探针是 Tileink 对此输入路径的选择。Freeman、Sannikov 和 Pitt-Francis 的 Split RC v2 通过可见表面发射、稀疏世界空间探针和区间合并计算间接光，并展示单帧及时间累积两种模式。Jack Tollenaar 说明减少发射可提速，代价包括更慢的累积及拖影。Tileink 以前在 Bistro 移动中尝试过稀疏发射，实测省时但窗边亮斑回归，默认继续采用当前策略。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#iq-vs-performance-tracing-and-denoising-resolution) · [Martin-Karl Lefrançois、Mathias Heyer，NVIDIA Vulkan 示例](https://github.com/nvpro-samples/vk_denoise_nrd/blob/main/README.md#splitting-diffuse-and-specular-signals) · [Split RC v2](https://arxiv.org/abs/2607.20384v2) · [Tollenaar](https://www.jacktollenaar.top/articles/split-rc.html#lowering-ray-count) · [Bistro 对照](bistro-render-graph-timing.md#自适应屏幕采样与级联区间重建)

## NRC 运行时的降噪开销

基于 `ee21bce35` 的渲染器和 `f99df03` 的 Lumenfold，与前述实机四档测试保持同一机位、RTX 4090／621.47、原生 1080p Vulkan、6 区块、239,408 个三角形、固定曝光和 TSR。实际启用 RTXGI NRC 0.16.0，沿用默认反弹和训练预算。仅在隔离客户端加上阶段计时。对照三路 NRD、仅关闭漫射和三路全关，每档载入后取第二组 120 帧的客户端数据，GPU 取最后 120 帧。图像采用同一稳定段截图。三档均确认实际运行 NRC，跳过 Split RC 的探针及合并阶段。

GPU 时间戳的 NRC 追踪包括到间接命中、材质求值和准备训练或查询记录。SDK 阶段包括桥内记录、训练、查询和输出合成，不能将该组完全视为 Tensor 核执行时间。接口的阶段定义见 NVIDIA RTX 团队的 [RTXGI 2.9 NRC Guide，步骤 6–7](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-6-query-and-train)。本次使用现有桥和帧图标记，没有改 SDK 及光照算法。

| 每帧平均 GPU 耗时 | 三路 NRD | 仅关漫射 | 三路全关 |
| --- | ---: | ---: | ---: |
| NRC 追踪 | 0.671 ms | 0.674 ms | 0.645 ms |
| NRC SDK 更新、查询与解析 | 0.992 ms | 0.960 ms | 0.999 ms |
| 漫射打包与 REBLUR | 0.592 ms | — | — |
| SIGMA 与镜面降噪阶段 | 0.836 ms | 0.848 ms | — |
| 反射、折射追踪与解析 | 1.315 ms | 1.334 ms | 2.621 ms |
| GPU 整帧 / P95 | 6.989 / 7.300 ms | 6.374 / 6.707 ms | 6.757 / 7.043 ms |
| 客户端 FPS / P95 | 135.30 / 8.58 ms | 148.52 / 7.63 ms | 140.05 / 8.22 ms |
| 设备显存读数 | 2793 MiB | 2681 MiB | 2470 MiB |

三路都开时 NRC 合计 1.663 ms，占 GPU 帧时约 24%。关漫射省 0.615 ms，NRC 合计只变 0.029 ms。三路全关时，镜面无命中距离重建的像素会改为完整密度追踪。从仅关漫射切到三路全关，光学组增加 1.287 ms，超过省掉的 0.848 ms 阴影和镜面降噪阶段。池沿和地面的颗粒在关闭漫射后可见，三路全关还露出池沿较明显的镜面亮点。最快的诊断档仍超过 180 FPS 的 5.56 ms 整帧预算，继续保留原默认。

原始日志、截图和裁切图保存于本机 `artifact/lumenfold-three-gi`，分别为 `profile-{all-nrd,diffuse-off,all-off}-nrc.log`、同名 PNG 和 `nrc-denoising-detail.png`。

## 全开 NRD 时的 TSR 内部尺寸

用上述相同的庭院机位、曝光、6 区块、RTX 4090／621.47 和 Vulkan，重新启动两次生产构建。基线为 Tileink `ee21bce35` 和 Lumenfold `f99df03`。只用隔离实例已有的 TSR 自定义比例，将内部宽高从 100% 改为 85%。两次的输出仍为 1920 × 1080，无插帧。帧报告均确认 NRC、SIGMA 和两路 REBLUR 实际开启，硬件求交和 239,408 个三角形保持一致。第二组 120 帧用于游戏计时，GPU 记录取最后 120 帧。这轮用于验证完整 NRD 配置下的 180 FPS 目标，未改变渲染算法。

| TSR 内部尺寸 | 游戏 FPS | 游戏 P95 | GPU 均值 | GPU P95 | 设备显存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 100% · 1920 × 1080 | 138.95 | 8.24 ms | 6.824 ms | 7.140 ms | 2795 MiB |
| 85% · 1632 × 918 | 181.72 | 6.34 ms | 5.228 ms | 5.562 ms | 2381 MiB |

85% 档两组分别为 180.82 和 181.72 FPS。内部像素减少 27.75%，同时减少首交、光照、NRD 等阶段的工作。第二组平均游戏帧间隔减少 1.694 ms，GPU 均值减少 1.596 ms。游戏 P95 高于 5.56 ms，仍有一部分帧超过 180 FPS 对应的帧间隔。检查等像素裁切时，顶棚纹路略软，池沿高光和轮廓仍可见。两个裁区相对原生图的 RGB8 平均绝对通道差分别为 2.19 和 1.64，包含采样变化和重建差异。固定机位结果只覆盖静态画面。颜色、运动中的稳定性和场景泛化需要各自验证。

原先庭院的 183.88 FPS 来自 Split RC、内置空间滤波和原生 TSR。当前 NRC 与原生三路 NRD 的平均游戏帧间隔为 7.197 ms，距离 5.556 ms 仍需省 1.641 ms。上一节的阶段数据表明，NRC 追踪及 SDK 处理约 1.66 ms，NRD 相关阶段约 1.43 ms，反射折射追踪与解析约 1.32 ms。这些是带阶段计时的独立采样窗口。NRC 只替换间接光分支，当前仍从每个符合条件的接收像素追踪漫射首跳，再为命中的有效漫射表面生成查询。训练种子为每 8 × 8 一条。

原生输出仍有两个可独立试验的参数。先在保留 SIGMA 和镜面分辨率的条件下验证减少漫射样本，检查 NRC 首跳和查询数是否实际下降。官方 REBLUR 棋盘格需按约定打包采样和正确的命中距离。当前漫射会话还接收局部灯的信号，因此独立的 GI 稀疏化需要验证直接光的输入有效性和细阴影。再验证漫射 NRD 单独使用较小的处理尺寸，以及用全尺寸深度、法线和材质边界重建。两项都要核对池沿、格栅和相机运动中的噪声与历史。训练种子密度可单独控制，稳态收益需先分拆 SDK 训练和查询成本。以上是候选，未计入已证实的性能。 [NVIDIA RTX 团队，NRD 4.18.0 的采样及降噪分辨率](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#iq-vs-performance-tracing-and-denoising-resolution) · [NVIDIA RTX 团队，RTXGI 2.9 NRC Guide 的查询、训练和解析职责](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-6-query-and-train)

原始日志和截图为本机 `artifact/lumenfold-three-gi/budget-{100,85}-nrc.{log,png}`，等像素裁切对照为 `nrc-budget-compare.png`。隔离实例的临时脚本为 `run-nrc-budget.ps1`。用户的游戏设置未参与修改。

## 原生 DLAA 与反射粗糙度上限

同一生产构建和庭院改用 NVIDIA DLAA，运行库文件版本 310.9.16.0。两档实际报告为 `SuperResolution(Dlaa)`，NRC、SIGMA、漫射 REBLUR 和镜面 REBLUR 全部启用。反射采样率 25%，内部和输出尺寸均为 1920 × 1080。只改变已暴露的 `reflect_rough`，从 0.85 降到 0.80。Lumenfold 的基础不透明方块粗糙度为 0.82，玻璃和水的基础值为 0.04、0.065。这一档可以检查庭院大面积粗糙接收面的专用反射开销。超出阈值的表面保留直接镜面照明，额外反射射线跳过。上限分流也见 Epic Games 的 UE 5.9 指南。本次沿用 Tileink 已有实现。 [Epic Games，Lumen 反射粗糙度阈值](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine#lumen-reflection-roughness-threshold)

| 最大反射粗糙度 | 游戏 FPS | 游戏 P95 | GPU 均值 | GPU P95 | 设备显存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0.85（默认） | 131.92 | 8.65 ms | 7.175 ms | 7.606 ms | 2931 MiB |
| 0.80 | 153.02 | 7.49 ms | 6.164 ms | 6.422 ms | 2929 MiB |

0.80 档节省 1.011 ms GPU 时间，距 180 FPS 的平均游戏帧间隔还差 0.98 ms。等像素裁切中玻璃轮廓保持，池沿顶面和地砖出现更明显的细颗粒。玻璃与灯裁区以及池沿与地砖裁区相对 0.85 的 RGB8 平均绝对通道差分别为 1.41、5.99，两处 P95 分别为 5、20。整图第一人称皮肤随离线会话变化，裁区不包含手部。此档作为手动性能取舍，默认仍为 0.85。未验证运动、其他资源包和其他场景。原始日志与截图为 `budget-dlaa-nrc.{log,png}` 和 `budget-dlaa-rough80-nrc.{log,png}`，对照为 `nrc-dlaa-roughness-compare.png`，均在本机上述产物目录。

## NRC 漫射棋盘格

以 Tileink `ee21bce35` 和 Lumenfold `f99df03` 为基线，使用同一个候选构建与支持棋盘格的 NRD ABI 7 对照 100% 和 50%。RTX 4090／621.47、硬件求交、原生 1920 × 1080 DLAA、反射粗糙度上限 0.85 和 25% 反射采样下限。庭院用 Vulkan、相同的 6 区块、曝光和 239,408 个三角形，确认 SIGMA、漫射与镜面 REBLUR 都实际开启。Bistro 使用既有 Outside 固定机位、曝光、六个光学事件和 191,446 个 OMM 三角形，DX12 自动加载 Agility 620 与 DXC 1.8.2502.8。有漫射及镜面 REBLUR，场景未提供单独的主方向灯，SIGMA 实际为 Off。Bistro 取 60 帧预热后的 120 帧 GPU 时间，庭院取第二组游戏 120 帧和最后 120 帧的 GPU 时间。

Tileink 独立实现了相位坐标、紧凑派发和信号打包。半宽派发计算相邻两个像素中匹配相位的一点，隔帧换相位。保留每个原训练种子，NRD 作用范围外也保留完整采样。SDK 的查询记录和最终输出仍在全尺寸布局中。局部灯仍逐像素计算，REBLUR 以全尺寸几何和运动引导重建含该漫射直接光和 NRC 的紧凑输入。档位默认 100%，在旧桥、没有漫射 REBLUR 或非 Beauty 视图时实际继续全率。棋盘格在 NVIDIA 原版的 NRD 4.18 中实现，此处直接调用 SDK。 [NVIDIA RTX 团队，NRD 4.18.0 棋盘格信号](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#iq-vs-performance-tracing-and-denoising-resolution) · [相位和输入协议](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)

| 场景与口径 | 100% | 50% |
| --- | ---: | ---: |
| 庭院客户端 FPS | 132.40 | 133.85 |
| 庭院客户端 P95 | 8.65 ms | 8.52 ms |
| 庭院 GPU 均值 / P95 | 7.138 / 7.439 ms | 7.038 / 7.333 ms |
| 庭院设备显存 | 2929 MiB | 2971 MiB |
| Bistro GPU FPS | 67.60 | 68.33 |
| Bistro GPU P95 | 16.532 ms | 16.510 ms |
| Bistro 设备显存峰值 | 5771.0 MiB | 5784.9 MiB |

庭院 GPU 均值省 0.100 ms，离 180 FPS 的客户端预算还差约 1.92 ms。Bistro 固定机位整图与 100% 的平均 RGB8 通道差是 1.58，P95 为 5。菜单、柱脚和门口局部阴影仍可见。该差值衡量两个实时档位之间的采样和重建变化。固定机位的游戏图和 Bistro 输出分别是 `nrc-checkerboard-courtyard.png` 和 `nrc-checkerboard-bistro.png`，原始日志与图保存在本机 `artifact/lumenfold-three-gi`。

在 0.85 档加入阶段时间戳单独复测。GPU 整帧 7.347 → 7.243 ms。NRC 追踪阶段 0.654 → 0.768 ms，SDK 更新与查询阶段 0.989 → 0.821 ms，漫射打包和 REBLUR 合计 0.617 → 0.562 ms。GI 追踪派发宽度减半，仍需处理每格训练种子及未采样像素的记录。这次的时间戳显示省下的工作主要落在 SDK 阶段；追踪反而增加 0.114 ms。该阶段尚无单独的射线数、寄存器或波前分歧计数。带时间戳日志为 `checker-profile-{0,1}-nrc.log`，前面的 FPS 采用普通构建。

早期隔离桥构建在受限 MSBuild 子进程启动处停住，改用本机编译后完成。Bistro 第一次启动的独立回放未找到本机 DXC，没有产生计时。将已经安装的编译器放到回放程序的自动发现目录后再测，两个档使用同一套依赖。首次运动采集误用了含实体测试墙的轨迹场景，该数据不进入原庭院的画质判断。

### 运动与灯旁亮度波动

回到同一 239,408 三角形庭院。保持原生 DLAA、三路 NRD、反射上限和曝光，分别取 100%、50% 和 100% 绕过网络预测的 120 个连续帧。每次在世界渲染 240 帧后开始，同一轨迹先固定 24 帧，再横移最多 0.9 个方块，前后移动最多 1.5 个方块。无预测诊断在隔离构建把训练预热设为支持的 4096 帧，采集期间执行原有漫射后缀求值，仍维持 SDK 会话，直接光与降噪设置一致。初次用超界预热数被设置校验拒绝，修正后再采。逐帧读回与性能短测分开。

固定机位在玻璃、发光块与周围墙面、池沿和阴影的裁区，三档相邻帧显示亮度差的 P99 分别约 0.93、1.00 和 0.79 个 RGB8 亮度级，三个裁区都没有超过 12 级的单像素跳变。运动段同机位配对的亮度差均值，50% 相对 100% 在玻璃灯区约 0.73 级，在池沿和地面阴影约 0.86 级。对两个档位的同帧差作相邻帧差分，固定偏色在计算中抵消，两个裁区的差分绝对值 P95 分别约 0.93、1.00 级。抽查画面保留了池沿细阴影，未观察到新出现的明显颗粒或闪斑。

玻璃上部在前后移约 1.5 个方块时出现宽亮带和反光变软。无预测对照在同一机位、同一阶段也出现，因此该变化可由网络预测之外的光学或重建环节产生。固定取景未复现用户描述的灯旁突然亮斑，暂无依据将其归因于 NRC 训练或 Tileink 的某一段实现。NRC 论文说明训练和查询估计间接辐射，Tileink 的合成另外保留独立的直接光、自发光及镜面分量。 [Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller，Real-Time Neural Radiance Caching for Path Tracing，2021](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [NVIDIA RTXGI 2.9 NRC Guide](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-6-query-and-train)

连续帧对照为本机 `nrc-checkerboard-motion.webp`（慢放）、`nrc-checkerboard-motion.png`（等像素裁切）、`nrc-checkerboard-motion-metrics.json` 和 `nrc-checkerboard-motion-aligned.json`。

### 反射粗糙度上限 0.80 的复测

按修正后的配置将最大反射粗糙度设为 0.80，继续使用原生 1080p DLAA 和 NRC。庭院的两个档位都实际开启 SIGMA 和两路 REBLUR。游戏先完成两个固定机位计时窗口，再从第 450 帧开始读回同一条 120 帧轨迹。表内庭院 FPS 和 P95 来自读回前的第二个 120 帧窗口。Bistro 沿用上面的 DX12 静态配置和 120 帧 GPU 计时，没有单独的主方向灯，保留两路 REBLUR。现有的 `Reflections::max_roughness` 和 `NrcGi::checkerboard` 被独立控制，其他参数按前面的配置。

| 场景、反射上限 | 100% FPS / P95 | 50% FPS / P95 |
| --- | ---: | ---: |
| 庭院 Vulkan，0.80 | 150.74 / 7.88 ms | 156.21 / 7.31 ms |
| Bistro DX12，0.80（GPU） | 67.88 / 16.568 ms | 67.12 / 16.505 ms |
| Bistro DX12，0.85（GPU） | 67.60 / 16.532 ms | 68.33 / 16.510 ms |

庭院 50% 档平均帧间隔为 6.402 ms，距 180 FPS 仍差 0.846 ms。Bistro 单独改 0.80 时，整图平均绝对通道差为 0.42 个 RGB8 级，P95 为 1；车身、街面、橱窗及菜单局部裁区的平均差为 0.14–0.40 级。随后打开棋盘格，和 0.80 全率图的平均全图差为 1.59，P95 为 5。车身反光和菜单脚下细阴影在静态图中仍清楚。此阈值只会使粗糙度超出上限的表面跳过专用反射追踪；不同场景的收益取决于这部分接收面的覆盖与光路。 [Epic Games，UE 5.9 Lumen 反射预算说明](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine#lumen-reflection-roughness-threshold)

0.80 下仍有池沿颗粒，100% 和 50% 的运动裁区都能看到。三个静止裁区的相邻帧亮度差 P99 均约 1 个显示亮度级，依然没有超过 12 级的像素跳变。前后移动的玻璃亮带在全率、50% 及绕过预测的三档同样出现。Bistro 静态对照保存在本机 `nrc-rough80-bistro.png`，庭院逐帧等像素对照和慢放为 `nrc-checkerboard-rough80-motion.png` 和 `nrc-checkerboard-rough80-motion.webp`。Bistro 的运动泛化不在这次取样范围内。

### 庭院玻璃亮带的逐阶段诊断

基线为 Tileink `31193e76e` 和 Lumenfold `7fb3950`。使用庭院 Vulkan、RTX 4090、原生 1080p DLAA、三路 NRD、0.80 反射粗糙度上限和 100% NRC 漫射率，在同一条 120 帧移动轨迹上读回光照与重建阶段。首轮临时读回重复消费了 GPU 回执，只取到静止帧。修正读回后完成全部帧，以下数据取自恢复后的诊断。同步读回改变了帧间时序，诊断窗口用于同帧归因。

在最接近玻璃的第 87 帧，折射后的亮暗格线在光学合成中仍可区分。以画面坐标 `x=990..1009, y=283..286` 的暗格边缘为例，线性亮度中位数从光学合成的 0.0276 升到镜面 REBLUR 后、DLAA 前的 0.4993，DLAA 后为 0.5142。这个区域的 NRC 输出和基础光照均为零。光学记录显示主要的接收面照明链接属于透射分支。绕过 NRC 网络预测的原始录像也复现亮带。

当前实现把反射和透射合并到一个镜面信号。在 NRC 等逐像素 GI 下，玻璃后接收面的替换引导未启用。这些亮暗格在 REBLUR 中沿用连续的玻璃表面深度和运动，无法表达玻璃后的边界。这解释了亮度为何会在镜面重建时越过格线。空间滤波与历史复用的各自贡献尚未分离。两侧发光块及周围墙面在 24 张固定机位连续帧中的相邻帧亮度差 P99 约为 1–1.6 个显示亮度级，未复现突然亮斑。此次使用已有渲染管线和诊断构建，未修改正式光照算法。 [NVIDIA RTX 团队，NRD 4.18.0 的引导与输入协议](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#inputs) · [NVIDIA RTX 团队，RTXGI 2.9 的 NRC 解析阶段](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-7-the-resolve-pass)

本机 `artifact/lumenfold-three-gi` 中的 `nrc-lamp-reblur-closeup.png` 和 `nrc-lamp-stages.png` 为逐层对照。原始读回、客户端日志和逐像素统计分别为 `lamp-layer-taps-v2`、`lamp-layer-v2-nrc.log` 和 `nrc-lamp-stage-analysis.json`。

### NRC 下的玻璃接收面引导

沿用 Tileink 已有的主表面替换。清晰透射命中的第一个漫反射占优表面进入现有漫射 REBLUR，使用该表面的法线、表观深度和上帧位置。玻璃前表面的反射照常走现有镜面 REBLUR。接收面通道保留点程序的材质和透射路径回调，体积距离继续用实际光程。表观深度沿用近轴近似。未找到有效接收面时继续由光学管线处理。

第一轮尝试复用了点程序禁用条件，导致庭院没有实际启用接收面替换。其第 87 帧目标暗格亮度中位数仍约为 209 个 RGB8 显示亮度级。后续版本保留点程序并将相应回调接入透射追踪。NVIDIA RTX 团队的 NRD 4.18.0 文档用于核对替换点的引导和材质解调。NRD Sample 主线用于对照透射与不透明重建的分层设计。RTXGI 2.9 指南用于区分 SDK 漫射解析与接收面着色。沿用本仓库 D1、D81 的实现，未移植样例代码。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements) · [NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample/blob/main/README.md) · [RTXGI 2.9 NRC Guide](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-7-the-resolve-pass)

只替换有效接收面时，近机位仍有亮带。第 87 帧坐标 `(1000,283)` 已使用接收面引导，镜面 REBLUR 输入线性亮度为 0.0147，输出升到约 0.577。相邻未替换像素的原始透射仍进入了镜面过滤，诊断中对应晚于第一层的全内反射和透射未命中。随后把这类未替换的清晰透射和额外光学分支独立合成，保留其原始传输。镜面 REBLUR 单独处理反射。回退透射复用已经结束生命周期的 NRC 前缀纹理，不增设 NRD 会话。

分开后第 87 帧暗格的显示亮度中位数由 209.07 降至 73.95，旁边亮格为 216.84 → 219.31。独立合成的亮格仍有少量高频颗粒，继续用实际采到的微表面法线展开后续光滑全内反射，并沿用光学追踪中该反射的吞吐量。第 83、87、91 帧上部裁区相对 3 × 3 中值的绝对差 P95 由 7.71、7.38、7.59 降至 3.29、3.52、3.52 个 RGB8 显示亮度级。最终第 87 帧暗格和亮格的亮度中位数分别为 74.74 和 218.13。绿色叶纹及玻璃前表面的反射在逐帧对照中可见。没有唯一接收面的清晰透射独立合成，其余粗糙光学路径继续采用原有估计。

以 `f64f3b654` 为基线，使用同一庭院 Vulkan 种子、RTX 4090、原生 1920 × 1080 DLAA、完整 NRC 漫射采样、SIGMA、两路 REBLUR 和 0.80 反射粗糙度上限。固定曝光和天气，使用同样的 6 区块和 239,408 个三角形。基准在预热后每版重复三次同一条 120 帧轨迹，收集 357 个客户端帧间隔，关闭逐帧截图和阶段计时。

| 庭院移动 | 平均 FPS | 平均帧间隔 | P95 帧间隔 |
| --- | ---: | ---: | ---: |
| 基线 | 151.46 | 6.603 ms | 12.861 ms |
| 接收面引导及分层 | 144.43 | 6.924 ms | 13.551 ms |

这一轮移动平均增加 0.321 ms，FPS 下降 4.64%。起动机位沿用隔离世界上次保存的玩家位置，两轮分别为 Z 17.483 和 Z 16.958。采样区间均由脚本从固定机位 `(0.5, 65, 17.5)` 开始同一路线。表内未混入起动和静止预热窗口。原始日志为 `sheet-bench-{before,after}-nrc.log`。

本机对照为 `artifact/lumenfold-three-gi/nrc-transmission-courtyard-compare.png` 和 `nrc-transmission-courtyard-motion.webp`。Vulkan 的 NRC 快照补上 `glass_refracted_receiver_motion`。该用例的 Cycles 5.3.1 参考以 8192 SPP、OptiX 和 OIDN 烘焙一次。

闭合玻璃快照发现，只有反射的首段会把声明中的透射输出优化掉，因而未通过 SPIR-V 绑定验证。透射纹理随后只绑定给统一光学着色器或消费玻璃队列的续追着色器。庭院的点程序使用统一光学着色器，复跑快照所需的分派绑定修正未改变其测量路径。

修正后生成并检查 `glass_refracted_receiver_motion`、`vitrine_clear` 和 `vitrine_frosted` 的 Vulkan NRC 快照。新场景的玻璃边缘暗框消失，背后明暗分界仍在。与只提供接收面引导的候选相比，透明展柜平均每通道变化 0.11 个显示级，毛玻璃逐像素一致。装置的倒影和灯亮度见 `nrc-transmission-snapshot-review.png`。

### 砂岩柱发光块的逐帧亮度

在 `7e6815fd8` 的庭院 Vulkan 构建上，沿用原生 1080p DLAA、NRC 100%、SIGMA 和两路 REBLUR、反射粗糙度上限 0.80。读回同一轨迹上的 G-buffer 自发光、局部灯采样、NRC、REBLUR 和 DLAA 前后信号。以左侧发光块内、周围不发光的砂岩各作一个裁区。前 24 帧机位不动，逐帧对应同一屏幕像素。诊断对照把主射线的亚像素抖动固定为零，同时向 DLAA 传入相同的零抖动。该对照只用于隔离原因。

固定机位的灯芯，自发光的相邻帧像素差 P99 为 9.707（线性 HDR）。DLAA 前为 9.478，DLAA 后降至 0.104，游戏截图约为 0.86 个 RGB8 亮度级。锁定亚像素位置后，自发光逐像素不变。Tileink 的点采样材质入口用 `floor(uv × atlasExtent)` 读单个纹素，发光颜色直接乘上纹素。亚像素位置一变，灯芯就可能跳到颜色和亮度落差很大的另一纹素。相机移动时，即使锁定抖动，视线也会跨过纹素。先前绕过 NRC 预测的对照对发光块成片亮度的帧间变化影响很小。以上证据确认发光块纹理有时间混叠，不能用来判定所有灯光闪烁的原因。

灯旁砂岩的自发光为零。固定机位局部直接光采样相邻帧线性亮度差 P99 为 15.04，漫射 REBLUR 输出降至 0.041，成片为 1.79 个显示亮度级。关闭采样位置抖动后仍有直射光方差，成片降至约 1.07 个显示亮度级。这次没有观察到整块砂岩随灯芯同时显著变亮。独立路径读回和对照见本机 `courtyard-lamp-jitter-comparison.png`、`courtyard-lamp-jitter-measurements.json`、`opaque-lamp-{current,zero}-nrc.log`。

参考 NVIDIA 2025 年公开发布的《DLSS Programming Guide》§3.5–3.7 核对高频纹理、亚像素抖动和运动矢量。NRD 4.18 的输入协议用于解码漫射通道，RTXGI 2.9 的 NRC Guide 用于区分漫射预测及合成。这里没有改变时间重建、降噪、素材或光照估计。 [DLSS Programming Guide](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS_Programming_Guide_Release.pdf) · [NRD 4.18](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#inputs) · [RTXGI 2.9 NRC Guide](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-7-the-resolve-pass)

#### 发光纹理的候选处理

Tomas Akenine-Möller 等在《Texture Level of Detail Strategies for Real-Time Ray Tracing》（2019）比较光线微分和光线锥，在《Improved Shader and Texture Level of Detail Using Ray Cones》（2021，2022 修订）说明 Minecraft with RTX 使用光线锥估算纹理足迹。Matt Pharr、Wenzel Jakob、Greg Humphreys 的《Physically Based Rendering》第四版（2023）§10.4.4 给出按纹理坐标导数过滤缩小纹理的方法。对本例可据此从像素的 UV 足迹估算对发光纹素的覆盖，邻近观察时仅对足迹穿过纹素边界的像素做线性 HDR 覆盖积分，远处再使用按贴图隔离的 mip 链，以保留像素风格并抑制时间混叠。该方案仍待跑动验证。 [Ray Tracing Gems](https://research.nvidia.com/publication/2019-03_texture-level-detail-strategies-real-time-ray-tracing) · [JCGT](https://jcgt.org/published/0010/01/01/) · [PBRT §10.4.4](https://www.pbr-book.org/4ed/Textures_and_Materials/Image_Texture#ImageMapFiltering)

Matt Pharr、Bartlomiej Wronski、Marco Salvi、Marcos Fajardo 的《Filtering After Shading With Stochastic Texture Filtering》（2024），以及 Bart Wronski、Matt Pharr、Tomas Akenine-Möller 的《Improved Stochastic Texture Filtering Through Sample Reuse》（2025），用来核对着色后过滤与放大纹理的残余闪动。Tomas Akenine-Möller、Pontus Ebelin、Matt Pharr、Bart Wronski 的《Collaborative Texture Filtering》（2025）进一步评估了跨 GPU 线程复用解码纹素。NVIDIA RTXPT 样例采用光线锥选 mip，随机纹理过滤通过 RTXTF 提供且默认关闭。此次只评估可行性，常规发光贴图优先考虑确定性的覆盖积分，随机纹理过滤适用于复杂材质或解码代价很高的贴图。 [I3D 2024](https://research.nvidia.com/labs/rtr/publication/pharr2024stochtex/) · [I3D 2025](https://research.nvidia.com/labs/rtr/publication/wronski2025quadcomm/) · [HPG 2025](https://research.nvidia.com/labs/rtr/publication/akeninemoller2025collaborative/) · [RTXPT](https://github.com/NVIDIA-RTX/RTXPT) · [RTXTF](https://github.com/NVIDIA-RTX/RTXTF/blob/main/README.md)

### 玻璃后接收面派发的开销

基线为 `7e6815fd8`。庭院 Vulkan 使用 RTX 4090（621.47）、1920 × 1080 DLAA、100% NRC、SIGMA、双路 REBLUR、0.80 反射粗糙度和 6 区块。三次 120 帧移动轨迹合计 357 个客户端帧间隔。GPU 阶段计时取最后 120 帧。候选保持当前像素队列、接收面光路、采样及引导。

| 阶段计时构建 | 接收面阶段均值 | GPU 整帧均值 | GPU P95 | 客户端 FPS / P95 |
| --- | ---: | ---: | ---: | ---: |
| 全屏 RayGen | 0.394 ms | 6.678 ms | 6.973 ms | 140.90 / 14.091 ms |
| 全屏计算着色器内联硬件求交 | 0.283 ms | 6.567 ms | 6.924 ms | 143.92 / 13.848 ms |
| 按队列长度间接派发的内联求交 | 0.274 ms | 6.542 ms | 6.875 ms | 142.42 / 13.735 ms |
| 内联求交并编译掉接收面镜像分支 | 0.281 ms | 6.551 ms | 6.832 ms | 143.33 / 13.817 ms |

间接派发首版因常量缓冲区的资源名与 SPIR-V 绑定声明不一致而被拒绝，修正后完成整条轨迹。比普通计算派发只再省 0.009 ms，客户端平均帧间隔更长。单独编译掉只接受透射材质的队列中不可达的镜像分支，接收面阶段只再省 0.002 ms。两种候选均未采用。驱动报告的最后 120 帧设备内存估计为 3187 MiB（RayGen）、3037 MiB（普通及间接内联）和 2980 MiB（内联及移除镜像分支）。原始日志为 `receiver-stage-{detail,inline,indirect,indirect-v2,dielectric}-nrc.log`。

保留 Vulkan 的普通内联硬件求交。另用关闭阶段计时和截图的客户端回放，在同一起始机位 `(0.5, 65, 17.5)` 重测，平均帧间隔为 6.921 → 6.817 ms，FPS 为 144.48 → 146.68，P95 为 13.509 → 13.302 ms。追回约 0.104 ms。与前一轮量出的 0.321 ms 修复成本比较，尚有约 0.217 ms 的差额。DX12 继续使用原有入口，此次没有测其帧率。原始日志为 `receiver-final-{before,inline}-nrc.log`。

重跑 Vulkan 的 `glass_refracted_receiver_motion`、`vitrine_clear` 和 `vitrine_frosted`。前两项相对优化前的平均绝对通道差分别为 0.00064 和 0.00214 个 RGB8 级，毛玻璃逐像素一致。移动场景有 16 个像素的任一通道差超过 2 级，最大差 22 出现在折射边缘，检查整图和边缘未发现新增亮带。三项相对固定 Cycles 参考的平均误差变化均小于 0.0001 个 RGB8 级。本机并排图为 `receiver-inline-snapshot-comparison.png`。

参考 Juha Sjoholm（NVIDIA，2022）的《Best Practices for Using NVIDIA RTX Ray Tracing》核对不同射线入口与每射线工作量，参考 Khronos Vulkan 规范核对 GPU 端派发参数和 `rayTracingPipelineTraceRaysIndirect` 的独立能力要求。试验中的计算间接派发复用 Tileink 自己的队列计数与运行时，未引入 SDK 或示例代码。 [NVIDIA](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Khronos 计算派发](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdDispatchIndirect.html) · [Khronos 射线派发](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdTraceRaysIndirectKHR.html)

### 灯桥镇观景台的透射闪点

基线为 `1e91a0017` 的本机 Lumenfold Vulkan 构建。取玩家保存的观景台机位，时间和曝光固定，复用原生 1920×1080 DLAA、全率 NRC、三路 NRD 及 0.80 的反射粗糙度上限。每版读回同一机位的 24 张连续帧，随后横向移动 0.20 格并另取 24 帧。逐帧读回用于归因，帧间隔不能用于性能比较。

成片之前，木顶三个裁区内的亮度变化与回退透射亮度变化的相关系数为 0.981–0.993。木顶最强的 1% 帧间跳变全部至少有一帧未使用玻璃后接收面，其中 83.15% 的跳变两帧都落在回退。原始 NRC 预测缓冲在这三个裁区为零，前表面反射 REBLUR 的帧差也远低于问题信号。回退透射已在庭院修复中与前表面反射分层，合成时绕过镜面 REBLUR。保留这个分层以避免亮带重现。

对于木顶这类粗糙电介质，原入口用法向入射反射率 F0 和漫反射颜色的亮度作比较。暗纹素的颜色低于 F0 时，真实接收面失去漫射 REBLUR 的引导。仅在已有反射粗糙度规则也跳过单独高光追踪的非金属接收面取消此拒绝。透射端照旧使用真实接收面的深度、法线和运动。沿用原有采样和反弹设置以及 NRD 参数。实际光路工作量随命中变化，这轮没有测性能。按本轮配置，左侧和中间裁区的接收面覆盖率约为 58% → 100% 和 62% → 100%。成片相邻帧亮度差的 P99 以 8 位显示亮度级计是 11.72 → 1.07、5.93 → 0.93 和 2.65 → 2.00。右侧灯边仍有残余变化。实拍前后对照为本机 `artifact/lumenfold-three-gi/minecraft-scene-review/town-glass-comparison.png`。

原生像素坐标 `x=466..965, y=155..254` 内，绝对亮度差超过 12 级的像素-帧对由 7581 降为 79。余下的跳变都在中位显示亮度高于 180 的区域周围 6 像素内。去掉该区域后，同机位帧差 P99 为 8.99 → 1.00。右侧灯边的具体剩余光路未单独定位。

新增 `glass_dark_rough_receiver`，以薄玻璃、两块不同颜色的粗糙介电板和两盏小面灯复现光路。Cycles 5.3.1 在 OptiX 上以 8192 SPP 和 OIDN 烘焙一次参考。DX12（实际加载 Agility 620）和 Vulkan 的 NRC 快照相对该参考的每通道平均绝对差分别为 1.6983 和 1.6984 个 RGB8 显示级。两端的 `glass_refracted_receiver_motion` 以及 Vulkan 的 `vitrine_clear` 和各自已跟踪的 NRC 图逐像素相同。DX12 的 `vitrine_clear` 首次记录 NRC 图，与固定参考的每通道平均绝对差为 2.4124 个 RGB8 显示级。

依据 NVIDIA RTX 团队的 NRD 4.18.0 引导输入协议和 Alexey Panteleev（NVIDIA，2020）的主表面替换方法复核降噪的接收面归属。对照 NVIDIA RTX 团队的 NRD Sample 主线关于分开的透射合成和 L1/L2 缓存。样例的缓存策略未引入。Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller（2021）的 NRC 论文用于区分缓存预测与透射端灯光估计。此处独立调整 Tileink 的接收面分类。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample/blob/main/README.md) · [NRC](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/)

### 发光贴图的像素覆盖过滤

从 `5d37ffec0` 开始修复庭院发光块的单纹素闪动。基于上面列出的 Akenine-Möller 等 2021 年光线足迹方法和 Pharr、Jakob、Humphreys《Physically Based Rendering》第四版 §10.4.4，独立实现点纹理的确定性覆盖积分。Wronski、Pharr、Akenine-Möller 2025 年论文用于评估随机纹理过滤，1 SPP 的这里没有采用随机选纹素。NVIDIA 2025 年 DLSS 集成指南用于核对亚像素偏移的符号与坐标。 [光线足迹](https://jcgt.org/published/0010/01/01/) · [PBRT](https://www.pbr-book.org/4ed/Textures_and_Materials/Image_Texture#ImageMapFiltering) · [I3D 2025](https://research.nvidia.com/labs/rtr/publication/wronski2025quadcomm/) · [DLSS 集成指南](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS_Programming_Guide_Release.pdf)

混合管线主表面 G-buffer 用已有 UV 微分估算一像素的轴对齐覆盖范围，并用已有相机抖动把发光足迹还原到像素中心。足迹全部处于已有纹素时复用其颜色，跨界才按面积混合线性 RGB。远处按足迹选预滤 mip，限制在完整覆盖同一子贴图的级数内。Lumenfold 按 Vulkan 1.3 的图像复制协议复用游戏生成的 mip，在资源重载时复制全页，动画更新时只复制对齐的变化矩形。此实现只过滤可见的贴图自发光颜色，选灯、阴影、发光遮罩回调、反射、全路径和各降噪器沿用原配置。 [Vulkan 图像复制规范](https://docs.vulkan.org/refpages/latest/refpages/source/vkCmdCopyImage.html)

最小场景 `point_emission_motion` 暂移相机观察两个单独的子贴图。近处高对比图案仍可辨，远处蓝色图案使用 mip；两个子贴图边界共存。Cycles 5.3.1 的 8192 SPP OIDN 参考图只烘焙一次。Vulkan NRC 快照以及邻近的普通材质用例 `mirrored_uv_normal` 通过。截图对照见 `artifact/lumenfold-three-gi/emission-fixture-preview.png`。

庭院使用原生 1920×1080 DLAA、NRC 漫射 100%、SIGMA 和两路 REBLUR、0.80 反射粗糙度上限，以及同一条 120 帧轨迹。按与灯面相同的世界坐标对齐后，左右灯芯相邻帧显示亮度差 P95 约为 2.02 → 1.72、2.06 → 1.77 个 RGB8 级。灯旁砂岩的同一统计约为 1.25 → 1.25、1.23 → 1.23。逐帧图和统计分别为 `courtyard-emission-motion.webp` 与 `emit-filter-motion-metrics.json`。

使用同一份 ABI 21 试验构建通过启动时控制是否挂载发光图集进行 A/B。Vulkan 使用 RTX 4090（621.47）、239,408 个三角形和 6 区块。关闭读回及阶段计时后采三遍轨迹，357 个有效客户端帧间隔，平均为 6.796 → 6.885 ms，147.15 → 145.24 FPS，P95 为 13.342 → 13.887 ms。原始日志为 `emit-filter-speed-{base,new}-nrc.log`。

同构建将方块的发光映射和能量系数在载入阶段设为零，保留同一几何、相机及重建配置。即使宿主挂载发光图集，材质调色板也专门化为不带覆盖过滤和 mip 页的着色器。带阶段计时的纯非发光对照，几何及储样为 0.526 → 0.514 ms，GPU 平均整帧为 6.309 → 6.285 ms，GPU P95 为 6.566 → 6.580 ms。客户端平均为 6.591 → 6.654 ms，P95 为 12.999 → 13.457 ms。此短测未检测到普通着色的 GPU 增量，客户端帧间隔仍有波动。原始日志为 `emit-ordinary-{base,new}-nrc.log`。

首轮覆盖过滤后，固定机位下灯芯原始自发光的相邻帧差 P99 从 9.529 降为 0.00419（线性 HDR），DLAA 输入仍约 0.381。扣除自发光和原始直接光后，基础合成残差与原单点纹理变化的皮尔逊相关系数为 0.99983。漫射 REBLUR 的该区域输出本身基本稳定，基础合成仍用单纹素底色调制它。进一步试验仅给复用同一张点纹理的不透明非金属、非透射发光面复用已过滤的颜色。此处参考 Pharr、Jakob、Humphreys（2023）PBRT 第四版 §9.2 的漫射反射对反射率的线性依赖，并沿用 Pharr 等（2024）关于过滤与非线性着色顺序的分析。 [PBRT 漫射反射](https://www.pbr-book.org/4ed/Reflection_Models/Diffuse_Reflection) · [I3D 2024](https://research.nvidia.com/labs/rtr/publication/pharr2024stochtex/)

复用覆盖结果后，固定机位的 DLAA 输入相邻帧差 P99 为 0.0965。基础合成扣掉发光后的变化与原始直接光缓冲相关系数达到 0.9994，进一步扣掉直接光后的残差 P99 为 0.00316。移动成片左右灯芯为 2.02 → 1.70 和 2.06 → 1.75 个 RGB8 级，灯旁砂岩基本持平。该版实测 140.63 FPS，平均 7.111 ms，P95 14.631 ms。同一轨迹的相机和画质配置保持一致，首个帧率基线使用禁用新分支的桥接构建，最终版本使用正常发布构建。发光表面的覆盖积分会增加成本；普通着色对照上面的数值独立报告。原始文件为 `emit-filter-shared-layer-nrc.log`、`emit-filter-speed-shared-nrc.log`、`emit-filter-stage-metrics.json` 和 `courtyard-emission-shared-motion.webp`。

最终在 DX12（Agility 620）和 Vulkan 的混合 NRC 模式重跑了 `point_emission_motion` 与 `point_emission_diffuse_motion`，并检查了两端的原生 1080p PNG 和各自一次烘焙的 Cycles 8192 SPP 降噪参考图。常规材质的 Vulkan `mirrored_uv_normal` 同期用于检查相邻行为。双后端拼图为 `artifact/lumenfold-three-gi/emission-fixtures-backends.png`。

决定撤回。庭院交互复查中灯芯仍可见闪动，移动成片的改善不足以抵消额外帧耗时。覆盖积分实现及专用快照撤出工作树，原实现、测试图与补丁归档于本机实验目录。

## 庭院区块边界和池沿高光

基线 Tileink `5d37ffec0`、Lumenfold `7fb3950`。Vulkan RTX 4090（621.47），原生 1080p DLAA、NRC 全率、SIGMA 和两路 REBLUR、反射粗糙度上限 0.80、固定曝光晴天、6 区块。回放从 `(0.5,65,17.5)` 到 `(0.5,65,11.58)`，停留后俯视水池，再往回走，两次通过 Z=16。每个停留窗口取最后 44 个客户端帧间隔，GPU 提交和客户端帧间隔分开记录。

第一轮观察到 23 个慢原生调用，平均 520.02 ms，最长 586.92 ms。关闭 NRC 改用 Split RC 的控制组无相应停顿。带诊断的 NRC 对照记录了 22 次已有网络重建，反复发生在前后区块列逐帧替换时。首个新窗口超出原缓存 13 个单位的边界留量，之后已有缓存已包含场景，但新的加速结构没有沿用原身份，依然触发销毁和创建。重复配置本身仅约 17–19 ms，不能把半秒全部归给 SDK 配置。避免反复更换上下文后，两次跨界无慢调用，稳态池边 7.95 → 7.97 ms，水面俯视 10.64 → 10.60 ms。新世界或坐标代际变化仍重建，越出缓存时扩大实际超出方向的坐标域，保留原特征分辨率。原始日志为本机 `approach-{abi20,trace,fixed}-nrc.log` 与 `approach-control-split-rc.log`。

跨界还影响了图像历史。刚性的旧对象按稳定运动 ID、实际几何、材质和可见性映射前一帧，供 DLAA、NRD 和主表面运动使用。新对象没有旧变换，给重建提供出屏运动。在流送重排帧禁用 DI 和 ReSTIR GI 的旧储样、ORCA 的上一帧关联，避免把旧布局里的光源或接收面编号用在新布局。真实视角切换、换世界及坐标系重置仍会使全屏历史失效。

池沿斜视裁区 10 帧线性信号的逐像素标准差 P95 为直接光基础 0.1693、未滤局部灯漫射 1.6669、漫射 REBLUR 输出 Y 0.0153、光学反射为零、DLAA 前 0.1678、DLAA 后 0.0227。池沿材质粗糙度高于光学反射追踪上限，保有随机选灯产生的直接镜面高光。旧路径将它立即加到基础色，跳过镜面 REBLUR。新的非透射粗糙接收面将这笔辐射及同一可见性查询的距离交给现有镜面 REBLUR，只合成一次。无需混合不同事件的距离，也不增加反射光线或滤波会话。太阳光、解析灯、折射和已有反射路径仍走各自原有的信号。

首个信号路由候选只更新了着色器资源表，未更新阶段的参数计数，导致庭院在解析阶段退回原版。统一资源表后重复出图。在同一池沿裁区，单张成片对五点中值的亮度绝对差 P95 从 11.71 降至 2.07 个 RGB8 亮度级，均值从 118.43 到 122.43。该空间指标包含贴图，和上面的逐帧测量是不同指标。对照为 `courtyard-rim-specular-review.png`。路由启用时，多一个直接光 RGBA32F 平面，1080p 约 31.64 MiB。

联合修复的庭院回放在第 545 至 557 帧报告刚性表面重映射，连续保留可用的重建历史。两个过界段的全帧间隔均值为 8.07、8.21 ms，P95 为 15.80、17.14 ms，峰值为 16.23、20.25 ms。池边稳定取景 7.59 ms（131.75 FPS），俯视水面 10.42 ms（96.00 FPS）。这是带少量异步读回的画质回放，后两项用于描述同一路线。原始日志为 `approach-history-rim-v2-nrc.log`。此前只修缓存的候选日志仍保留用于区分两项问题。

用 DX12（Agility 620）和 Vulkan 单线程重跑 `rough_mesh_light_grazing`、`rigid_streaming_history` 与 `glass_refracted_receiver_motion`。两端均实际启用 NRC、REBLUR 和 DLAA。新增场景各自一次烘焙 Cycles 5.3.1、8192 SPP、OIDN 参考；输出与参考都是原生 1080p。两组新增场景的双后端平均每通道差低于 0.006 个显示级。相邻玻璃场景的 Vulkan 输出与原始快照逐像素一致。本机拼图为 `courtyard-regression-dx12-vulkan-cycles.png`。

对仅修缓存和联合修复分别抓取同一条轨迹跨界前后的第 9、12、22、39 帧。第 12 和 22 帧旧版碎石表面更粗糙，水面和墙缝细节也失稳。联合版在对应帧保留了墙缝与石材纹样。带逐帧截图时，两版前进段 P95 为 15.56、15.97 ms，最高 32.52、24.00 ms。回程段 P95 为 16.61、16.64 ms。对照为 `courtyard-chunk-crossing-review.png`，日志为 `boundary-review-{before,after}-nrc.log`。

- Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller，《Real-Time Neural Radiance Caching for Path Tracing》，2021，以及 NVIDIA RTX 团队 RTXGI 2.9／NRC 0.16 集成指南第 3 步。用于确认动态场景持续学习、坐标边界以及配置只在必要时更新。保留官方 NRC bridge，只修 Tileink 的生命周期。 [原论文](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [RTXGI 指南](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md)
- NVIDIA RTX 团队，NRD 4.18.0、NRD Sample、`vk_denoise_nrd` 和 DLSS 集成指南。用于核对镜面去材质辐射、对应的命中距离、解遮挡和运动方向。接入沿用已有 NRD 和 DLAA 会话，未移植样例。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample) · [Vulkan 降噪示例](https://github.com/nvpro-samples/vk_denoise_nrd) · [DLSS 集成指南](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS_Programming_Guide_Release.pdf)
- NVIDIA RTX Team，《Real-Time Path Tracing in Games》，2026 年 6 月，及 RTXDI 的降噪置信度和 GI 集成指南。用于核对保留背景历史与淘汰失效储样的区别。没有增加置信度纹理或新的跨帧缓存。 [白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md) · [RTXDI 置信度](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Confidence.md) · [ReSTIR GI 接入](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)
- Evgeny Makarov（NVIDIA，2023）、Juha Sjoholm（NVIDIA，2022）和 Khronos Vulkan 规范用于排查遍历与提交等待。对照复现后将修复定位在宿主 NRC 生命周期，并未改变加速结构的求交算法或 Vulkan 同步。 [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/) · [RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Vulkan 同步](https://docs.vulkan.org/spec/latest/chapters/synchronization.html) · [Vulkan WSI](https://docs.vulkan.org/spec/latest/chapters/VK_KHR_surface/wsi.html)

## 灯桥镇长距离移动与 NRC 流送范围

基线 Tileink `aa074e4d2`、Lumenfold 当前 `codex/hybrid-gi` 宿主。RTX 4090、NVIDIA 621.47、Minecraft Vulkan，原生 1920×1080 DLAA、NRC 全率、SIGMA 与两路 REBLUR、固定光照、六区块、反射粗糙度上限 0.80。隔离灯桥镇存档从观景台复现机位横越约 70 格再原路返回。取预热后的 3080 个客户端帧间隔，坐标随帧号推进。原实机两帧原生调用为 2080.30 和 1933.85 ms，Java 准备均约 2.3 ms，世界代次和几何原点不变。

基线在 X=-16.03 完整复现，跨界帧间隔 2300.12 ms。用带细分记录的宿主与桥再次复现，跨界帧间隔 2169.71 ms。BLAS/TLAS 及查询视图准备约 2.11 ms，桥对象和 SDK 上下文重新配置 4.42 ms。新网络首次 `QueryAndTrain` 调用阻塞 2150.49 ms，Resolve 0.03 ms。该处应用着色器和管线缓存没有新增文件或 DXC 编译。初始视距下 NRC 下界 X=-122，进入新区块后可命中的几何最小 X=-128，触发重新建网。在原路返回时，扩展后的边界已覆盖相同区块，未复现该停顿。原始日志为 `town-glass-fixed-live.log`、`town-travel-baseline.log`、`town-travel-diagnostic.log` 和 `town-travel-bridge-trace.log`。

在首次初始化时合并宿主声明的流送范围和实际光追几何。Lumenfold 按已有重定位距离、最大光追半径、完整末端区块和维度高度声明这个范围。场景不出界时保留 SDK 会话和已训练结果，原有区块增量与 BVH 更新机制照常运行。保持实际场景推导出的最小特征尺度，本例均为 0.05078125。正常设置不增加光线、可见性检查或缓冲纹理。实际换维度、改变分辨率或重建坐标原点仍有初始化。对未声明范围的宿主保留原来的推导行为。

修复版带相同阶段计时器的同路复验只建立一次网络。问题机位的帧间隔降至 13.33 ms。完整移动区间平均 8.74 ms、P95 17.47 ms、峰值 32.22 ms，超过 100 ms 的帧为零。正式本机库再次完成 3080 帧，原卡顿位置 13.10 ms，平均 8.84 ms、P95 17.63 ms、峰值 30.97 ms，超过 100 ms 的帧为零。首次遇到新范围时，诊断版预热阶段的 SDK 首次查询训练花了约 3.05 秒。测量针对移动中的阻塞，未把初始化计入往返统计。日志为 `town-travel-reserved.log` 和 `town-travel-release.log`。

在观景台用相同的分层读回和机位复测此前获确认的玻璃修复。各取 24 张固定帧的均值图，整图每通道平均绝对差为 0.19 个 RGB8 显示级。木顶远离亮边的相邻帧亮度差 P99 均为 1.00，超过 12 级的跳变为 79 → 82 个像素-帧对，全部在亮灯或亮边周围 6 像素内。玻璃后的接收面覆盖率一致。对照日志为 `town-glass-broad.log` 和 `town-glass-reserved-taps-v2.log`。

参考 NVIDIA RTX 团队 RTXGI 2.9／NRC 0.16 的重配置指南与 `ContextSettings` 声明，核对其范围需要容纳真实可命中几何、最小特征尺寸独立配置，以及渲染循环配置可能引发停顿。参考 Thomas Müller 等（2021）的 NRC 工作区分在线更新与网络重建。Juha Sjoholm（NVIDIA，2022）和 Khronos Vulkan 的加速结构与管线创建规范用于排查增量构建、着色器重编及队列等待，这些机制没有被改动。保留官方桥和网络实现，流送范围的计算和设置由 Tileink 与 Lumenfold 实现。 [RTXGI 使用指南](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-3-reconfiguration-on-a-per-need-basis) · [SDK 头文件](https://github.com/NVIDIA-RTX/RTXGI/tree/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Libraries/Nrc) · [NRC 论文](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [RTX 最佳实践](https://developer.nvidia.com/blog/best-practices-for-using-nvidia-rtx-ray-tracing-updated/) · [Vulkan 加速结构更新](https://docs.vulkan.org/refpages/latest/refpages/source/VkAccelerationStructureBuildGeometryInfoKHR.html) · [Vulkan 管线](https://docs.vulkan.org/spec/latest/chapters/pipelines.html) · [创建计算管线](https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateComputePipelines.html) · [队列等待](https://docs.vulkan.org/refpages/latest/refpages/source/vkQueueWaitIdle.html)

## 灯桥镇首次开启与同世界恢复

基线 Tileink `f42a4e26b`、Lumenfold `ead4ab3`。继续使用灯桥镇隔离存档和前一节设置。Minecraft Vulkan，RTX 4090（621.47）、原生 1080p DLAA、全率 NRC、SIGMA 和两路 REBLUR、反射粗糙度上限 0.80、六区块。记录 F8 请求到首个光追画面提交的 CPU 墙钟时间。关闭约三秒后在同一世界开启，使用相同的应用着色器、应用管线缓存和 NVIDIA SDK。系统呈现与显示器扫描时延未计。

| 试验 | 首次开启 | 同世界重新开启 |
| --- | ---: | ---: |
| 原版，应用缓存命中 | 6621.61 ms | 3269.11 ms |
| 保留驻留场景，应用缓存命中 | 6615.32 ms | 3.10 ms |
| 再测，暂停期间放置方块 | 6544.58 ms | 6.23 ms |
| 保留驻留场景，应用缓存目录为空 | 18294.68 ms | 2.47 ms |
| 正式本机库复测，应用缓存命中 | 6643.69 ms | 3.13 ms |

原版 F8 关闭时清空 Terrain 并重置整个渲染器。再次开启时 SDK 的 `Create` 加 `Configure` 约 17.37 ms，第一次 `QueryAndTrain` 在提交线程内阻塞 2793.02 ms。首次开启时 SDK 同一调用约 2.85–2.89 秒，热缓存下 Tileink 的混合光照提交总计约 4.20–4.24 秒，包含 SDK 调用。初始查询视图准备约 0.17–0.18 秒。第一次使用的其余时间包含视口、驱动和重建初始化，尚未对每项分别计时。应用缓存为空时，最慢的一项 DXC 编译约 7.81 秒，多个并发编译任务的单项耗时不能相加为帧耗时。

同世界暂停时保留驻留地形、GPU 加速结构、视口和 NRC 会话。原版在暂停期间绘图，Tileink 不提交光追帧。恢复前使用现有预算处理积攒的区块变更，丢弃 DLAA、NRD 和光照储样的跨帧历史。插入的金块在恢复首帧可见，仍使用第一次开启的场景代次，实际多上传一个区块段。关闭世界后释放地形和 SDK 会话。暂停保留混合渲染显存，未建立新的跨进程缓存。此修改优化同世界恢复，首次启动仍同步等待。原始日志 `town-start-{warm-baseline,preserve,preserve-edit,cold,production}.log` 在本地诊断目录。

核对 NVIDIA RTX 团队 RTXGI 2.9／NRC 0.16 的重配置指南及 Vulkan 头文件，区分上下文重配和首轮查询记录。Tim Cheblokov（NVIDIA，2023）的 PSO 指南、NVIDIA 的 *Vulkan Do's and Don'ts* 和 Khronos Vulkan 工作组的 *Pipeline Cache* 及管线规范用于核对 CPU 编译、设备管线缓存与后台预热。已采用的暂停恢复由 Lumenfold 独立实现，复用 Tileink 的时域重置和官方 NRC 桥。后台 PSO 预热是待验证的首次启动方向，本轮没有采用。 [RTXGI NRC 指南](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md) · [NRC 头文件目录](https://github.com/NVIDIA-RTX/RTXGI/tree/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Libraries/Nrc) · [PSO 指南](https://developer.nvidia.com/blog/advanced-api-performance-pipeline-state-objects/) · [Vulkan 指南](https://developer.nvidia.com/blog/vulkan-dos-donts/) · [管线缓存](https://docs.vulkan.org/guide/latest/pipeline_cache.html) · [管线规范](https://docs.vulkan.org/spec/latest/chapters/pipelines.html) · [Tileink 先前冷启动实验](../query-cold-start.md)

## 灯桥镇 ReSTIR GI 的玻璃透射引导

基线 Tileink `fe80bae5b`、Lumenfold `7b987b0`。使用隔离的灯桥镇副本、Vulkan RTX 4090（621.47）、原生 1920×1080 DLAA、ReSTIR DI 与 ReSTIR GI、SIGMA 及两路 REBLUR、固定曝光和天气、六区块、反射粗糙度上限 0.80。复用观景台回放的原始机位与 48 帧轨迹。前 24 帧固定，后 24 帧沿 Z 移动 0.20 个方块。同步读回只用于画质检查。

原版只在 NRC 分支运行独立透射接收面。逐像素 ReSTIR GI 跳过透射主表面，其后光学阶段将玻璃前方的镜面与后方透射一起送入镜面 REBLUR。把独立接收面移到漫射降噪前，逐像素 GI 共享同一入口。满足条件的透射复用漫射 REBLUR，无需添加另一个会话。玻璃前的镜面保留独立信号和原始引导。仍用现有采样、反弹和 NRD 参数。几何引导需重放已选光学路径，不能将新增引导派发算成独立蒙特卡洛样本。NRC 仍复用查询前缀纹理，其他逐像素 GI 按需分配一张全率 RGBA32F 光学中间纹理，原生 1080p 为 31.64 MiB。

保留只分流 REBLUR 的版本。右侧木顶的固定机位相邻帧亮度差 P99 从 1.72 降到 1.21 级，右灯周围从 4.42 降到 3.34 级。左灯周围从 1.14 升到 2.51 级。走动时木顶颗粒减少，书架纹理和灯形更清楚。用两版共用的 16 像素图块平移拟合配准后，书架和灯边的残差仍大于原版。这项度量同时包含纹理对比度、遮挡变化与残余闪动，无法单独量化闪动。光斑仍能在部分亮边和反光处看到。原始轨迹为本地 `town-glass-restir-before.rgba` 和 `town-glass-restir-after.rgba`。

另比较三种给最终 DLAA 增加折射引导的候选。第一种按确定性的界面反射和透射系数选虚像深度与运动。第二种保留发光端点的虚像几何，发光仍由光学合成给出。第三种保持玻璃深度，只替换运动。三种都复用一次 DLAA。它们在移动段降低了部分配准残差，静止机位灯边却有明显回退。带发光端点的两种试验中左灯 P99 分别为 21.07 和 18.27，均高于只分流 REBLUR 的 2.51。因这项回退，最终 DLAA 沿用原来的玻璃引导。

新增 `glass_transmission_receiver_layers`，含薄玻璃、两个深度的粗糙接收面、玻璃后面灯和玻璃前的蓝色反光。Cycles 参考只渲一张 8192 SPP OIDN 1080p PNG。新场景两端 ReSTIR GI 的 RGB8 平均绝对差为 0.0086 级。相对参考的均差分别为 DX12 1.9897、Vulkan 1.9910 级。蓝色前表面反光仍有颗粒。两端复跑 `glass_refracted_receiver_motion`、`vitrine_frosted` 和 NRC 的 `glass_dark_rough_receiver`，并在 Vulkan 复跑新场景的 ORCA + SHaRC。NRC 两端输出与原先跟踪的图逐像素一致。DX12 实际加载 Agility SDK 620。

接入参考 Alexey Panteleev（NVIDIA，2020）的主表面替换和单一 AA 运动的限制，NVIDIA RTX 团队的 NRD 4.18.0 引导协议，以及 RTXDI ReSTIR GI 指南的应用自有表面与 SDK 重采样边界。NVIDIA Streamline 团队的《DLSS Programming Guide》用于核对被弃用的最终 AA 深度和运动引导试验。Tileink 扩展已有透射接入和引导路径。Cycles 使用 Blender Authors 的 5.3.1 官方构建 `6dba84d904e6`。 [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements-psrs) · [RTXDI ReSTIR GI](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [Streamline DLSS](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS.md) · [Blender 构建](https://cdn.builder.blender.org/download/daily/)

## 灯桥镇红墙灯笼的斑块诊断

Tileink `78343a40e`、Lumenfold `7b987b0`，Vulkan RTX 4090，1080p DLAA、ReSTIR DI + ReSTIR GI、SIGMA 与两路 REBLUR。复制试玩存档，用玩家退出时保存的坐标 `(33.137204, -35.923456, 33.926677)`、偏航 `130.850082°` 和俯仰 `22.349936°` 找到截图里的灯。在同一机位、固定天气和游戏时间下预热后连续读回 48 帧。画面裁区为 `x=760,y=545,w=370,h=285`。在漫射打包前读回局部直射、ReSTIR GI 和两路 REBLUR，检查合成底图和 DLAA 后的线性 HDR。仅隔离诊断构建写回读，首次录制的提交票据在同步读取后不能再次等待，修正后重跑。

下表按灯左上红墙 `(874,599,51,73)` 与灯前木台 `(952,747,46,22)` 的画面坐标计算。先从每像素去掉 48 帧均值，对 8×8 像素块取均值，再计算其帧间偏差 RMS。亮度使用 REBLUR 打包的线性 `Y`。这些数字衡量斑块幅度，不能和显示 RGB8 直接相减。

| 取样区域 | 原始直射 | 原始间接 | 漫射 REBLUR 输入 | 漫射 REBLUR 输出 |
| --- | ---: | ---: | ---: | ---: |
| 红墙 | 0.8893 | 0.3252 | 0.9614 | 0.1800 |
| 木台 | 0.7315 | 0.0953 | 0.7361 | 0.0975 |

两区约四分之三的直射像素帧低于 0.01 线性亮度。最高 1% 样本承担红墙约 41% 和木台约 36% 的直射能量。GI 仅占打包前平均漫射能量约 2.5% 和 1.7%。数值上，原始直射与 REBLUR 输入的 8×8 时序残差相关系数为 0.941 和 0.992。降噪降低了绝对波动，但去掉更多细粒，留下大尺度波动。红墙和木台的 8×8 波动占像素波动的比例分别从 0.219 到 0.889、从 0.238 到 0.912。漫射 REBLUR 输出与 DLAA 后图像的残差相关系数为 0.981 和 0.957。分层图各列独立设定显示增益，同一列两帧保持相同设置。

同机位追加 48 帧，记录最终 DI 样本落点、储样权重、可见性及未加权亮度。逐像素核对后三者的乘积与直射读回一致。存档区块确认世界坐标 `(30,-37,31)` 为 `minecraft:lantern`。它在红墙与木台各占约 46% 的像素帧，却提供约 92% 和 89% 的直射能量。两区各自最亮 1% 的样本约 98% 来自该灯。选到它的样本中，实际可见的比例只有 43% 和 39%。当前 DI 在选中储样后才追踪最终遮挡，附近光源便形成大量零值和少数高权重直射值。追加采集里，斑块在 DLAA 输入已存在，DLAA 后的块级 RMS 从 0.0260 到 0.0251、从 0.00850 到 0.00716。这个证据定位了光源和信号，并未单独验证候选 PDF 的正确性。

因果对照只将 DI 的时间历史和空间邻居同时设为零，保留新候选预算、ReSTIR GI 模式与降噪配置。同样读回 48 帧。REBLUR 输出的斑块幅度相对其平均亮度，红墙从 27.0% 降到 12.0%，木台从 14.9% 降到 5.8%。然而 REBLUR 输出均值分别从 0.668 降到 0.231、从 0.653 降到 0.187，最终画面明显偏暗。这组诊断说明当前直射复用与成片波动有关，也改变了传入的亮样本分布。对照同时关两种复用，尚未分别量出时间和空间复用的贡献，不能用它替代当前渲染设置。

参考 Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz 2020 年的 ReSTIR DI 论文，以及 Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni 2021 年的 ReSTIR GI 论文和 NVIDIA RTXDI 3.2《ReSTIR GI》指南，用于区分直接选灯和间接表面选样。NVIDIA RTX 团队 NRD 4.18.0 的《Recommendations and Best Practices》用于解释输入方差和命中距离。Orion Junkins、Markus Kettunen、Daqi Lin、Ravi Ramamoorthi、Chris Wyman 2026 年《Compatibility-Guided Neighbor Selection for ReSTIR》及 Daqi Lin、Markus Kettunen、Chris Wyman 2026 年《ReSTIR PT Enhanced》用于对照空间复用与误差相关性。这次使用 Tileink 的现有估计器，诊断在可丢弃的临时构建内独立实现，没有采用这两项重采样算法。 [ReSTIR DI](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [作者项目页](https://www.benedikt-bitterli.me/restir/) · [ReSTIR GI](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#recommendations-and-best-practices) · [Junkins 等](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/) · [Lin 等](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/)

本机诊断目录为 `artifact/lumenfold-three-gi/lantern-restir-diagnostic`。基线与对照的逐层指标分别在 `frames-repeat-analysis/metrics.json` 和 `frames-fresh-di-analysis/metrics.json`，所选灯具统计在 `origin-metrics.json`，分层图为 `lantern-lighting-layers.png`。

### 灯笼直射均值验证

复用同一灯位与 Vulkan 设置，在漫射降噪前只比较世界坐标 `(30,-37,31)` 这盏灯的贡献。从红墙和木台裁区每隔四个像素选一个接收点。每个配置预热后读回 768 帧，分别保留和关闭直接光储样的时间及空间复用。两组继续使用原 ReSTIR GI 和后三路降噪设置。验证量为这盏灯的原始漫射直射，不含其他灯、环境光或高光反射。

独立参考枚举这盏灯的发光三角形。每帧在每个三角形上按面积取八个分层样本，用投影面积和距离平方直接积分，独立于选灯分布、储样权重和生产采样的立体角 PDF。比较在同一帧使用相同接收面、材质、自发光读取和遮挡求交。这能验证 DI 采样估计器在该灯位的平均能量，共用的求交和材质逻辑另需独立验证。对同帧差值将连续 128 帧作为一块，用块均值估计 95% 区间，保留 32、64 和 128 帧三种区间以检查时间相关性。临时诊断版第一次因参数名与 HLSL 保留字冲突而未出图，修正后重新采集。

两处分别有 234 和 72 个接收点。每点面积参考覆盖 28 个发光三角形，每个三角形累计 6144 个样本。768 帧的原版红墙相对参考为 +2.46%，95% 区间约 −4.79% 至 +9.70%，木台为 −4.13%，区间约 −18.57% 至 +10.31%。关闭时间与空间复用的对照得到 −10.92% 和 −11.69% 的点估计，两个区间分别为 −28.80% 至 +6.97%、−35.67% 至 +12.29%。这组对照的参考均值与原版各相差不到 0.05%，关闭复用的估计区间更宽。原版延长采集用于分辨木台的宽区间。

原版延长到 4096 帧，前 768 帧独立重复面积参考。相对首轮，两处参考均值分别只差 0.0084% 和 0.0106%。用 256 帧为一块估计原版波动，叠加参考的区间半宽，得到如下约 95% 的区间。128 与 512 帧分块也得到包含零的区间。

| 区域 | 面积参考 Y | 原版 ReSTIR DI Y | 相对差值 | 约 95% 区间 |
| --- | ---: | ---: | ---: | ---: |
| 红墙 | 0.54975 | 0.55505 | +0.96% | −2.87% 至 +4.80% |
| 木台 | 0.48911 | 0.47279 | −3.34% | −10.49% 至 +3.82% |

木台按 1024 帧分成四段时，原版均值为 0.4650、0.4613、0.4668、0.4980。幅度与原先查到的直射长尾方差相符。在这次测量精度内，未检出两个裁区的直射估计器有系统性均值偏差。木台较宽的区间仍允许一定程度的低估。结果位于本机诊断目录 `lantern-mean-verification.json` 和 `lantern-mean-long-verification.json`。

分层面积积分参考 Matt Pharr、Wenzel Jakob、Greg Humphreys 的《Physically Based Rendering》第四版（2023）§2.2，与 Benedikt Bitterli 等 2020 年 ReSTIR 论文中有偏、无偏估计器的区分。采集是 Tileink 内独立实现的诊断。 [PBRT §2.2](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [Bitterli 等](https://www.benedikt-bitterli.me/restir/)

### 红墙灯笼的近场选样试验

在 `78343a40e` 的独立 Vulkan 诊断构建中复用灯笼验证机位，原生 1080p DLAA、ReSTIR DI + ReSTIR GI、SIGMA 与两路 REBLUR。先记录 120 帧无同步读回的热态客户端帧间隔。随后抓 48 帧固定机位，再抓 48 帧同样沿 Z 移动 0.20 个方块的回放。下列斑块数值是在静止段去掉每像素时间均值后，对 8×8 块统计的显示亮度 RMS。

第一轮从每个接收点原有的候选预算中替换一份提议。复用同线程组已生成的八个灯面面积样本，其槽与该接收点的原候选槽错开。用接收点上的投影立体角、入射余弦和光源能量打分，通过 RIS 权重把子储样作为一个完整提议送入原储样。保持一条实际遮挡射线，保留全局分布的支持。此版使用投影代理选择已有面积样本。解析球面三角形采样是独立候选。

红墙块状波动从 5.44 到 7.26，木台正面从 11.09 到 7.56，木台右侧从 2.96 到 0.68。相对区域均值归一后方向相同。移动段仍可见红墙亮斑。短测为 133.86 → 131.99 FPS，P95 14.690 → 14.825 ms。这组估计不能区分实际 GPU 损耗与一次短测的系统波动。第一版因红墙回退留在诊断目录。

第二轮沿用原 ReSTIR DI 候选，在已选三角形面对接收点的投影固角代理达到 0.025 sr 时，将灯面正则坐标按半周期平移再取一个点。门槛只依赖三角形和接收点，坐标平移保留采样积分，两个直射漫射估计共用储样权重后取平均。两条连接各自验证遮挡，从有效路径取较短的命中距离继续送入同一路 REBLUR。保留原镜面信号。固定段裁区平均多 13,405 条遮挡查询每帧，占裁区像素约 12.7%，红墙和木台正面的触发率均约 42%。新增为能见性查询，无额外完整光路。双样本的像素帧中，两次亮度贡献均小于线性 `Y=0.0001` 的比例为红墙 55.4% 与木台正面 60.3%。两个灯面点仍常落在同一片遮挡内。

第二轮原始直射的红墙块状波动 RMS 从 0.838 到 0.697，最终显示的红墙从 5.44 到 5.58，木台正面从 11.09 到 5.91，木台右侧从 2.96 到 3.26。红墙显示均值从 79.89 到 79.24，木台正面从 81.47 到 89.84。48 帧的均值用于观测光晕，系统偏差需要独立长测。移动对照红墙和右侧木台仍看得见亮斑。短测为 129.12 FPS，P95 14.979 ms。两候选均保留为诊断，生产选择沿用原版。原始帧、分层和性能日志位于本机 `lantern-restir-diagnostic`，两个可视对照的目录分别为 `near-trial-candidate-compare` 和 `near-trial-pair-compare`。

参考 Benedikt Bitterli 等（2020）《Spatiotemporal Reservoir Resampling for Real-time Ray Tracing with Dynamic Direct Lighting》区分候选重采样与最终可见性，Matt Pharr、Wenzel Jakob、Greg Humphreys（2023）《Physically Based Rendering》第四版核对三角形立体角与候选权重。Christoph Peters（2021）《BRDF Importance Sampling for Polygonal Lights》用于考虑解析采样，David Cline、Parris K. Egbert、Justin F. Talbot、David L. Cardon（2006）《Two Stage Importance Sampling for Direct Lighting》用于评估只对高方差区域分配更多遮挡查询。Junkins 等（2026）的复用误差相关性用于解释观察，未进入原型。原型独立复用 Tileink 储样，保持独立贡献归一化。 [Bitterli 等](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [PBRT 三角形](https://pbr-book.org/4ed/Shapes/Triangle_Meshes) · [PBRT 采样效率](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [Peters](https://momentsingraphics.de/Siggraph2021.html) · [Cline 等](https://diglib.eg.org/server/api/core/bitstreams/f78901ea-cf0d-420d-a6ab-2c1298380307/content) · [Junkins 等](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/)

### 灯笼的跨灯面分层试验

基于 `78343a40e`，在隔离的 Tileink 和 Lumenfold 构建中沿用原生 1080p DLAA、RTX 4090 Vulkan、ReSTIR DI + ReSTIR GI、SIGMA 和两路 REBLUR。世界时钟固定在 9100。使用相同机位录 48 帧静止画面，再沿 Z 移动 0.20 格录 48 帧。直接光均值另以固定机位的长采集和覆盖该灯全部 28 个三角形的面积积分核对。

原型按同一实例内共享顶点的发光几何划分灯具。只考虑灯具包围球的半径与接收点距离之比至少为 1/4，且灯具的几何与辐亮度贡献代理高于其他光源之和的情况。这里的门槛是取额外遮挡样本的几何估计，不是实际可见性的测量结果。依据接收点所处八分区优先配对朝向该区的不同灯面。每一对灯面的键互换，另将面积样本的两个坐标各平移半周期。固定接收点处，两个样本的交换保留规范采样域和门控的对称性，因此给两项同样的权重仍积分同一目标。两条有效连接分别执行现有遮挡与材质求值。原型沿用原储样目标与时空复用，降噪、镜面和 GI 路径沿用现有实现。

首次运行发现在原型里依赖灯表对象地址会因场景更新反复做同步 GPU 读回。短测从 128.82 降到 80.07 FPS。这次结果含重复建表的成本，保留作诊断。复测缓存依据发光实例姿态、几何标识、光源表和天空亮度代理。原型仍需要在发光几何或光源变化时重建，未作生产集成。


缓存版在 96 帧对照中，新增遮挡查询在 370×285 裁区内平均为 5,248 条每帧，占每帧裁区像素的 4.98%。红墙、木台正面和木台右侧各有 29.5%、32.0% 和 22.6% 的像素帧实际发出第二条遮挡射线。已发出第二条射线的像素帧里，两项贡献皆低于线性 `Y=0.0001` 的比例分别为 29.6%、60.8% 和 21.6%。木台正面仍常受到两条射线都进暗区的影响。

| 画面区域 | 静止段 8×8 块亮度波动 RMS | 移动段块亮度逐帧差 P95 | 静止段显示亮度均值 |
| --- | ---: | ---: | ---: |
| 红墙 | 4.38 → 4.27 | 1.80 → 1.45 | 77.12 → 77.14 |
| 木台正面 | 12.50 → 8.48 | 3.61 → 3.72 | 79.77 → 80.09 |
| 木台右侧 | 2.94 → 3.40 | 3.66 → 2.89 | 67.14 → 66.02 |

静止段 RMS 去掉各块时间均值，移动段取同一屏幕位置的相邻帧绝对差，包含画面正常位移。两组运动完全相同。短采中的全灯线性直射均值为红墙 0.6973 → 0.7081，木台正面 0.3958 → 0.5388，木台右侧 0.4022 → 0.3311。48 帧被少量高能样本显著影响，长采量化主灯均值并核对其分层面积参考。

无截图同步读回的固定机位 120 帧短测为 128.82 → 128.79 FPS，P95 15.22 → 15.28 ms。画面对照为 `artifact/lumenfold-three-gi/lantern-restir-diagnostic/cross-face-compare/lantern-cross-face-motion.webp`，左为原版，右为缓存后的候选。


4096 帧固定机位的主灯漫射直射如下。每个版本另读回前 768 帧的分层面积参考，均覆盖原来的 28 个三角形。区间用每 256 帧分块估计，比较参考时另外计入参考的分块误差。

| 区域 | 原版均值 | 候选均值 | 候选的面积参考均值 | 候选相对原版 | 候选相对参考及约 95% 区间 |
| --- | ---: | ---: | ---: | ---: | --- |
| 红墙 | 0.55505 | 0.56823 | 0.55010 | +2.38% | +3.30%（−0.93% 至 +7.52%） |
| 木台 | 0.47279 | 0.46902 | 0.48944 | −0.80% | −4.17%（−10.65% 至 +2.30%） |

两处候选相对原版的估计区间分别为 −4.92% 至 +9.67% 和 −13.97% 至 +12.38%。本次均值测量未发现显著的稳定偏移，但木台区间仍较宽。画面两项改善没有覆盖移动中的木台正面，原版和候选中均能目视看到红墙与木台亮斑逐帧变化。

灯桥镇现有光照在空间复用前按深度、法线和材质筛选邻居，在最终像素上重新求真实可见性。已测的复用消融同时关掉时间与空间两项。当前灯位没有单独缩小空间半径、给复用候选预查可见性、在最终着色钳距离的结果。点灯与球面灯的对照见下节。旧 Bistro 的局部灯试验采用其他场景与光源，只作技术背景。


固定机位相邻帧的 8×8 块亮度差 P95，红墙 1.19 → 1.20，木台正面 3.50 → 2.80，右侧 0.77 → 1.23。红墙整段最大单块跳变由 4.32 到 16.26 个显示亮度级。候选的最大跳变在第 13 → 14 帧，屏幕坐标 (906,655) 的 8×8 小块。该块候选原始直射均值为 15.63 → 20.78，间接仅 0.0056 → 0.0030。两帧内最亮的直射像素均是第一条线被遮挡、第二条线命中可见灯面。两帧对应首样本储样逆权重为约 472.5 和 421.3。原型用这一权重同时计算第二条线，能把首样本低目标取得的高权重放大到另一灯面的高贡献上。第 14 帧该块的最大原始直射为 394.76，原版为 46.67。这解释了候选新增的静止闪斑，长期守恒并不限制单帧长尾。相邻帧图为 `cross-face-compare/fixed-frame-strongest-change.png`，静止 48 帧动图为 `cross-face-compare/lantern-cross-face-still.webp`。

同轨迹移动性能另跑五次，每次计入相同步进的 47 个移动帧，共 235 帧，期间关闭图像读回，跳过面积参考计算。原版 128.44 FPS、P95 15.14 ms，缓存候选 126.47 FPS、P95 15.31 ms。两组各为一次客户端启动。静止极值回退，且多出的查询没有稳定木台的移动亮度。保留这一版为实验，正式管线沿用原版。

Matt Pharr、Wenzel Jakob、Greg Humphreys 的《Physically Based Rendering》第四版（2023）§2.2 用于核对分层权重和采样域。Christoph Peters（2021）《BRDF Importance Sampling for Polygonal Lights》用于理解投影固角及与真实可见性的分离。Kinjal Basu、Art B. Owen（2015）《Low Discrepancy Constructions in the Triangle》讨论单个三角形内部的采样，作为跨面前一轮的背景，没有采用其构造。Benedikt Bitterli 等（2020）的 ReSTIR DI 用于区分候选采样、目标分布与最终可见性。双向跨面配对由 Tileink 独立实现。 [PBRT §2.2](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency) · [Peters](https://momentsingraphics.de/Siggraph2021.html) · [Basu 和 Owen](https://doi.org/10.1137/140960463) · [Bitterli 等](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)

### 灯笼的同功率解析光源对照

同一灯位与机位，RTX 4090 Vulkan、原生 1080p DLAA、ReSTIR DI + ReSTIR GI、SIGMA 和两路 REBLUR。基于 Tileink `78343a40e` 和 Lumenfold `7b987b0` 的隔离构建。先采 48 帧静止和 48 帧原移动轨迹，再关闭图像读回，五次重复每段 47 个移动帧计帧。点灯和球面灯两组仅替换 ReSTIR DI 的灯笼直射项。相机所见灯笼、反射光路与 ReSTIR GI 的光源输入沿用原网格。

代理中心为原灯笼发光三角形的面积加权质心。点灯强度按名义辐射功率除以 `4π`，分别考虑单面和双面发光。球面以相同强度、等发光面积换算半径，沿用 Tileink 已有的球冠固角采样。用实际灯表的辐亮度、发光贴图平均和面积计算，两组的空间分布和近场遮挡可以不同。候选选择保留原灯表的键和概率，每个原灯面键分担同一代理的对应功率份额。每个最终像素仍追实际遮挡。代理的阴影查询仅忽略被代理替换的 28 个发光面，灯壳、壁面和其他场景几何仍参与遮挡。这是隔离的光源模型对照。

读回确认点灯落点与质心的最大误差为 0.0000018 格，球面灯落点到半径的最大误差为 0.0000029 格。原灯 28 个发光面的面积为 1.078124 平方格。代理半径为 0.292907 格，点灯和球面灯的名义 RGB 强度均为 1.511681。固定裁区和曝光，统计如下。

| 指标 | 原网格灯 | 点灯 | 球面灯 |
| --- | ---: | ---: | ---: |
| 红墙显示亮度均值 | 80.25 | 112.02 | 114.36 |
| 木台正面显示亮度均值 | 89.26 | 123.15 | 122.25 |
| 红墙线性直射均值 | 0.770 | 1.185 | 1.277 |
| 木台正面线性直射均值 | 0.603 | 1.411 | 1.546 |
| 红墙静止相邻帧块亮度差 P95 | 1.99 | 0.51 | 0.52 |
| 木台正面静止相邻帧块亮度差 P95 | 2.15 | 0.39 | 0.42 |
| 红墙移动相邻帧块亮度差 P95 | 2.04 | 1.03 | 1.15 |
| 木台正面移动相邻帧块亮度差 P95 | 3.18 | 5.06 | 5.31 |
| 固定机位 FPS / P95 毫秒 | 130.62 / 15.21 | 129.85 / 15.10 | 131.21 / 15.03 |
| 同轨迹 FPS / P95 毫秒 | 131.73 / 14.79 | 128.95 / 15.15 | 133.40 / 14.98 |

显示亮度使用 RGB8 的亮度权重，直射均值使用 48 帧 REBLUR 前、包含其他灯的去材质线性信号。静止和移动的块指标采用 8×8 屏幕块，移动阶段包含自然的画面位移。帧率是每组一次启动的短测。选中原灯时，红墙与木台正面有 44.3% 和 36.3% 的连接完全可见。两种代理在采样窗内的这两块接收面上都为 100% 可见。代理抹平了灯面朝向与原网格互遮挡条件下的亮暗分布，静止闪斑减少的同时，整体墙面和木台明显变亮，暖色局部光晕也变宽。两组保留为实验。对照图位于 `artifact/lumenfold-three-gi/lantern-restir-diagnostic/analytic-lantern-compare`，画面从左至右为原网格灯、点灯、球面灯。

参考 Matt Pharr、Wenzel Jakob、Greg Humphreys 的《Physically Based Rendering》第四版（2023）对点光源的强度、有限面积发光与球体固角的定义。Christoph Peters（2021）《BRDF Importance Sampling for Polygonal Lights》用于区分保留真实灯面几何的投影固角采样和替代模型。Benedikt Bitterli 等（2020）的 ReSTIR DI 用于确定候选采样与最终连接的位置。三者均为原理参考。试验复用 Tileink 的球面采样和阴影查询并独立加入光源代理。 [PBRT 点光源](https://pbr-book.org/4ed/Light_Sources/Point_Lights) · [PBRT 面光源](https://pbr-book.org/4ed/Light_Sources/Area_Lights) · [PBRT 球体](https://pbr-book.org/4ed/Shapes/Spheres) · [Peters](https://momentsingraphics.de/Siggraph2021.html) · [Bitterli 等](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)


### Radiance 的同灯位静止对照

使用同一 RTX 4090 上的 Radiance 0.1.6-alpha Windows Fabric 1.21.1 和随包 Advanced 着色器。原测试世界为 Java 26.3。在隔离的 1.21.1 平坦世界重建存档中 `x=8…55, y=−62…0, z=8…55` 的 24,660 个非空气方块状态，按旧版映射铁链。沿用玩家位置和方向，视距 6，晴天 9100，原生 1920×1080。做 48 帧静止对照，与前次 Lumenfold 原网格灯的 48 帧比较。两款产品的游戏版本、重建、天空、色调映射以及裁区外地形有差异，这里只用于观察局部光晕是否在静止时浮动。

检查发布包 `advanced.zip`（SHA-256 `6e35b3c7b5e69adc0114855e3cf1f1ded0238351b89b7a1bfa42e54bb34db256`）。Radiance 按真实网格灯面生成面积样本。空间和时间复用会通过灯面几何项检查，过滤接收点的发光面投影项相对供样点骤增的样本。最终连接前，兼容邻居提供去材料照度参考，压制异常亮的储样权重，并同步降低受抑制样本写回时的历史置信度。两项都在 NRD 或 RR 之前，最终连接继续追踪遮挡。几何门控和异常削峰是这份发布包的做法，单次成片对照并不能分开衡量各项的贡献，削峰会改变估计。

1.21.1 重建成功导入 24,660 个状态，缺失方块及属性均为空。第一次离线启动在 Loom 的资源下载任务退出。沿用本机缓存并跳过该任务后启动成功，仍有旧版启动资源警告。日志确认实际运行 Advanced、原生 DLAA、DLSS Ray Reconstruction、3 次反弹，SHaRC 和插帧关闭。色调映射采用固定手动曝光。读取前预热 360 个客户端 tick。单次预热后的 120 帧客户端计时为 98.39 FPS、P95 11.15 ms，仅记录运行条件。

| 同一画面裁区 | Lumenfold 48 帧亮度均值 | Radiance 48 帧亮度均值 | Lumenfold 相邻帧块亮度差 P95 | Radiance 相邻帧块亮度差 P95 |
| --- | ---: | ---: | ---: | ---: |
| 红墙 | 80.25 | 136.69 | 1.99 | 0.068 |
| 木台正面 | 89.26 | 153.54 | 2.15 | 0.092 |

P95 测量每个 8×8 像素块的相邻帧显示亮度绝对差。按各区域平均显示亮度归一后，红墙为 2.48% 对 0.050%，木台为 2.41% 对 0.060%。Lumenfold 可见块状照明沿红墙和台面变化。Radiance 的同一区域在 48 帧里未观察到同等级的闪斑，同时显示更亮、更偏橙，灯具明暗分布也有差异。该对照证明可以用网格灯得到更稳定的成片，尚未隔离复用判定、估计器权重、重建与照明材质模型的贡献。产物位于 `artifact/lumenfold-three-gi/radiance-lantern/comparison`，左为 Lumenfold，右为 Radiance。

参考 Minecraft-Radiance 团队的 Radiance 0.1.6-alpha（2026）及 Advanced shaderpack 的 `lighting/restir/target.glsl`、`stability.glsl`、`spatial.comp`、`temporal.comp`、`visibility.rgen`，用来核对几何转移、异常值和最终连接。Benedikt Bitterli 等（2020）和 Orion Junkins 等（2026）分别用于核对复用估计和路径兼容性与相关误差。对照直接运行发布版，Tileink 只加入本地测试脚本与数据分析。 [Radiance 发布包](https://github.com/Minecraft-Radiance/Radiance/releases/tag/v0.1.6-alpha) · [Advanced 着色器](https://github.com/Minecraft-Radiance/Shaderpack-Advanced/tree/main/lighting/restir) · [Bitterli 等](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [Junkins 等](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/)


### ReSTIR DI 网格灯面几何复用检查

在发布版 Radiance 的几何复用判定基础上独立实现，只比较原选中网格灯面点到供样、接收两端的面积测度几何项。候选照明项在接收端超过供样端八倍时舍弃这次复用，保留新候选及其他合格候选。单面和双面按照原网格灯的朝向语义处理。环境和解析灯沿用原复用。将供样处选中灯面的几何项写入现有储样元数据，两项原有计数在同一精确浮点整数中保存。空间端和时域端在通过原有深度、法线和材质检查后检查几何项。没有新增缓冲、完整路径、可见性探针或阴影查询，最终连接仍追踪真实遮挡。试验保持原权重，没有异常亮点压制或灯光替换。门控依赖选中样本，均值单独用面积参考核对。

隔离构建基于 Tileink `78343a40e` 和 Lumenfold `7b987b0`。Vulkan、RTX 4090、原生 1080p DLAA、ReSTIR DI + ReSTIR GI，SIGMA 和两路 REBLUR。在原灯位固定相机、时钟 9100 与天气，录制连续 48 帧静止和 48 帧原 Z 向 0.20 格移动，再关闭截图读回，统计五次同轨迹共 235 个移动帧。使用同一 DLL 中分别编译的两个着色器版本。灯笼的主灯直射另用 4096 帧及原 28 个发光三角形的参考面积积分验证。GPU 阶段诊断另启动进程采 Vulkan 时间戳，按几何与初始储样、直接光两组统计。

| 画面区域 | 静止相邻帧块亮度差 P95 | 静止最大单块跳变 | 静止显示亮度均值 | 移动相邻帧块亮度差 P95 |
| --- | ---: | ---: | ---: | ---: |
| 红墙 | 2.072 → 1.226 | 6.994 → 4.169 | 80.59 → 76.66 | 2.017 → 2.001 |
| 木台正面 | 1.910 → 3.777 | 5.872 → 12.059 | 91.14 → 81.18 | 3.336 → 3.838 |
| 木台右侧 | 0.942 → 0.676 | 2.602 → 3.140 | 66.70 → 67.02 | 5.039 → 4.481 |

在同一屏幕坐标上比较 8×8 块亮度，移动段包含正常画面位移。红墙静止波动减少，但木台正面更暗且块状波动接近原版两倍，两个区域仍有可见闪斑。短测客户端固定机位 130.57 → 129.79 FPS，P95 15.11 → 15.10 ms。同轨迹重复五次的客户端短测为 130.36 → 130.67 FPS，P95 15.11 → 15.16 ms。该窗口关闭逐帧读回和 GPU 时间戳。对照产物为 `artifact/lumenfold-three-gi/lantern-restir-diagnostic/di-geometry-compare`，画面左为原版、右为检查版。

主灯直射按固定机位的 4096 帧平均，原版复用此前同配置的均值采集。每版的前 768 帧分别以原来的 28 个三角形分层面积积分作参考。以下区间采用 256 帧的分块误差，并包含参考均值的误差。

| 区域 | 原版主灯均值 | 检查版主灯均值 | 检查版面积参考 | 检查版相对面积参考 | 检查版相对原版 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 红墙 | 0.55505 | 0.56726 | 0.54943 | +3.25%（−1.01% 至 +7.50%） | +2.20%（−4.85% 至 +9.25%） |
| 木台 | 0.47279 | 0.47098 | 0.48883 | −3.65%（−10.81% 至 +3.51%） | −0.38%（−14.05% 至 +13.28%） |

两处未测出明确的主灯直射均值漂移。木台短时成片的亮度回落和闪斑增加依然成立，长测的输入均值不能代替对短时画面稳定性的判断。

Vulkan 独立 GPU 时间戳对照，每版一个启动、五段轨迹。两组分别读取 240 个静止帧与 235 个移动帧。下表为分组 dispatch 时间的均值，变化包含检查调用和候选通过率改变后对原有工作的影响。

| GPU 组 | 静止原版 → 检查版 ms | 移动原版 → 检查版 ms |
| --- | ---: | ---: |
| 几何与初始储样 | 0.534 → 0.588 | 0.555 → 0.550 |
| 直接光，包括空间复用与真实遮挡 | 0.932 → 0.974 | 0.920 → 0.959 |
| 两组合计 | 1.466 → 1.562（+0.096） | 1.475 → 1.509（+0.034） |

直接光组中位数静止和移动均约增加 0.029 ms。几何检查内联在现有两段，时间戳无法只测那几条指令。此试验的主要回退在木台的静止画质。保留隔离实现和数据，正式管线沿用原版。独立代码差分为 `di-geometry-compare/di-geometry-reuse.patch`，已对基线通过 `git apply --check`。

Minecraft-Radiance 团队的 Radiance 0.1.6-alpha Advanced shaderpack（2026）用于核对投影几何项与复用的适用位置。Benedikt Bitterli 等（2020）用于核对储样权重与最终真实遮挡。Orion Junkins 等（2026）的研究用于评估路径兼容性与相关误差。Tileink 实现使用现有规范灯面样本、储样元数据与遮挡路径，独立实现几何检查。 [Radiance Advanced](https://github.com/Minecraft-Radiance/Shaderpack-Advanced/tree/main/lighting/restir) · [Bitterli 等](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [Junkins 等](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/)

用户检查后要求撤回。已从隔离构建移除灯面检查、着色器开关和新增计时，重新编译 DLL。生产 `reservoir.hlsli` 和 `78343a40e` 一致。失败候选的补丁、图像和测量保留在 `di-geometry-compare`。

### 网格灯固定机位离屏复现

新增 `near_mesh_light_occlusion`。用程序化红墙、哑光木台和近场发光网格构造同类条件。两块挡片分别截断墙面和台面到灯不同面的可见性。一个封闭的顶灯为静态选灯分布提供额外候选，真实连接被外壳遮挡。常量环境亮度为 0.12，近灯最亮通道为 7.2，低于本地网格灯专用积分的 64 倍对比门槛，沿用常规 ReSTIR DI。

独立运行 Tileink 的 `render_snapshots`，Vulkan RTX 4090，1920×1080，ReSTIR DI + ReSTIR GI、NRD 和 DLAA。相机、几何、曝光都固定，正常预热后额外保存连续 64 张 PNG。记录 `78343a40e` 上的工作树，包含其他未提交的渲染工作。首次仅放近灯，三处照亮区域的相邻帧 P95 为 0.034、0.047、0.112。窄缝和同功率封闭灯使台面更加昏暗，相邻帧仍很稳定。最后采用普通挡片和封闭的大面灯。改用游戏的常量天空选灯分支，木台相邻帧 P95 从同亮度的全景采样池版本的 0.184 增至 0.251，右墙从 0.077 增至 0.084，左墙从 0.080 降至 0.074。Cycles 5.3.1（`6dba84d904e6`）的一次 8192 SPP OIDN 参考同时适用于两种环境常数的表示，物理场景相同。

| 区域 | 相邻帧块亮度差 P95 | 相隔 16 帧块亮度差 P95 | 相隔 16 帧最大单块变化 |
| --- | ---: | ---: | ---: |
| 灯左红墙 | 0.074 | 0.94 | 2.25 |
| 灯右红墙 | 0.084 | 1.01 | 3.26 |
| 木台 | 0.251 | 3.28 | 9.35 |
| 远处红墙对照 | 0.087 | 1.03 | 2.19 |

使用显示 PNG 的加权 RGB8 亮度取 8×8 块均值。木台的局部明暗会随静止帧变化，红墙的整体 P95 与远处对照接近。这是弱复现，适合筛查对半影时序的影响。原镇静止相邻帧 P95 约为红墙 2.07、木台正面 1.91，当前小场景尚未重现其强度。两处的材质和接收方向不同，显示亮度数字用于衡量可见波动，单凭数值无法定位输入方差。序列和裁区统计本机存于 `artifact/transport-still-aWyIu1` 与 `artifact/near-mesh-light-stats-constant.json`，逐帧演示为 `artifact/near-mesh-light.html`。

另用已撤回几何检查的隔离构建，沿用灯桥镇的读回代码，在两种天空表示下各预热到第 223 帧并采 48 帧。原始直射读数与储样权重、真实可见性、未加权亮度的乘积逐像素吻合。使用与灯桥镇记录相同的线性亮度定义和 8×8 块时域 RMS。

| 固定机位 | 原始直射块 RMS（墙 / 台） | 原始 GI 块 RMS（墙 / 台） | 漫射 REBLUR 输出块 RMS（墙 / 台） |
| --- | --- | --- | --- |
| 灯桥镇 | 0.889 / 0.732 | 0.325 / 0.095 | 0.180 / 0.098 |
| 小场景，常量天空 | 0.182 / 0.359 | 0.025 / 0.018 | 0.0086 / 0.0150 |
| 小场景，同亮度全景采样池 | 0.182 / 0.409 | 0.033 / 0.031 | 0.0089 / 0.0170 |

小场景近灯贡献红墙和木台约 90% 和 99% 的直射能量，选中后真正可见的连接仅占约 34% 和 23%。因此它重现了 ReSTIR DI 中大量零值和少量亮样本的路径。最亮 1% 的样本在两区贡献 17% 和 32% 的直射能量，原镇为约 41% 和 36%。小场景的原始直射 8×8 块波动约为逐像素波动的 13%，原镇约为 25%。小场景的直射斑块更弱、更不连片，REBLUR 后残留更少。两种天空表示的主要差异不足以解释与原镇的差距。采集验证了直射的来源和空间相关性差异，未隔离原镇的哪个单独场景条件放大了相关性。两组 48 帧分项结果在 `lantern-restir-diagnostic/offscreen-sky-constant-metrics.json` 和 `offscreen-sky-pool-metrics.json`。

Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz 的《Spatiotemporal Reservoir Resampling for Real-time Ray Tracing with Dynamic Direct Lighting》（2020）用于区分候选复用和最终可见性。Orion Junkins、Markus Kettunen、Daqi Lin、Ravi Ramamoorthi、Chris Wyman 的《Compatibility-Guided Neighbor Selection for ReSTIR》（2026）用于考虑复用造成的空间与时间相关性。Christoph Peters 的《BRDF Importance Sampling for Polygonal Lights》（2021）用于构造有限灯面与部分可见性的条件。小场景独立编写，调用 Tileink 现有算法。 [Bitterli 等](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [Junkins 等](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/) · [Peters](https://momentsingraphics.de/Siggraph2021.html)

## 灯桥镇 Split RC 玻璃的重影

基线为 Tileink `46f3ab577`，使用已修好 SDK 查找的 Lumenfold ABI 23 隔离构建。RTX 4090、Vulkan、1725 × 868，使用灯桥镇存档副本、玩家保存的机位、同一段横移轨迹和固定世界时间。日志确认 Split RC、三路 NRD 及各自指定的 DLAA 或 TSR 实际生效。

先将玻璃后的接收面接到现有级联探针，并开放单折射界面。第一次保留了整场景的点材质程序限制，灯桥镇仍走旧输入。DLAA 静止画面的窗内区域与旧版平均只差 0.13 个 RGB8 码值，书架和灯边依旧模糊。

继续追到 Lumenfold 在地形上安装的点材质程序。原镜面替换借用其参数行存网格灯索引，因此旧级联对带程序的场景关闭整条接收面路径。最终把玻璃透射独立接进来，保留点材质程序参数。清玻璃后的命中使用自己的法线、表观深度、上帧位置和命中距离，透射复用漫射 REBLUR，玻璃前反射继续使用原有镜面 REBLUR。程序化场景原有的纯镜面替换保持原路。级联区间、采样档和降噪参数一致。启用条件满足时，现有光学合成需要一张 RGBA32F 中间图存剩余透射，1080p 约 31.6 MiB；本轮没有跑帧率基准。

打开该接收面后，DLAA 静止和移动截图都恢复书架、灯边和亮方块轮廓，实际反射仍可见。木顶仍有少量颗粒。TSR 同样恢复了轮廓，木顶和玻璃细亮边的颗粒比 DLAA 明显。DLAA 的静止窗内区域与同机位 ReSTIR GI 参照平均相差 0.50 个 RGB8 码值。该值用于说明不同实现的实际画面接近程度；运动截图的摄像机采样和逐帧噪声仍有小差异。对照图和客户端提交日志存于 `artifact/lumenfold-settings-ui/split-glass` 与 `artifact/lumenfold-settings-ui/glass-recheck`。

DX12 和 Vulkan 的 Release 快照通过了 `glass_refracted_receiver_motion`、`glass_transmission_receiver_layers`、`vitrine_clear`、`vitrine_frosted`、`mirror_object_end`。单界面移动用例附上保持原材质响应的点材质程序和白色共享图集；第一次只加程序时，夹具因缺少共享图集被拒绝。沿用各场景已有的 Cycles 8192 SPP 参考，用 `snapshots-comparison.png` 核对接缝、接收面轮廓、清玻璃反射和邻近用例。毛玻璃侧边仍有原有颗粒。DX12 使用系统 SDK 616，结果只用于画质验证。两端的三组清玻璃 PNG 已放回逐场景目录。单界面和闭合介质的接收面着色器通过 DXIL 和 SPIR-V 编译测试。Release Clippy 完成并保留警告，详见 `clippy-verified.log`。

安装仅替换 Tileink-26.3 的 ABI 23 DLL，SHA256 校验通过，旧 DLL 留在实验产物目录。游戏实例保存的 GI 配置仍为 ReSTIR GI。

Alexey Panteleev（NVIDIA，2020）的《Rendering Perfect Reflections and Refractions in Path-Traced Games》用于核对替换接收面和虚像引导。NVIDIA RTX 团队《NVIDIA Real-Time Denoisers》4.18.0 用于核对 NRD 的深度、法线、运动和命中距离属于同一条传输路径。Jack Tollenaar 的《Split Radiance Cascades》用于核对探针区间追踪与合并的范围。Tileink 复用自身光学路径和现有 NRD 桥接，接收面和点材质程序的调度独立实现。 [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#interaction-with-primary-surface-replacements-psrs) · [Tollenaar](https://www.jacktollenaar.top/articles/split-rc.html)

## 研究资料

- Benedikt Bitterli 等（2020）的 ReSTIR 论文及作者项目页用于核对最终样本与时空复用的区别。Tileink 使用既有储样估计。 [原论文](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [作者项目页](https://www.benedikt-bitterli.me/restir/)
- Christoph Schied 等（2017）的 SVGF 用于核对去材质信号的重投影、逐像素历史与引导滤波。NVIDIA 的 NRD 与 NRD Sample 用于核对漫射、镜面和专用阴影的输入职责。RTXDI 的 ReSTIR PT 指南用于核对降噪与引导的职责边界。 [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) · [NRD](https://github.com/NVIDIA-RTX/NRD) · [NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample) · [RTXDI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirPT.md)
- NVIDIA RTX 团队，NRD 4.18.0。核对 REBLUR 漫射的资源类型、YCoCg、距离归一化和预滤默认值。通过 Tileink 桥接调用本机 SDK，复用 Tileink 早期的信号路由，仓库只包含桥接与信号转换。 [集成说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [资源描述](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDDescs.h) · [信号协议](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/NRD.hlsli) · [参数定义](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis（2026）和 Jack Tollenaar 的 Split RC 说明用于核对分段间接光及其空域合并。两组资料用于排查，测量结果不等同于对各自实现的评价。 [Split RC v2](https://arxiv.org/abs/2607.20384v2) · [Tollenaar](https://www.jacktollenaar.top/articles/split-rc.html)
- Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni（2021）及 NVIDIA RTX Team 的 RTXDI 3.2 用于区分追踪新候选、时空选样和最终可见性。游戏复用 Tileink 已有的 RTXDI shader 适配。 [ReSTIR GI 论文](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI GI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)
- Jon Greenberg（2026）的 ORCA 报告和 NVIDIA RTX 团队的 SHaRC 集成指南用于区分当帧辐射缓存与跨帧空间缓存。菜单沿用 Tileink 已有的联合种子追踪和缓存实现。 [ORCA，SIGGRAPH 2026](https://advances.realtimerendering.com/s2026/index.html) · [SHaRC](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)
- Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller（2021）用于区分 NRC 的训练成本和查询收益。NVIDIA RTX Team 的 RTXGI 2.9 NRC 0.16 接入指南及 Khronos 的 Vulkan 初始化规范用于核对逻辑设备功能和 KHR 实例入口。Lumenfold 独立接入 RenderPearl 的能力协商，训练仍调用 NVIDIA SDK。 [NRC 论文](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [RTXGI](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-22-vulkan-only---features-and-extensions) · [Khronos](https://docs.vulkan.org/spec/latest/chapters/initialization.html#initialization-functionpointers)
- NVIDIA RTX Team 的《Real-Time Path Tracing in Games》（2026 年 6 月）和 Evgeny Makarov 的《Practical Tips for Optimizing Ray Tracing》（2023）用于考虑整帧阶段预算、射线和材质读取。此轮比较保持采样档，未采用减少几何或光路预算的方法。 [NVIDIA 性能白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/)

## 灯桥镇近窗的薄片阴影优化

基线为 `8430f03d1` 的近窗渲染路径。Vulkan RTX 4090，原生 1920 × 1080 DLAA、ReSTIR DI + ReSTIR GI、SIGMA、漫射和镜面 REBLUR，反射粗糙度上限 0.85。使用冻结的灯桥镇副本、6 区块、硬件求交和既有 OMM、同一近窗机位及沿 X 后退 2.85 格的远处对照。每组第 241–360 帧报告 GPU 时间，不纳入首次编译。入口试验使用两次普通内联基线夹住一次 RayGen。薄片优化在同机位复跑两次，远处各跑一次。

| GPU 阶段计时 | 后接收面均值 ms | 剩余光学均值 ms | 整帧均值 ms | GPU P95 ms | MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 近处内联基线，两次均值 | 10.467 | 7.310 | 23.250 | 24.058 | 3093 |
| 近处仅接收面切 RayGen | 10.732 | 7.344 | 23.577 | 24.798 | 3243 |
| 近处阴影材质快速判定，两次均值 | 9.330 | 7.473 | 22.274 | 23.141 | 3093 |
| 远处内联基线 | 3.375 | 3.727 | 14.131 | 14.800 | 3093 |
| 远处阴影材质快速判定 | 3.116 | 3.777 | 13.967 | 14.625 | 3093 |

RayGen 用现有派发入口，在此前庭院的低覆盖 NRC 测量之外复测近窗大覆盖的 ReSTIR GI，整帧与显存无收益，未采用。保留阴影材质快速判定。遮挡射线仍检查真实形状和 Alpha 覆盖。材质行的透射因子为零时，遮挡候选只剩 Alpha 未覆盖部分可通过，直接返回这部分。可能是透光薄片的材质仍走原有底色、法线、粗糙度和 Fresnel 求值。普通 Tileink 材质由贴图乘以透射因子，Lumenfold 的点材质程序明确声明保持零透射。未声明的程序继续执行完整求值。射线预算、时域引导、REBLUR 和 DLAA 设置一致。此轮未单独计数动态阴影、折射和完整材质查询。

另关 GPU 计时，反向重跑近窗客户端。基线 33.81 FPS、P95 34.78 ms，候选 42.46 FPS、P95 25.33 ms。两项是客户端呈现间隔。上表的 GPU 整帧节省约 0.98 ms，客户端差额的其余部分未拆分归因。反向运行前的两组客户端结果仅作重复性记录，测试期间有后台构建。移除计时插桩的正式构建在隔离实例也完成 360 帧，在同一测量窗口为 41.53 FPS、P95 28.98 ms，没有替换玩家的安装版本。

近窗两个版本第 160 帧的整图 RGB8 平均绝对差为 0.030 个显示级，P99 为 1 级。同一基线的重复检查为 0.024 和 1。并排检查了木顶、书架、玻璃边和灯附近，原始 PNG 和计时日志位于 `artifact/lumenfold-settings-ui/window-diagnostic/`。光学续追仍约 7.5 ms。后接收面拒绝时会回到光学走查，存在重复查找同一段透射路径的机会。此轮未改接收面接管条件或验证可省的重复求交次数。

Vulkan Release 用 ReSTIR GI 重跑 `glass_transmission_receiver_layers`、`glass_refracted_receiver_motion`、`vitrine_clear` 和 `vitrine_frosted`，四张 PNG 与各自基线逐像素一致。并排核对了各用例已烘焙的 Cycles 8192 SPP 参考图。

NVIDIA 的 RTX 实践建议尽量缩短遮挡候选的着色。用 PBRT 的薄片模型核对透射为零时的覆盖率结果。Makarov 的次级着色建议用于筛选重复求值，Panteleev 和 NRD 文档用于检查接收面引导仍走原通道。实现使用现有 Tileink 材质表和覆盖查询。文献年份、维护团队和链接见 [D118](../research-credits.md)。

## 将反射预算与玻璃后接收面判定分开

从近窗薄片阴影优化版继续。旧实现用折射后接收面的 F0 与漫反射响应比较，在暗色电介质上再用用户设定的反射粗糙度上限决定是否退出接收面 REBLUR。新的判断使用同一个渲染器已有的窄 GGX 波瓣条件。可用于漫射重建的粗糙电介质沿用透射接收面的实际深度、法线和运动。镜面主导及发光命中有独立光路。清玻璃本身的透射导向也独立判定，反射上限低于该界面的粗糙度时仍可分离透射信号。采样设置、默认粗糙度上限和 NRD 参数保持原值。微表面波瓣和主表面替换依据见 [D119](../research-credits.md)。

新增 `glass_receiver_roughness_budget`，在同一清玻璃后放置三块同色暗电介质。两侧粗糙度 0.82 和 0.90，中间 0.12，面灯让窄高光在中间形成可见的独立倒影。参考使用 Blender Cycles 5.3.1、OptiX、8192 SPP 与 OIDN，1920 × 1080，只烘焙一张。

灯桥镇 Vulkan 固定原机位，沿用原生 1080p DLAA、ReSTIR DI + ReSTIR GI、SIGMA、两路 REBLUR 与冻结世界。记录从 F8 开启后的前 12 帧和第 224–235 帧的输出。下表为预热后的相邻帧亮度变化绝对值 P99，按 RGB8 显示级计，排除基线中近饱和的像素。

| 近窗配置 | 木顶 | 左灯周围 | 右灯周围 | 右书架 |
| --- | ---: | ---: | ---: | ---: |
| 修改前 0.85 | 18.78 | 5.42 | 5.08 | 14.08 |
| 修改前 0.80 | 2.00 | 4.01 | 3.50 | 2.78 |
| 修改后 0.85 | 2.00 | 3.79 | 3.71 | 2.85 |
| 修改后 0.80 | 1.93 | 3.79 | 3.68 | 2.86 |
| 修改后 0.00 | 2.00 | 4.36 | 4.07 | 2.86 |

0.85 的木顶启动期 P99 为 53.74 → 15.41，预热区平均亮度为 48.74 → 72.40，接近旧版 0.80 的 72.38。0.00 对照排除了清玻璃本身还受反射上限控制的情况，仍可看到窗后物体。左右灯近邻在启动期保留部分高频变化。原始抓帧位于 `artifact/lumenfold-settings-ui/flash-recheck-startup/instance/screenshots/`，分析为 `window-diagnostic/receiver-class-flicker.json`。

关闭画面读回后，用上节相同的阶段计时构建和统计窗口复测。0.85 的整帧 GPU 均值 22.500 → 21.364 ms，GPU P95 23.380 → 22.304 ms，客户端 43.99 → 46.30 FPS。后接收面 9.503 → 9.964 ms，剩余光学 7.554 → 6.011 ms。新版 0.80 为 18.583 ms、GPU P95 19.245 ms、客户端 53.10 FPS，后接收面 9.471 ms、剩余光学 3.713 ms。三组设备用量均为 3093 MiB。差异包含工作在两阶段之间重新分配，未单独统计动态射线数量。

DX12 和 Vulkan Release 的 ReSTIR GI 各复跑六个场景。原有带 ReSTIR GI 快照的 `glass_transmission_receiver_layers`、`glass_refracted_receiver_motion`、`vitrine_frosted` 在两端均逐像素一致。另检查 `glass_dark_rough_receiver` 和 `mirror_object_end` 的固定参考图。新增场景两个后端的 RGB8 通道平均绝对差为 0.0072。中心光泽板保留实际倒影，仍有粗糙光泽采样的残余颗粒。DX12 实际加载系统 SDK 616，本次 DX12 仅作画质验证。格式检查与 Release Clippy 完成，Clippy 保留仓库现有警告。

Vulkan Split RC 另复跑新增场景及 `glass_transmission_receiver_layers`，后者与原 PNG 逐字节一致。新增用例的三个渲染输出和 Cycles 参考保存在 `tests/transport_quality/glass_receiver_roughness_budget/`。

提交前用最终 0.85 构建再串行复测远近机位，保持相机方向和其余设置，只沿 X 移动 2.85 格。远处至近处的客户端帧率为 72.94 → 47.48 FPS，客户端 P95 为 14.84 → 22.29 ms。整帧 GPU 均值 13.468 → 20.802 ms，其中透射接收面 3.153 → 9.452 ms，剩余光学 3.227 → 5.932 ms，两处显存读数均为 3093 MiB。原始日志为 `far-receiver-fixed-85-profile.log` 与 `near-receiver-fixed-recheck-85-profile.log`。

### 近窗接收面照明的成本拆分

以 `f2de4721a` 为基线，沿用同一近窗机位、RTX 4090、Vulkan、原生 1080p DLAA、反射上限 0.85、ReSTIR DI + ReSTIR GI、SIGMA 和双路 REBLUR。分离后接收面处的直接光可见性和漫射光路续追。在隔离构建中分别移除其中一项或两项，保留实际玻璃求交、接收面材质、引导和独立反射。使用第 241–360 帧的 GPU 时间，截图在计时窗口外。这是移除光照工作的成本上界测试，结果会随编译产生的执行差异变化。

复查了 [Bistro 等价优化对照](bistro-render-graph-timing.md#向全路径帧时靠拢的组合诊断)中的低覆盖玻璃轮盘和复用试验，灯桥镇贴窗时的玻璃覆盖和阶段分布不同。本轮沿用 Tileink 自己的光路。参考 Alexey Panteleev（NVIDIA，2020）的主表面替换确认折射的实际接收面，Evgeny Makarov（NVIDIA，2023）的屏幕样本复用核对同面和朝向约束，Yaobin Ouyang 等（2021）核对 ReSTIR GI 共享光路样本的前提，NVIDIA RTXPT 团队的 SHaRC 示例核对跨像素共享漫射光照的成本和空间近似。未接入其中任一替代着色路径。 [主表面替换](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [屏幕样本复用](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/#screen-space-data-sampling) · [ReSTIR GI](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [SHaRC 示例](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-5.md)

第一轮静态裁去后续反弹后，接收面阶段 9.887 → 3.408 ms，整帧 21.250 → 14.755 ms，客户端 46.51 → 66.74 FPS。静态裁去直接光的变体因 Vulkan 着色器缺少所需输出而拒绝提交，未用于计时。重试使用同一运行时分支守卫保留各路径的资源绑定。本轮只修改诊断副本。

| 运行时对照 | 透射接收面 ms | 剩余光学 ms | GPU 整帧 ms | 客户端 FPS | 客户端 P95 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 两项照明全开 | 9.892 | 5.907 | 21.213 | 46.63 | 22.65 |
| 去掉接收面直接光 | 6.160 | 5.951 | 17.506 | 56.35 | 18.93 |
| 去掉接收面后续反弹 | 3.550 | 5.999 | 14.935 | 65.95 | 16.52 |
| 去掉两项 | 1.507 | 6.041 | 12.869 | 76.24 | 14.48 |

在该机位，后续反弹的单项整帧差为 6.278 ms，直接光的单项差为 3.707 ms。两项同时移除只省 8.344 ms，各差值受着色器控制流和共用资源影响，不能相加或当作单条射线的计时。四档显存读数均为 3093 MiB。对照图中只停后续反弹已经减弱搁板侧面的间接光，同时移除两项后窗内大面积变暗。原始日志为 `near-rear-guarded-*-profile.log`，第 160 帧画面对照为 `rear-lighting-cost-comparison.jpg`。

以客户端帧时间计，关闭后续反弹的档距 70 FPS 仍多 0.88 ms。关闭两项的档距 70 FPS 的帧时只剩 1.17 ms 余额。保留照明的方案需要对后接收面的漫射光做有效样本复用，并缩短剩余光学追踪或接收面选灯的工作。画质和动态场景性能尚未验证。

### 近窗漫射续追复用

基线仍为 `f2de4721a`，沿用上一节近窗机位和 1080p DLAA、0.85 反射上限、ReSTIR DI + ReSTIR GI、SIGMA 和双路 REBLUR。在隔离的灯桥镇存档副本冻结世界。GPU 与客户端取第 241–360 帧，截图取第 160 帧。直接光、阴影求交和玻璃自己的反射在两种候选中都照常计算。只在玻璃后命中的不透明表面尝试复用漫射续追。

同帧候选在同一 wave 配对相邻像素。两边各自追到接收面，检查对象、图元、法线、距离、剩余透射层和光源采样模式，并要求两边原本都选中漫射。满足条件时轮换提供续追的像素，另一侧按自己的材质和波瓣选择概率还原响应。此候选无额外显式纹理分配。

| 同帧对照 | 透射接收面 ms | 剩余光学 ms | GPU 整帧 ms | 客户端 FPS | 客户端 P95 ms | MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 基线 | 10.039 | 5.830 | 20.924 | 47.31 | 22.14 | 3093 |
| 同帧配对 | 10.152 | 5.871 | 21.098 | 46.91 | 22.24 | 3174 |
| 基线复跑 | 9.545 | 5.724 | 20.383 | 48.50 | 21.55 | 3093 |

对第一张基线的 RGB8 逐通道平均绝对差，基线复跑为 0.6304，候选为 0.6299，两者 P99 都是 5 个显示码值。这是单帧对照。候选在两次基线之间均无收益，未采用，也未追加移动测量。显存是驱动整帧读数，未归因到具体资源。未单独测有效配对率、阴影查询次数或完整光路数。日志和候选源在 `artifact/lumenfold-settings-ui/window-diagnostic/`，本组日志为 `near-rear-reuse-*-profile.log`。

Evgeny Makarov（NVIDIA，2023）的《Practical Tips for Optimizing Ray Tracing》用于核对同表面漫射复用的法线和位置条件。Alexey Panteleev（NVIDIA，2020）的《Rendering Perfect Reflections and Refractions in Path-Traced Games》用于核对真实接收面及其重投影引导。Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni（2021）的《ReSTIR GI: Path Resampling for Real-Time Path Tracing》和 NVIDIA RTXDI 的 GI 指南用于区分样本复用、有效历史和可见性校正。Microsoft 的 HLSL wave 文档用于限制配对只读活跃 lane。候选由 Tileink 独立实现，未移植外部示例或改动现有 RTXDI 重采样入口。 [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/#screen-space-data-sampling) · [Panteleev](https://developer.nvidia.com/blog/rendering-perfect-reflections-and-refractions-in-path-traced-games/) · [Ouyang 等](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI GI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [WaveActiveBallot](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/waveballot) · [WaveReadLaneAt](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat)

跨帧候选添加一张三平面 RGBA32F 纹理，原生 1080p 约 94.9 MiB。在同一屏幕像素记录薄玻璃后接收面的归一化漫射续追值、命中距离和接收面身份。按 8×8 小块分四相刷新。身份、法线、层数、位置或帧龄不匹配时走原续追。额外纹理在修正版本首次使用前清零。第一次提交因 DXC 将变量名 `point` 按 HLSL 修饰符解析而失败，未纳入计时。修改后使用同一构建的运行时开关交替执行下面四组对照。

| 跨帧对照 | GPU 整帧 ms | GPU P95 ms | 客户端 FPS | 客户端 P95 ms | MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 基线 | 20.653 | 21.300 | 47.93 | 22.15 | 3093 |
| 四相刷新 | 20.645 | 21.260 | 47.98 | 22.04 | 3272 |
| 基线复跑 | 20.284 | 20.990 | 48.80 | 21.69 | 3093 |
| 四相刷新复跑 | 20.697 | 27.253 | 47.82 | 27.54 | 3272 |

修正后采集有整帧时间，没有阶段 GPU 计时。没单独计数有效历史命中、阴影查询或完整路径。与第一张基线相比，第 160 帧的整图 RGB8 平均绝对差为 0.0198、0.0253，基线复跑为 0.0265，P99 均为 1。固定机位画面差异在重复测量范围内。跨帧候选无可重复的提速，驱动报告用量增加 179 MiB，其中纹理以外的增加未归因。候选未采用，未继续测移动、场景内容变化或其他后端。本轮留下实验记录及隔离副本，没有把候选接回生产代码。日志为 `near-rear-refresh-*-r2-profile.log`。继续复用方向前，需要用阶段计时和有效复用率区分候选覆盖不足、着色器执行分歧和额外读写成本。

### DX12 玻璃接收面的单比特 SER

基于 `f2de4721a` 的隔离构建。Lumenfold 本机以 Vulkan 运行，按本轮要求改用共享 DX12 测试宿主，选择 `vitrine_clear` 和 `glass_receiver_roughness_budget` 的最终固定相机。RTX 4090、驱动 621.47，确认实际加载 Agility 620。原生 1920 × 1080、DLAA、ReSTIR DI + ReSTIR GI、漫射及镜面 REBLUR、反射粗糙度上限 0.85，六个光学事件。两场景使用局部灯，报告中的 SIGMA 关闭。每配置每场景在同一历史相位继续 60 帧作为预热，然后取 120 帧 GPU 时间戳，每帧等待完成，计时后保存线性输出转换的 PNG。GPU FPS 是整帧 GPU 均值的倒数。

DX12 正式版的透射接收面在设备和资源支持时派发 RayGen。基线保持 DXC 1.8.2502.8 和 `lib_6_5`。纯 SER 对照的两版都以 DXC 1.9.2609.5 和 `lib_6_9` 编译该接收面派发，其他派发使用原编译器。参考全路径 `LocalResume` 的成功命中后重排，只在接收面漫射续追的最近命中已提交之后、解码几何和材质之前给 `MaybeReorderThread` 传一位末跳提示。另一版只在第一条续追光线命中后调用。两版保持当前随机数、光路、光源选择、阴影和接收面引导。未增加着色器表、阴影射线、额外求交或完整路径。反汇编核对了控制组的 SM 6.9 及候选的重排指令。首轮启动因隔离构建没有可发现的 DXC 缓存而失败。把两个本地编译器放入构建目标的自动发现目录后重试，未手动覆盖选择。此前启动的 Vulkan 探索在本轮收窄范围后停止，未收集 SER 对照。

对照依据是 Microsoft《DirectX Raytracing Functional Spec》关于 RayGen 重排点和提示位的定义，以及 Louis Bavoil（NVIDIA，2025）对跨点活跃状态可能限制 SER 的诊断。Tileink 基于自身续段指令和现有内联遍历独立调整切点，未采用外部示例的命中程序。Vulkan 初步编译探索查阅了 Khronos《SPV_EXT_shader_invocation_reorder》和 Microsoft DirectXShaderCompiler 团队的《Inline SPIR-V》，分别用于核对提示指令和 HLSL 扩展声明。独立探针用 DXC 1.8 无法验证扩展能力号，1.9 可生成对应指令。 [Microsoft DXR](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#maybereorderthread) · [Bavoil](https://developer.nvidia.com/blog/path-tracing-optimization-in-indiana-jones-shader-execution-reordering-and-live-state-reductions/) · [Khronos](https://github.khronos.org/SPIRV-Registry/extensions/EXT/SPV_EXT_shader_invocation_reorder.html) · [Inline SPIR-V](https://github.com/microsoft/DirectXShaderCompiler/wiki/Inline-SPIR%E2%80%90V) · [Tileink 全路径对照](bistro-rtxpt.md#105107续段重排集成表面缓存和画质核验)

| 场景 | 后接收面派发 | 重复次数 | 接收面均值 ms | GPU 整帧均值 ms | GPU P95 ms | 显存 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `vitrine_clear` | Compute，DXC 1.8 | 1 | 3.348 | 14.809 | 15.461 | 2237 |
| `vitrine_clear` | 正式 RayGen，DXC 1.8 | 2 | 3.686 | 15.188 | 15.970 | 2336 |
| `vitrine_clear` | RayGen，SER 关 | 3 | 3.850 | 15.282 | 16.025 | 2369 |
| `vitrine_clear` | RayGen，SER 仅首个续追命中 | 1 | 4.601 | 16.145 | 17.088 | 2437 |
| `vitrine_clear` | RayGen，SER 每个符合条件的续追命中 | 3 | 4.590 | 16.024 | 16.980 | 2438 |
| `glass_receiver_roughness_budget` | Compute，DXC 1.8 | 1 | 0.390 | 5.893 | 6.232 | 2238 |
| `glass_receiver_roughness_budget` | 正式 RayGen，DXC 1.8 | 2 | 0.496 | 6.226 | 6.572 | 2338 |
| `glass_receiver_roughness_budget` | RayGen，SER 关 | 3 | 0.519 | 6.101 | 6.406 | 2370 |
| `glass_receiver_roughness_budget` | RayGen，SER 仅首个续追命中 | 1 | 0.867 | 6.631 | 6.925 | 2439 |
| `glass_receiver_roughness_budget` | RayGen，SER 每个符合条件的续追命中 | 3 | 0.755 | 6.420 | 6.777 | 2440 |

多轮配置的均值和 P95 为各轮对应统计量的均值，显存为驱动报告的用量。SER 回退在交换顺序后复现。两个场景各十张输出的 PNG 分别逐字节相同。Compute 的单轮对照较快，未改正式阶段的选择。候选留在隔离目录。原始数据、出图及 DXIL 存于 `artifact/lumenfold-settings-ui/window-diagnostic/rear-ser-trial/`。

相同的提示位不代表相同的活跃工作。全路径胜出位置在已经入队的独立续段。混合后接收面在同一个派发里还负责折射后的接收面定位、选灯、续追与引导。此处的重排在透射找面和前置直射之后，无法减掉这些工作。两个接收面续追模式在第一次迭代都不会设置末跳位，因此首个命中版的提示恒为零，仍有稳定的阶段回退。实际 `hy_extend` 分支中各线程的材质和后续采样可能不同。此轮确认的是添加重排的净成本，未用硬件计数器区分活跃状态搬运、寄存器分配、缓存及 wave 填充的各自影响。灯桥镇实际机位和移动画质不在本轮 DX12 对照范围。

### 灯桥镇玻璃自适应画质

基于 `f2de4721a` 和本地 Lumenfold `codex/hybrid-gi`。逐像素 GI 的成片中，透射 REBLUR 接收面与玻璃前反射已经分流。自适应增加局部的漫射间接长度限制，适用于薄片和开放折射界面的后接收面。闭合体内部的传播、前景反射、实际透射方向和首个接收面的直接光及其遮挡依原实现求值。短路径保留已到达的照明贡献。预算接近最低时在调用嵌入漫射积分前跳过这段工作。

当前帧从现有后侧队列读覆盖率。受影响像素不超过画面 28% 时仍保留完整续追，达到 38% 时宿主预算充分生效，中间平滑插值。宿主用已完成帧的 GPU 时间做反馈，开启时才请求反馈计时，另有常设性能采集时复用同一计时。质量恢复先试小档，超出预算后撤回并延后再次恢复。调整预算沿用 NRD 的实际接收面引导和现有时域历史。关闭时选用原透射接收面着色器。F7 位于混合光追的反射页，采用 ABI 25 的配套 JAR 和 DLL。

Epic Games《Dynamic Resolution in Unreal Engine》及《Unreal Engine Console Variables Reference》（UE 5.9）用于核对从已完成的 GPU 帧获取控制反馈、时间预算及回升滞后。Tileink 独立调整局部路径长度，分辨率保持原值。Pharr、Jakob、Humphreys《Physically Based Rendering》第四版（2023）及 Rath 等《EARS》（2022）用于区分路径截断和有补偿的俄罗斯轮盘，以及确认较短估计会牺牲间接能量。未引入这两者的采样器。 [Epic 动态分辨率](https://dev.epicgames.com/documentation/en-us/unreal-engine/dynamic-resolution-in-unreal-engine) · [Epic 控制台参数](https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-engine-console-variables-reference?application_version=5.9) · [PBRT 4e](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer) · [Rath 等](https://graphics.cg.uni-saarland.de/publications/rath-sig2022.html) · [旧版完整漫射扩展轮盘](bistro-render-graph-timing.md#在完整漫反射扩展之前抽样)

使用同一灯桥镇隔离存档、RTX 4090、Vulkan 621.47、原生 1920 × 1080 DLAA、ReSTIR DI + ReSTIR GI、SIGMA、双路 REBLUR、反射粗糙度上限 0.85。冻结游戏逻辑时钟并锁定相机方向。从 `x=8.45349` 静止出发，沿 X 走到 `11.30349`，原路退回。相机按帧号推进，静止远端、靠近、贴窗、退远、恢复分别采 120、120、180、120、180 帧。截图安排在相同位置，剔除各截图帧及其后 5 帧的时间样本。客户端帧间隔与 GPU 提交时间分别统计。

第一版只裁直穿薄片的漫射路径。灯桥镇地形材质用定向开放界面，贴窗仍约 48 FPS，图像和原图仅有重复噪声差。接入开放界面的漫射估计后，60 档的贴窗均值为 59.25 FPS，客户端 P95 为 20.78 ms。将零预算提前到嵌入积分入口后，同机位开启 60 档约 64.24 FPS、客户端 P95 17.98 ms，70 档为 67.50 FPS、P95 16.30 ms。初版覆盖阈值从 1/64 开始，在 1/8 时满额。70 档退远以后仍保留约一半的缩减量。带回退的恢复探测版本在相同覆盖阈值下复测，贴窗 60 档为 60.64 FPS、P95 20.24 ms，70 档为 67.80 FPS、P95 16.12 ms。仅调整帧时反馈无法确保玻璃面积下降后释放全部局部预算，因此增加同帧覆盖门槛。

同帧覆盖测试使用同一构建。测试入口从 F7 的控件读取每轮的开关和目标值。60 与 70 是帧时反馈的输入，GPU 的基础预算分别约为 16.42 ms 和 14.04 ms，包含给客户端预留的 0.25 ms。两档共享覆盖门槛和最低质量。同帧后侧队列实测起点 25.50%、靠近时 63.92%、贴窗 63.23%、退远 25.50%。退远时，即使 70 档的宿主仍在请求降低质量，覆盖门槛也已恢复完整续追。用于核对覆盖率的队列读回只存在于诊断构建，发生在被剔除的截图帧。

| 路段 | 关闭 FPS / P95 ms | 目标 60 FPS / P95 ms | 目标 70 FPS / P95 ms |
| --- | ---: | ---: | ---: |
| 远端 | 71.85 / 14.99 | 72.04 / 14.68 | 74.01 / 14.44 |
| 靠近 | 54.57 / 24.25 | 63.07 / 20.25 | 70.16 / 15.71 |
| 贴窗 | 48.30 / 21.99 | 60.05 / 20.09 | 67.43 / 16.32 |
| 退远 | 59.75 / 20.69 | 68.60 / 18.15 | 70.81 / 16.13 |
| 恢复 | 72.74 / 15.28 | 73.04 / 14.70 | 70.60 / 15.80 |

表内 P95 为客户端帧间隔，贴窗的 GPU 均值 / P95 分别为 20.51 / 21.24、16.46 / 19.67、14.64 / 15.66 ms。两个自适应目标在贴窗采样段均已用尽可缩减的漫射预算，不能把这段两档的耗时差直接归因于设置；两档在靠近和离开时的响应过程可不同。60 档在这轮达到平均目标，贴窗 P95 超过 16.67 ms。70 档的贴窗 P95 低于 16.67 ms，仍高于 70 FPS 对应的 14.29 ms。驱动报告远端恢复段显存为 3093、3096、3096 MiB。本轮拆分 GPU 整帧和客户端帧间隔，没有记录阶段耗时或逐条阴影查询、路径数量。

同位置 PNG 显示玻璃倒影的灯边和几何轮廓仍清晰。近端青色搁板侧面、书架下方和阴影内的间接填光偏暗。退远后两档相对关闭组的逐通道 RGB8 平均绝对差均小于 0.10，P99 为 1。原始日志为 `artifact/lumenfold-settings-ui/window-diagnostic/near-glass-adaptive-*-r6-profile.log`。整图、局部、退远对照与 `results.json` 位于 `artifact/lumenfold-settings-ui/glass-adaptive/`。

复测将顺序反过来，按 70、60、关闭执行，以核对首轮两个目标的差异。贴窗时关闭为 47.72 FPS、P95 22.42 ms，60 档为 66.79 FPS、P95 16.66 ms，70 档为 62.15 FPS、P95 20.21 ms。贴窗 GPU P95 为 21.75、15.80、19.47 ms。两档顺序反转，各轮都表现出相对关闭的收益；60 FPS 对应的 16.67 ms P95 只达到一次，70 FPS 对应的 14.29 ms 两轮均未达到。代码按同帧覆盖恢复的行为重复出现。复测日志为 `near-glass-adaptive-*-repeat-profile.log`，`results.json` 包含两轮的全部路段。

Lumenfold 的时序恢复、失败回退和场景资格测试，以及 Tileink 的设置范围和历史兼容性测试均在 release 下单线程通过。DX12 自动加载 Agility 620，在 `glass_refracted_receiver_motion` 的原生 1080p 输出上复测关闭和最大缩减，两次均通过。关闭图和已跟踪的 DX12 ReSTIR GI PNG 像素一致。与既有 DX12 图及 Cycles 8192 SPP 参考核对了接收面的几何接缝和灯区，最大缩减下仍有预期的间接亮度变化。运行 `rustfmt` 和 release Clippy 检查，网站双语文档通过 MDX 解析。灯桥镇的原生客户端性能来自 Vulkan，同一路线未在 DX12 客户端运行。

移除诊断插桩后，用 release DLL 和匹配的 JAR 再跑同路线的 60 档，关闭外部 GPU 性能采集开关，验证功能自己的计时能正常生效。贴窗 67.21 FPS、P95 16.28 ms，退远后 73.22 FPS、P95 14.74 ms。该轮是发布构建验证，独立于前两轮交替对照。日志为 `near-glass-adaptive-60-production.log`。
