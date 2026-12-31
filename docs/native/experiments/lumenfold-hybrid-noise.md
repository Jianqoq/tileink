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

## 研究资料

- Benedikt Bitterli 等（2020）的 ReSTIR 论文及作者项目页用于核对最终样本与时空复用的区别。Tileink 使用既有储样估计。 [原论文](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [作者项目页](https://www.benedikt-bitterli.me/restir/)
- Christoph Schied 等（2017）的 SVGF 用于核对去材质信号的重投影、逐像素历史与引导滤波。NVIDIA 的 NRD 与 NRD Sample 用于核对漫射、镜面和专用阴影的输入职责。RTXDI 的 ReSTIR PT 指南用于核对降噪与引导的职责边界。 [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) · [NRD](https://github.com/NVIDIA-RTX/NRD) · [NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample) · [RTXDI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirPT.md)
- NVIDIA RTX 团队，NRD 4.18.0。核对 REBLUR 漫射的资源类型、YCoCg、距离归一化和预滤默认值。通过 Tileink 桥接调用本机 SDK，复用 Tileink 早期的信号路由，仓库只包含桥接与信号转换。 [集成说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [资源描述](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDDescs.h) · [信号协议](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/NRD.hlsli) · [参数定义](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis（2026）和 Jack Tollenaar 的 Split RC 说明用于核对分段间接光及其空域合并。两组资料用于排查，测量结果不等同于对各自实现的评价。 [Split RC v2](https://arxiv.org/abs/2607.20384v2) · [Tollenaar](https://www.jacktollenaar.top/articles/split-rc.html)
- Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni（2021）及 NVIDIA RTX Team 的 RTXDI 3.2 用于区分追踪新候选、时空选样和最终可见性。游戏复用 Tileink 已有的 RTXDI shader 适配。 [ReSTIR GI 论文](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI GI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)
- Jon Greenberg（2026）的 ORCA 报告和 NVIDIA RTX 团队的 SHaRC 集成指南用于区分当帧辐射缓存与跨帧空间缓存。菜单沿用 Tileink 已有的联合种子追踪和缓存实现。 [ORCA，SIGGRAPH 2026](https://advances.realtimerendering.com/s2026/index.html) · [SHaRC](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)
- Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller（2021）用于区分 NRC 的训练成本和查询收益。NVIDIA RTX Team 的 RTXGI 2.9 NRC 0.16 接入指南及 Khronos 的 Vulkan 初始化规范用于核对逻辑设备功能和 KHR 实例入口。Lumenfold 独立接入 RenderPearl 的能力协商，训练仍调用 NVIDIA SDK。 [NRC 论文](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [RTXGI](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-22-vulkan-only---features-and-extensions) · [Khronos](https://docs.vulkan.org/spec/latest/chapters/initialization.html#initialization-functionpointers)
- NVIDIA RTX Team 的《Real-Time Path Tracing in Games》（2026 年 6 月）和 Evgeny Makarov 的《Practical Tips for Optimizing Ray Tracing》（2023）用于考虑整帧阶段预算、射线和材质读取。此轮比较保持采样档，未采用减少几何或光路预算的方法。 [NVIDIA 性能白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/)
