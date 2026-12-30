# Tileink 3D 渲染管线

总览源于重建分支的首个可渲染版本 [eb84a5a9](https://github.com/Jianqoq/tileink/commit/eb84a5a940187263c3547818b1cb0feb06035d43)。混合光追详图包括[如今的直接光分流](../../../docs/native/experiments/hybrid-direct-filters.md)。箭头表示信号依赖，虚线表示可选步骤。图中的同级分支不保证在 GPU 上并行执行。

## 四种渲染入口

[打开总览原图](render-pipeline.svg)

![光栅渲染、混合光追、实时全路径追踪和离线参考的输入、主要计算与输出](render-pipeline.svg)

| 入口 | 代码 |
| --- | --- |
| 光栅渲染 | [基础场景](scene.rs) · [PBR 场景](pbr.rs) |
| 混合光追 | [相机与场景](sampling/scene/hybrid/mod.rs) · [每帧调度](sampling/scene/hybrid/frame.rs) |
| 实时全路径追踪 | [GpuTransport](sampling/scene/transport.rs) |
| 离线参考 | [GpuReferenceTracer](sampling/scene/reference.rs) |

## 混合光追

[打开混合光追原图](hybrid-pipeline.svg)

![从首交与 G-Buffer 分出主方向光、其余直接光和间接漫反射，合成基础光照后再处理反射、透射、画面重建与输出](hybrid-pipeline.svg)

### 每种信号由谁处理

| 信号 | 处理方式与开关 |
| --- | --- |
| 主方向光 | [从灯光列表分出](sampling/scene/hybrid/settings.rs)，也可由符合条件的内置日光太阳盘提供。有角半径且启用对应滤波时，SIGMA 处理单灯半影。[接触阴影](../../shaders/hybrid/visibility/ambient.hlsli)只补充同一盏灯的可见性。 |
| 其余直接光 | [ReSTIR DI](../../shaders/hybrid/direct/restir.hlsli) 合并其余方向灯、局部灯、网格发光和环境光提议，在当前接收点查询最终样本的遮挡。直接漫反射默认用 REBLUR，旧桥接库和无 SDK 环境可回退到空间滤波。直接高光单独合成。 |
| 间接漫反射 | [Split Radiance Cascades](../../shaders/hybrid/split/) 从表面发射射线，在当帧合并距离区间。卷积后的探针场按世界网格复用有效观测，相机移动时还核对接收面，再插值得到辐照度。级联结果在[基础合成](../../shaders/hybrid/frame/lighting.hlsli)时加入。 |
| 色散焦散 | [灯端采样](../../shaders/hybrid/optical/caustic.hlsli)沿闭合光滑介质追踪透射与全内反射。阿贝数材质用连续波长，显式 RGB 材质沿用波段。在实际接收面投影光束足迹，与级联各自计算所拥有的光路。 |
| 反射与透射 | [光学路径](../../shaders/hybrid/optical/)先尝试可用的屏幕空间反射，未命中时查询场景。光学段积分闭合均匀介质的消光与入散射。[清玻璃接收面](../../../docs/native/experiments/hybrid-refraction-psr.md)用折射后的虚像深度、法线和运动引导已有的一次镜面 REBLUR。确定性的灯影在滤波后合成。 |
| 最终输出 | [一次画面重建或关闭](sampling/scene/hybrid/reconstruction.rs)。[降噪器选择](sampling/scene/hybrid/denoise.rs)另按信号是否存在、用户设置和运行库可用性决定。 |

[内置日光](sampling/scene/environment/daylight.rs)提供完整太阳盘和天光的分量。使用默认主光选择且没有解析方向光时，首交可将完全可见的太阳盘交给独立的阴影信号，其余环境直射光只采天光。背景、光学路径及探针保留完整的日光环境。普通 HDRI 和被大气地平线截断的太阳盘仍使用环境光采样。见[日光阴影验证](../../../docs/native/experiments/hybrid-daylight-shadows.md)。

[重建说明](../../../docs/native/hybrid-rebuild.md) · [首版验收和已知问题](../../../docs/native/experiments/hybrid-rebuild-v1.md) · [研究来源与图示依据 H1–H21](../../../docs/native/research-credits.md)
