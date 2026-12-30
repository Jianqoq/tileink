# 光源侧的色散焦散

## 范围和基线

基线为重建分支 `c6e1f288` 上的 [H42 RGB 级联修复](hybrid-dispersive-caustics.md)。DX12 和 Vulkan 使用 RTX 4090、原生 1920×1080 DLAA、相同的 NRD、六次光学事件和原有场景机位。参考为原始 Cycles 8192 SPP 降噪图。画质快照使用同一显示变换。

## 采样、能量和重建

- 采样现有网格灯 NEE-AT 分布中的发光三角形，按实际发光纹理和透明覆盖计算发射，分别使用红、绿、蓝折射率、菲涅耳透射和介质衰减。三角形面积、光源质量、单双面概率和混合方向 PDF 共同决定光通量。
- 试射在光滑色散实体的保守包围球锥内覆盖 32×32 个方向区间，每区 8 次，各色轮换。实际成功的方向生成帧内分布。正式发射共 512×512 个起始样本，混合 1/8 余弦半球、7/32 均匀球锥、21/32 试射分布。后两项会在缺少相应引导数据时合并为现有可用分布。实际采样与权重使用同一个混合 PDF。包围球仅影响采样效率。
- 输出只接管网格灯、光滑闭合透射、同侧可见漫反射接收面这一类链。要求至少经过一个色散界面，最后离开介质且发生净方向弯折。通过光源 ID、三角面和朝向确认反向路径的同一端点。级联继续估计其它贡献。
- 按当前帧实际三角形及表面位姿，传播发射方向的两轴微分。将落点和两轴投影到相机，计算归一化椭圆核并检查接收实例、几何法线与局部平面。足迹支持范围取决于发射密度和试射命中率，有一个像素的重建下限和有界的写入范围。焦散在间接光合成时按同一个漫反射材质响应着色。帧间无需额外的存储。
- 原生图像按每像素 12 字节计焦散暂存，引导表共 8 KiB。无在用的光滑色散材质、无网格灯或关闭间接光时图中无这些 GPU 调度或暂存。这里未测实际帧时。

## 试验

DX12 首轮余弦发射使地面焦散区域 MAE 从 13.131 降至 11.122，色带边界可见，但单个光斑暴露。改用包围球锥提议后为 8.791，小斑仍明显。用试射所得方向分布后为 7.217，椭圆之间的空隙减少。试射的首次编译暴露了灯端专用阶段依赖首交屏幕资源，随后按阶段屏蔽了无关的屏幕首交入口。

按试射命中率修正足迹密度后，保留分开的色带，减少可见的单个椭圆。焦散区域沿用 H42 的半开像素框 `(1040, 530)–(1510, 910)`。误差为 8 位显示 RGB 的平均绝对误差。水平跨度是以 `max(R,G,B)−min(R,G,B)` 加权的第 10 至第 90 百分位范围。Cycles 的同一区域为 221 像素。

| 后端 | 整图 MAE | 地面焦散区域 MAE | 色带水平跨度 |
| --- | ---: | ---: | ---: |
| DX12，Agility 620 | 3.103 → 2.544 | 13.131 → 6.727 | 295 → 219 px |
| Vulkan | 3.222 → 2.481 | 14.309 → 6.078 | 314 → 232 px |

色带仍有细颗粒，红色侧的亮度低于连续光谱参考。两个后端分别复跑 `glass_prism`、`glass_dispersion` 和 `glass_caustic`。前两者逐像素一致，普通玻璃球焦散的复跑与 H42 同配置图像的整图互差约 0.078 码值，外观一致。更新色散焦散快照，保留对照场景原有快照和所有 Cycles 参考。

两个后端的平行折射板照明和内部折返波段保持检查均通过。新增的编译检查覆盖焦散各阶段和级联所有权，使用软件及硬件遍历形态检查 DXIL 与 SPIR-V。`cargo fmt --check` 与 release Clippy 成功，Clippy 输出警告。

### 残留的色带形状差异

相同棱镜和狭缝下，取发光面中心一条沿 `+X` 的射线。用场景几何及斯涅尔定律求两次折射后的地面交点。RGB 三个等效折射率给出的地面 `x` 是 2.223、2.091、1.881 米。把折射率改用同一阿贝数的 Cauchy 公式，在 420 至 690 nm 的示例波段内，落点连续从 1.814 移到 2.259 米。这个单射线计算用于验证落点差异，未据此调整渲染参数。实际 Cycles 5.3.1 的 Principled 透射会逐波长取样并合成色度，见 [D68、D100](../research-credits.md) 及[折射率推导](../spectral-calibration.md)。

使用相同三波段模型的现有 Path 4 SPP + RR 图也有不同的轮廓与亮度分布。它使用不同的采样和重建，因此仅作交叉验证。光源侧的新通道还限于纯透射链，原有反射和全反射路径继续由级联等路径估计。色带的水平跨度只度量中心色度分布，椭圆重建和稀疏落点仍影响局部轮廓与颗粒。

## 研究与署名

Frisvad、Schjøth、Erleben、Sporring 的 [Photon Differential Splatting for Rendering Caustics](https://people.compute.dtu.dk/jerf/papers/abstracts/pds.html)（2014）给出各向异性通量密度估计。Homan Igehy 的 [Tracing Ray Differentials](https://visionsystems.stanford.edu/papers/trd/)（1999）给出沿反射与折射传播光线微分的基础。复用已有 Tileink 微分实现。

Yaobin Ouyang、Xueqing Yang 的 [Generating Ray-Traced Caustic Effects in Unreal Engine 4, Part 1](https://developer.nvidia.com/blog/generating-ray-traced-caustic-effects-in-unreal-engine-4-part-1)（2020）和 Xueqing Yang、Yaobin Ouyang 的 [Real-Time Ray Traced Caustics §30.2](https://developer.download.nvidia.com/ray-tracing-gems/rtg2-chapter30-preprint.pdf)（2021）用于核对动态发射引导、落点重建和面光源近似的限制。Henrik Wann Jensen 的 [Realistic Image Synthesis Using Photon Mapping](https://cseweb.ucsd.edu/~henrik/papers/book/)（2001）和 Matt Pharr、Wenzel Jakob、Greg Humphreys 的 [PBRT 第四版 Area Lights](https://www.pbr-book.org/4ed/Light_Sources/Area_Lights)（2023）用于确认光源侧估计和面积、方向的测度。发射与融合是独立实现，复用本仓库的发光体、材质、求交与折射微分。这里使用帧内试射和当前帧投影。双向路径重采样的适用范围见 H42、D99。
