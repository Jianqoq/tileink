# 混合光追均匀介质入散射

## 回归与复现

以 `edd92593` 为起点，重跑 `fog_clear`、`fog_beams`、`fog_soft_shadow`。RTX 4090，DX12 与 Vulkan 硬件求交，原生 1920 × 1080，DLAA，预热后取第 31 帧。使用已有的 Cycles 8192 SPP 降噪参考和统一显示变换。只验证画质与求交。

重建版本的光学段只调用 `ti_beer` 衰减相机吞吐。光源在介质中的入散射项没有接到新光学路径。重跑 `hybrid_volume_receives_direct_light_between_interfaces`，一米均匀雾层在线性红通道的结果为 0，解析值为 0.07357589。`hybrid_narrow_spot_keeps_the_scattering_interval` 的线性参考为 0.0025130447，修复前相对 RMS 为 100%。两条检查在最终画面重建前读取颜色。

`fog_clear` 没有介质。当前基线下它与 Cycles 的全图平均绝对误差约为 0.23 个 8 位显示码值。它用相同的光束场景布置验证普通直接光和投影。

## 恢复光路

从 Tileink 自己的 `5f6dc376` 复用已验证的均匀介质积分和窄聚光锥采样，接入当前光学路径与介质栈。在对后方表面应用消光前累加该段内散射到相机的辐亮度。入射连接沿实际几何检查遮挡，按光线所处的介质累积消光。介质内收到直接光的表面使用同一入射可见性。直线光源连接可穿过折射率匹配的闭合边界。

每段使用 16 个分层样本。有限灯源混合截断自由程与等角距离采样，并使用实际混合概率归一化。零半径聚光灯在锥内取样，从整个介质段的起点累计消光。启用间接光后，条件自由程继续检查最近表面或边界，剩余的光学事件预算限制每段的散射阶数。主方向灯直接采样，内置日光盘从完整环境图采样。无雾场景编译时即排除这个积分阶段。

## 双后端画质复测

下表是相同显示变换后的全图 RGB 平均绝对误差，单位为 8 位码值。三张 Cycles 图和 Path 快照均来自已有测试。

| 场景 | DX12 修复前 → 修复后 | Vulkan 修复前 → 修复后 |
|---|---:|---:|
| `fog_clear` | 0.23444 → 0.23426 | 0.23524 → 0.23532 |
| `fog_beams` | 21.952 → 2.769 | 21.952 → 2.769 |
| `fog_soft_shadow` | 34.542 → 2.605 | 34.542 → 2.605 |

初版使用跟踪循环的剩余次数作为散射阶数，未扣除已经发生的入口事件。它在一阶解析测试中输出了约 0.11091，包含额外一级的散射。按已发生的光学事件数扣除预算后，保留了两束聚光光束与面灯的软遮挡。修复后的雾底和部分半影比 Cycles 略暗，有限采样在灯附近仍可见轻微颗粒。没有测量帧率。

`fog_clear` 的剩余差异集中在地面聚光边缘。DX12 使用同一 Agility 620 运行时、同一机位和 DLAA，只关闭直接漫反射降噪后，地面裁切（第 747 至 954 行）对参考的 MAE 从 1.056 降至 0.710，整图从 0.23426 到 0.18019。聚光轮廓变清晰，地面出现更多颗粒。此无雾对照继续用既定的直接漫反射 REBLUR，复现的滤波差异与 [H33 的点灯对照](hybrid-direct-filters.md#默认配置快照) 一致。

## 验证

- DX12 和 Vulkan 各通过三项定向 release 测试。覆盖均匀雾层的一次与二次散射解析值、遮挡和黑色散射反照率、窄聚光锥及转向时的光束支持、日光盘被遮挡时保留天光。
- 全局选灯和池化选灯的体积着色器通过 DXIL、SPIR-V 编译检查。双后端生成并检查了六张正式混合光追快照。
- Rust 格式检查和双后端 release Clippy 通过。两端 Clippy 仍报告未改动代码的既有警告。

## 研究来源

- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，*Physically Based Rendering*, 第四版。采用传输方程、Beer 消光与介质内相函数的关系，结合已有解析检查验证第一和第二次散射的能量。 [传输方程](https://pbr-book.org/4ed/Volume_Scattering/The_Equation_of_Transfer) · [透射率](https://pbr-book.org/4ed/Volume_Scattering/Transmittance) · [体积积分器](https://pbr-book.org/4ed/Light_Transport_II_Volume_Rendering/Volume_Scattering_Integrators)
- Christopher Kulla、Marcos Fajardo，2011 和 2012。复用 Tileink 按其论文独立推导的等角距离采样与多策略混合。对有限灯面，确立先固定一个灯面样本，再用它构造介质距离提议。 [Importance Sampling of Area Lights in Participating Media](https://fpsunflower.github.io/ckulla/data/sketch01_importance_sampling_v2.pdf) · [Importance Sampling Techniques for Path Tracing in Participating Media](https://doi.org/10.1111/j.1467-8659.2012.03148.x)
- Weizhen Huang、Blender Cycles 团队，2024。比较在受光区间内聚焦采样的做法，保留 Tileink 之前独立推导的聚光锥区间与原始段长消光。Cycles 的材质文档用于核对参考雾的相函数。 [Cycles 聚光采样改动](https://github.com/blender/blender/commit/082b68fcb9905e2e290e433ee67f1646146bbad8) · [Volume Scatter](https://docs.blender.org/manual/en/latest/render/shader_nodes/shader/volume_scatter.html)

见 [H34](../research-credits.md)、[D82 至 D83 与 D101 至 D102](../research-credits.md)。
