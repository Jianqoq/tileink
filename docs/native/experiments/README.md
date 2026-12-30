# 3D 渲染实验索引

当前画质回归使用[小场景 PNG 快照](../../../tests/transport_quality/README.md)。旧实验的命令、判分与测量值仅作为历史记录。复查旧工具时使用[迁移前的版本](https://github.com/Jianqoq/tileink/tree/816c78a268049ca442e2a60f48de825f74f5d241)，日常测试直接检查固定的 Cycles 参考图与本次渲染图。

每次先在网上核对原论文、作者说明或官方实现，再结合既有实验决定方案。记录每一项查阅来源及贡献，包含未采用的思路。方法的出处和本机测量分开写，作者、原文与采用范围登记在[研究来源与致谢](../research-credits.md)。

先查相同算法的结论，再确定要验证的变化。这个索引包含已合入的方案、负结果、对照、诊断和未完成的实验。原始日志中缺失的字段留空。即使临时目录清空，仓库中仍有方案、测量数据和复测理由。

## 怎么查

先按机制查，再按回放、后端和采样预算核对。例子用仓库根目录下的 PowerShell。

```powershell
rg -in '直接光|可见性|亚像素|RR F' docs/native/experiments -g '*.md'
Import-Csv docs/native/experiments/riverbend-rr.csv | Where-Object { $_.api -eq 'dx12' -and $_.frames -eq '7-10' } | Sort-Object { [double]$_.canopy_edge_gap_gain_pct } -Descending | Select-Object -First 8
Import-Csv docs/native/experiments/runs.csv | Where-Object id -Match 'tm-nd|ab-radiance|cs-optics'
```

| 已经尝试过的方向 | 依据和复测边界 |
|---|---|
| 重建分支首版、双后端 1080p、68 个场景和未通过项 | [混合光追重建检查点](hybrid-rebuild-v1.md) |
| 混合光追的天空、网格灯与粗糙镜面二次反射，白炉与地面亮斑 | [二次光照与探针重建](hybrid-probe-lighting.md) |
| 混合光追的体积入散射回归、窄聚光锥与雾中面灯软阴影 | [均匀介质入散射](hybrid-volume-restore.md) |
| 展柜内部和玻璃后方漫反射缺光、双后端参考对比 | [闭合玻璃后的漫反射照明](hybrid-vitrine-transport.md) |
| 清玻璃后方的接收面重建、灯影和接触阴影 | [清玻璃 PSR](hybrid-refraction-psr.md) |
| 移动清玻璃后的窄条颗粒、磨砂透射轮廓和斑点 | [展柜边缘颗粒与磨砂透射](hybrid-vitrine-edges.md) |
| 清玻璃移动时的球下阴影、接缝及 DLAA 引导 | [清玻璃移动接缝与阴影](hybrid-vitrine-display-guides.md) |
| 清玻璃介质边界与移动遮挡的光学历史 | [光路边界与移动遮挡](hybrid-refraction-shadow-history.md) |
| 原生 DLAA 下移动清玻璃的边缘覆盖与颗粒 | [局部折射覆盖](hybrid-refraction-coverage.md) |
| 清玻璃的浅矩形和嵌套水槽中的透射断线 | [折射重建](hybrid-refraction-reconstruction.md) |
| 三棱镜照到漫反射地面时丢失色散 | [级联探针的色散焦散](hybrid-dispersive-caustics.md) |
| 混合光追的网格灯色散焦散、发射引导和光束重建 | [独立光源侧焦散](hybrid-caustic-beams.md) |
| 棱镜连续波长采样、焦散边界诊断和双后端开销 | [连续波长的光源侧焦散](hybrid-spectral-caustics.md) |
| 棱镜全内反射外瓣、与级联的计能归属和最小场景 | [光源侧全内反射焦散](hybrid-caustic-tir.md) |
| 色散焦散铺点拉纹、同批光子和等面积重建 | [焦散铺点的投影面积与条纹](hybrid-caustic-footprint.md) |
| 色散焦散的剩余彩斑、棱镜折射边界与单路 REBLUR 引导 | [焦散空间滤波与色散折射引导](hybrid-caustic-spatial-filter.md) |
| 普通玻璃球焦散与粗糙介质透射噪声 | [展柜透射与普通玻璃焦散](hybrid-vitrine-sampling-and-caustic.md) |
| 波纹玻璃反射或透射后的有限网格灯与漫反射接收面 | [粗糙玻璃后的有限面灯采样](hybrid-liquid-glass-light-path-guiding.md) |
| 液态玻璃暗墙的多次漫反射到面灯 | [液态玻璃暗墙的第二次漫反射](hybrid-liquid-glass-diffuse-tail.md) |
| 完整液态玻璃展柜四角颗粒、毛玻璃灯沿与球缘偏软 | [液态玻璃四角与毛玻璃边缘诊断](hybrid-vitrine-corner-inspection.md) |
| 毛玻璃灯沿与球缘过糊，拆分 REBLUR 和光学合成 | [毛玻璃的光学足迹与 REBLUR](hybrid-frosted-reblur-footprint.md) |
| 毛玻璃周边斑点，拆分内部反射、侧面出射与接收面 | [毛玻璃周边的内部反射](hybrid-frosted-internal-reflection.md) |
| 毛玻璃左右暗边和底边剩余斑点，重拆内部面灯命中与 MIS，收益有限，已撤回 | [毛玻璃多次内反射的残余斑](hybrid-frosted-residual-sampling.md) |
| 移动镜中物体、镜面彩噪与点光遮挡 | [平面镜接收面和点光阴影](hybrid-mirror-receiver-and-delta-shadows.md) |
| 粗糙玻璃透射中的墙面亮点 | [内侧出口的菲涅耳分支与连灯 MIS](hybrid-rough-glass-exit-mis.md) |
| 镜中软阴影与液态玻璃颗粒 | [镜中面光的命中距离和透射局部重建](hybrid-reconstruction-shadow-and-grain.md) |
| 展柜透射的噪声路径分解、REBLUR 与 DLAA 的边缘对照 | [展柜透射的颗粒来源与边缘重建](hybrid-vitrine-variance-and-edges.md) |
| 水柜透射边界、反射与透射独立输入、球底光路 | [水柜透射轮廓和球底缺光](hybrid-water-receiver-reconstruction.md) |
| 水柜灯下青斑和液态玻璃面灯估计 | [级联探针与液态玻璃连灯](hybrid-cascade-water-and-emitter-sampling.md) |
| 主方向光 SIGMA、其余光源 ReSTIR DI、直接漫反射降噪对照 | [直接光分流与降噪](hybrid-direct-filters.md) |
| 混合光追单面灯 SIGMA、解析照明和局部半影 | [单面灯阴影](hybrid-panel-sigma.md) |
| 混合光追面灯半影固定斑块、联合选灯和灯面采样 | [半影拆层与三维提议](hybrid-panel-penumbra.md) |
| 混合光追日光阴影、天光与太阳盘分离、SIGMA 与 RELAX | [信号分解和双后端画质](hybrid-daylight-shadows.md) |
| 混合光追二次命中的近距离网格灯，绿墙亮斑 | [立体角采样和双后端验证](hybrid-near-mesh-light.md) |
| 全路径追踪、太阳与点光源、曲面明暗交界台阶 | [全路径曲面明暗交界](path-shadow-terminator.md)。检查凸曲面的相邻面、真实同网格挡片和有限光源端点。 |
| 混合光追与路径追踪同机位性能，ReSTIR DI、间接光、反射滤波 | [Lumenfold 庭院双后端](hybrid-garden-performance.md) |
| Bistro、3D 画质修复前后 GPU 帧时、混合光追描述符容量 | [同回放短测与修复](bistro-snapshot-cost.md) |
| Bistro 重建版、百帧回退、材质与几何特化 | [双后端回放与 GPU 派发计时](bistro-hybrid-rebuild-performance.md) |
| Bistro 次级着色、零贡献查询与命中定位 | [探针、反射与透射双后端回放](bistro-hybrid-secondary-cost.md) |
| Bistro 次级光路采样与调度 | [30 FPS 双后端试验与精确复用](bistro-hybrid-30fps.md) |
| Bistro 次级阴影队列与 DXR 微图 | [分阶段双后端对照](bistro-hybrid-secondary-shadows.md) |
| Bistro 地面亮斑，薄玻璃直通照明重复进入级联 | [光路分解与最小回归场景](bistro-floor-sheet-light.md) |
| Bistro 残余黄斑及全路径薄片暗框 | [首交天空高光与薄片可见性](bistro-floor-residual-paths.md) |
| 全路径薄片直连与 Bistro 天空高光 | [光路归属、天空分层及级联合并](bistro-sheet-and-probe-estimators.md) |
| Bistro 路缘闪斑、网格发光体的镜面回返和稀疏探针权重 | [间接光闪斑的逐帧光路诊断](bistro-curb-probe-support.md) |
| Bistro 120 FPS、追踪与首交成本下限 | [混合光追的帧预算](bistro-hybrid-frame-budget.md) |
| Bistro 次级着色、光学深度与实际通量 | [次级着色与粗糙反射复用](bistro-hybrid-secondary-reuse.md) |
| Bistro 原生帧预算、DLSS 上采样及分层射线调度 | [整帧工作量试验](bistro-hybrid-work-budget.md) |
| 探针、反射与透射的重复着色及介质状态 | [次级命中着色复用](hybrid-secondary-shading-reuse.md) |
| Bistro、玻璃长路径、线程负载、RayGen、SER 和候选光源重放 | [混合光追的工作分配与开销](bistro-hybrid-lanes.md) |
| Bistro、薄玻璃、镜面去噪、次级命中和间接光 | [混合光追的反射和透射](bistro-hybrid-transport.md) |
| Bistro 混合光追、栏杆与路桩、菜单牌投影、网格灯采样 | [光源遮挡与降噪](bistro-hybrid-shadows.md) |
| Bistro 混合光追、镜中小网格灯、两处菜单、门廊照明和实体玻璃中的倒影 | [次级接收点的选灯和折射后的镜面续段](bistro-hybrid-receiver-lighting.md) |
| Minecraft Java 同设备 Vulkan、点采样裁切、命中队列和 SER | [区段增量、首帧和游戏内计时](minecraft-vulkan.md)。区分客户端帧间隔、3D 提交、异构版本对照。 |
| Lumenfold、LabPBR、体积光、昼夜、天气与水面 | [点采样扩展的正确性与成本](lumenfold-optics.md)。分开记录同帧 GPU 回放和真实客户端。 |
| Lumenfold、测光、光束强度和 RR 缩放 | [画面设置与直方图开销](lumenfold-settings.md)。区分显示阶段计时、同帧回放和客户端帧间隔。 |
| Lumenfold、实体、第一人称可见性、刚体流式加载 | [动画、镜面抖动和客户帧时间](lumenfold-actors.md)。比较 600 帧移动路线与独立镜面回归。 |
| Lumenfold、粒子与信标的倒影 | [反射段特效与遮挡](lumenfold-reflected-effects.md)。记录四边形树、过期、遮挡和未完成的验证。 |
| 混合光追、拆分辐射级联、GTAO 与接触区波纹 | [间接光分块、斜影与地面明暗条纹](hybrid-indirect-surface.md)。分离表面插值、遮蔽采样和像素边界误差。 |
| 混合光追、直接光噪点、分离降噪参数 | [庭院、三路 NRD 与空间滤波](hybrid-direct-light.md)。隔离局部光源，检查画质、分屏和旧桥接库回退。 |
| Lumenfold、方块实体、染色玻璃、粒子、附魔与生存模式 | [方块实体与三维度、Paper 联机验收](lumenfold-survival.md)。分开记录稳态开销、首次转场与本机正版联机。 |
| Lumenfold、首次进入下界、流式光追、着色器缓存 | [跨维度的编译与几何预构建](lumenfold-streaming.md)。冷暖缓存分测，区分首帧 CPU 提交、构建批次和稳态 GPU 时间。 |
| Jade 与 Riverbend 的画质检查为何超限 | [归档前用同一输入复查两版渲染器](rr-archive-check.md)。分开统计历史最低误差和同输入对照，列出水面退步项。 |
| Bistro Reference 分批提交、热力图和 Pixel Inspector | [逐像素精度、关闭开销与已撤销的自适应试验](bistro-reference-tools.md)。 |
| Bistro 局部 Reference、滑动对比与误差热力图 | [纹理过滤、逐像素裁切与关闭开销](bistro-interactive-reference.md)。 |
| Bistro 多样本路径、2 SPP 与 RTXPT | [独立可见性、光照队列与采样开销](bistro-multi-spp.md)。 |
| Bistro 渲染分层、RR 诊断与线性 EXR | [关闭开销、分层合成和双后端回读](bistro-layers.md)。区分同帧采集、显示转换和导出。 |
| Bistro 的轻量 EARS 和图像空间轮盘 | [已取消的实验](bistro-roulette-cancelled.md)。只保留短测记录，试验代码已撤回。 |
| Riverbend 减面后帧率变化小，移动时卡顿 | [TLAS 更新、首交分布与切换开销](riverbend-traversal.md)。区分物体表和几何上传，比较整块、分块和重建。 |
| Riverbend 相同 LOD 使用硬件簇后变慢 | [分离硬件簇构建与追踪耗时](riverbend-cluster-attribution.md)。对照固定查询、跨页刚体和逐段时间戳，附两端 Demo、同进程交替与移动数据。 |
| Riverbend 的 RR 树冠回退与海量实例分页 | [分解重建前后误差并对照实际提交的几何](riverbend-recovery.md)。包含原始与连续精度、静态构建暂存、常规 BLAS 和硬件簇。 |
| Riverbend 的新旧渲染器、帧率和画质误差 | [同场景的 DX12 与 Vulkan 复测](riverbend-renderer-ab.md)。对比旧 RR 版本和当前工作区，均关闭 MG 与提前提交，按树木版本和轮盘状态分组。 |
| Riverbend 的 Blender 工程导入、MG 和 1 px 连续 LOD | [旧树与高精度树的独立 Demo 对照](riverbend-demo-import.md)。区分全精度 MG、实际减面、静止镜头复用及查询 ID 超限。 |
| 独立 Demo 的 DX12 约 80 FPS，历史记录约 108 FPS | [编译器查找、提前提交与窗口计时](bistro-demo-launch.md)。同一程序分开测光照与窗口吞吐。 |
| Bistro 立镜移动时倒影抖动、字迹拖影 | [镜面运动与倒影运动](bistro-mirror-motion.md)。主运动矢量、反射运动矢量和 RR 前颜色的独立对照。 |
| Bistro 横移时窗户倒影糊掉，同时还要保住窗帘 | [平板玻璃的反射与透射运动](bistro-window-motion.md)。双向移动、停止、车窗对照和单次 RR 的局限。 |
| 远窗慢移反射模糊、薄玻璃粗糙度与灯具亮边 | [粗糙薄片与低速视差](rough-glass.md)。远近展示柜、Bistro 远窗、原生双端短测和未通过项。 |
| 横移已清楚，前后移动要停下来才看清倒影 | [远窗前进与后退](bistro-dolly.md)。比较亚像素视差、运动终点与停稳后的误差。 |
| 远窗快速前进或后退时倒影细节丢失 | [高速视差下的反射采样](bistro-fast-window.md)。五个到达帧、两种运动方向、窗帘与倒影分区检查。 |
| 保留建筑倒影，同时减少窗帘区域的明暗误差 | [薄片的环境反射和透射](bistro-curtain.md)。区分直达天空和有限命中，核对双端运动、折帘与栅格。 |
| Jade Studio 固定相机时，绿环反射金球上的两条亮线闪烁 | [RR 抖动周期、反射采样与独立回归](jade-glints.md)。分别记录相邻帧变化、长时间波动和细节误差。 |
| Jade Studio 的单路径反射采样和光照特化 | [采样与着色器对照](jade-reflection.md)。这些反射实验已撤回，保留数据和质量测试。 |
| 绿环上方微弱反光和下方双线的稳定性 | [首跳三维分层与光源对照](jade-scatter.md)。比较点光源与面光源，记录两段独立窗口。 |
| Jade Studio 金球倒影仍闪烁，DX12 与 Vulkan 改善幅度不同 | [Z++ 三维时空交织与球形灯混合采样](jade-zpp.md)。区分亮度恢复与绝对亮度变化，检查 RR 输入、输出和 Cycles 误差。 |
| 两次光泽反射串联时，怎样在第一跳提高第二跳看到灯的概率 | [曲率预测与联合重要性采样](jade-joint.md)。记录两条线的分离程度、弧线宽度、同机位 Cycles 误差和额外几何查询成本。 |
| 为什么联合采样的额外耗时在 DX12 上更大，降低帧差时亮线会变宽吗 | [Nsight 指令采样与轻量曲率预测](jade-pulse.md)。对比预测查询、材质粗糙度、重建前后的反光宽度和双端交替短测。 |
| Bistro 每 0.4 秒重复重建、网格灯熄灭 | [发光动画和历史连续性](bistro-emission-history.md)。两后端 11 次切换，保留 RR 和重映射选灯分别对照。 |
| Bistro 官方 NRC、Vulkan 查询计数开销与训练误差 | [SDK 接入和双端短测](bistro-nrc.md)。分开记录材质解调、查询打包和训练开销。 |
| Bistro 开 ORCA 后为何变慢 | [当帧种子、查询命中和剩余路径](bistro-orca-20261226.md)。区分 Demo 整帧、独立派发计时和路径计数。 |
| Bistro ORCA 重建与种子轮盘 | [独立选种、近邻查询及提前终止](bistro-orca-reconstruction.md)。新版对比旧版和关闭缓存的双端帧时、显存、Cycles 误差及路径计数。 |
| SHaRC 单开、更新路径预算和 RR 前后误差 | [Bistro 双后端与 RTXPT 对照](bistro-rtxpt.md#sharc-bistro-results)。包含稀疏更新、选灯、异常亮度与回传的分项记录。对照时区分缓存写入、续段节省和整帧耗时，单独检查路面。 |
| Bistro 外景全分辨率路径成本、薄玻璃反射 | [原始材质的路径分解与实测](bistro-transport.md)、[共享 UV 表之后的 RTXPT 对照](bistro-rtxpt.md)。区分官方子采样、等采样对照、无回读帧时间和离线校验。另附[线程与像素任务分位数](bistro-workload.csv)及[各执行点的 warp 活跃线程数](bistro-warp.csv)。 |
| 小面光源下的亮斑被 RR 滤掉 | [Bistro 同帧输入和稳定颜色对照](rr-small-lights.md)。区分灯具、受光面、低采样方差和重建响应。|
| Bistro 全路径的菜单亮度与 RR F 投影 | [薄片透射参考和静态投影](bistro-path-reference.md)。修复 Cycles 薄片材质，用两端 1、4 SPP 和高样本 RAW 定位柱脚及菜单脚的投影衰减。 |
| 固定阴影预算下的 NEE-AT 遮挡反馈 | [既有查询、局部可见性和独立场景](nee-shadow-guidance.md)。Bistro 柱脚几乎持平，菜单脚退步。候选已否决，包含两端计时、Vulkan 运动轨迹、Jade Studio、官方 RTXPT 原版对照及[细软阴影研究](nee-shadow-guidance.md#细软阴影研究)。 |
| 细软阴影的四项顺序试验 | [完整 Bistro RR F 配对与三个独立对照](shadow-reconstruction-trials.md)。独立阴影合成增加斑点和帧差，遮挡点复用未超同组平均，纹理面灯预积分只在受控夹具验证，自适应采样回到均匀。 |
| 自动曝光、Hable、Bistro 外景偏暗 | [同一帧 HDR 与两后端显示对照](bistro-display.md)。缩图测光与 Hable 一起使用后，中位亮度与 RTXPT 相差不到 0.3 级，灯下招牌仍偏暗。|
| NEE-AT 全路径、共享灯罩材质、选灯成本 | [Bistro 直接光与遮挡](bistro-nee-at.md)。含关灯、灯罩、RTXPT 局部表读回、灯簇朝向、五候选选灯对照、灯具法线贴图选级、RR 引导隔离，以及原始 BC7、灯具半径、阳台高光和拱廊墙面对照。额外保存发光三角形 UV 没有提速。|
| NEE-AT、带贴图的自发光三角形、候选灯重采样 | [Bistro 双后端](nee-at.md)。双层表只抽一个候选时收益有限。四候选共享一次阴影查询改善了全图和霓虹灯附近的误差。|
| 开放水面的折射、材质和后续反弹 | [完整山谷急流与汽车](riverbend-water.md)。分开核对介质栈、纹理微分、材质分支、RR 辅助追踪和透射事件轮盘。|
| 玻璃倒影与 RR 引导 | [车窗引导实验](rr-automotive.csv)。薄玻璃出射、反射与透射主导层、虚像深度、运动、法线与七张输入的对照。|
| RR 多层路径分解 | [汽车前挡](rr-layers.md)。跟踪每段材质、能量和虚像变换，核对单次 RR 重建。|
| 跨光线查询的活跃变量 | [阴影可见性、RR 辅助信息和后端调度](query-state.md)。在可见性测试前计算直接光响应增加了被遮挡路径的工作量。降低寄存器占用未缩短路径耗时，候选已撤下。|
| Vulkan 的 SPIRV-Tools 自定义优化 | [原版风动山谷的控制流、访存和活跃变量实验](spirv-passes.md)。13 组候选均为每线程 128 个寄存器。组合方案帧率增益未稳定复现，P95 和最慢帧上升，未合入。|
| 全路径 RR F 的 Vulkan 耗时差距 | [光线查询循环、相机线程组顺序和后端分支对照](camera-bands.md)。原模风动山谷中 Vulkan 拆开首次查询和循环回边，DX12 改变 8×8 线程组访问顺序。两项叠加会损失部分收益。|
| 首交、细叶、RR 亮度、直接光、子像素覆盖 | [山谷细节实验](riverbend.md)、[RR 选灯对照](rr-sampling.md)、[运动轮廓与采样开销](rr-motion.md)、[单路径亚像素覆盖与耗时](rr-subpixel.md)和[区域误差](riverbend-rr.csv)。先区分额外可见性查询、完整路径数量和历史长度。|
| Compute、RayGen、代码特化、FP16 | [入口对照](raygen.csv)和[编译变体](runs.csv)。`abcd9c7c` 的旧贴图回放中，Compute 在 DX12 和 Vulkan 分别为 25.02 和 23.06 FPS，RayGen 为 22.26 和 21.33 FPS。重新导出贴图后单独测过半精度。多个环节一起换 FP16 没有整帧收益，累积辐射度还需要覆盖 HDR 范围。换编译器、驱动或缩短跨分支存活的状态后再评估。|
| SER、局部队列、局部重建、相邻 warp 交错、共享内存分组和补位 | [SER](../path-ser.md)、[分支与访存](../path-warp.md)、[调度明细](warp.csv)、[路径状态重建](../local-reconstruction.md)。比较同一入口的重排净收益，还要比较最快基线。只改善活跃线程数不足以采用。|
| BLAS 重建、运行时预算、MLP、联合调度、转场与流式加载 | [稳定性](stability.csv)、[调度实验](pipeline.csv)、[转场](streaming.csv)。`742060f9`、`f29c2260`。DX12 常驻数据的重建调度把最慢帧从 55.02 降至 42.86 ms。模型分组中加入 MLP 的 P95 从 51.45 升至 51.67 ms。无预告转场改善不代表匀速镜头也提速。|
| 几何、分簇、OMM、PTLAS、连续 LOD、空间预测 | [RTX 几何](../rtx-mega-geometry.md)、[流式更新](../rtx-mega-geometry-streaming.md)、[PTLAS](../forest-ptlas-rr.md)、[几何查询记录](geometry.md)。已撤下的独立叶片实验包括[多层叶片覆盖与透光](layered-foliage.md)、[风动叶片动态选级](foliage-wind.md)、[风动实例独立选级](foliage-independent.md)、[原模与简模混用时的遍历和更新](foliage-mixed.md)。旧版开 LOD 的成绩不能用于原始几何回放。|
| 采样、缓存、引导、ReSTIR、收敛 | [路径实验](../path-experiments.md)、[引导](../restir-pg.md)、[Enhanced](../restir-pt-enhanced.md)、[目标误差](../adaptive-hdri.md)、[收敛](../sampling-convergence.md)。旧表保留已移除功能的证据，当前接口以源码为准。|
| Hybrid、G-buffer、降噪、动态网格 | [材质融合](../hybrid-cutout-fusion.md)、[直接光](../hybrid-fused.md)、[RR 运动和覆盖](../hybrid-rr-coverage.md)、[历史](../hybrid-motion.md)、[天空光](../hybrid-sky-motion.md)、[动态更新](../dynamic-scene-pipeline.md)。不能把 Hybrid 结论直接当作 Path 结论。|
| 两端差距和偶发慢帧 | [Vulkan 寄存器](../vulkan-registers.md)、[周期提交停顿](../vulkan-submit.md)、[中庭](../hybrid-atrium.md)、[流水线](../frame-pipeline.md)。记录硬件、驱动、入口和计时口径后再判断是否同一症状。|

## RR F 复测

[30 帧短测](frames30.csv)记录整帧时间与显存。[静态山谷](riverbend-static.csv)对同一批像素分别用 Tileink 256 SPP 和两套 Cycles 4096 SPP 参考图评分。[多场景对照](rr-gates.csv)逐项保留旧版、长序列、运动保护试验的误差。指标定义和失败条件见 [RR 测试](https://github.com/Jianqoq/tileink/blob/816c78a268049ca442e2a60f48de825f74f5d241/scripts/blender/rr_quality/README.md)。

## 数据口径

- [runs.csv](runs.csv) 来自本机 `merged-lab` 仍能读取的记录。`id + api + variant` 唯一确定一行。`matrix` 是同一进程里的独立着色器变体，`timing` 是单配置短测，`capture` 用于看图，`mixed` 混合多种变体，`no-score` 没有可采信的测量。后两者不用于速度结论。`cs` 和 `rg` 分别表示 Compute 和 RayGen。
- `frames` 是统计帧数，`warm` 是排除的帧数。`capture` 只列可用的路径中位时间及显存，不据此折算整帧 FPS。`timing` 与 `matrix` 的 `path_ms` 是阶段均值。`shader_id` 是 HLSL 源文件 SHA-256 的前 16 位，`patch_id` 是有序改动列表的摘要。相同路径着色器可以配不同的抖动、合成器、驱动或相机，不能只按摘要判重。
- 其它 CSV 分别整理自本机 Canopy、Pipeline Lab、RayGen Revisit、Valley Streaming 和 RayGen Valley 的分组报告。不同表有交集，不可累加为算法数量。历史数据没有完整配置或图像时，只能用于检索线索。
- 1 SPP 的含义是每像素一条完整路径。任何额外首交、阴影、粗估或重投影成本均单列。相同路径数不保证等成本。平均 FPS 用 1000 除以平均整帧毫秒，帧时间分位数越低越好。

## 每次试验的记录要求

在这里链接专题记录。每项写清算法及参数、对照提交、场景和镜头、显卡和驱动、后端、分辨率、SPP、反弹、几何精度、缓存与轮盘、参考图、计时口径、误差与稳定性、结论和复测条件。对失败项标明失败阶段和原因。对照、调试、纯测量和复现都标明用途。相同条件已有可信结果时直接引用。必须复测时先写清新变量、相反证据或待确认的问题。清理临时文件前先更新索引和数据，避免依赖本地缓存。
