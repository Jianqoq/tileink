# 原生路径追踪的收敛与成本

新增[真实分辨率与 HDRI 复测](native-hdri.md)，包含汽车、腕表、室内和建筑中庭在 1080p、1440p、4K 下的双后端数据。

后续的自适应、路径分组、表面连接与合并、材质和四档预算见[原生路径追踪的固定预算对照](native-budget.md)。

接续[上轮实验](path-experiments.md)，代码基线为 `9a9de4a9`。本轮以**在可接受误差内花多少 GPU 时间**作为判断标准，同时检查运动残差。保留原生尺寸，所有 DLSS RR 测试的输入输出等大，未使用超分辨率。

## 怎样阅读数据

- GPU 为 RTX 4090，驱动 621.47，Blender 5.3.1。两端使用同一组导出的三角形、相机、灯光和材料。Cycles 参考图固定随机种子与六次反弹，关闭降噪、自适应采样和亮度截断。
- 基准先预热一秒，每档再预热 12 帧。原生分辨率扫描记录 100 帧，专项记录 120 帧。逐帧累加各提交的 GPU 时间，报告 P50、P95 和 P99。FPS 包含串行提交和等待，排除编译、读回、图片写入和窗口呈现。显存是驱动报告的进程峰值，包含内存池和 SDK。P99 在这个样本量下对单次干扰敏感。
- 画质另跑相同机位，比较显示变换前的线性 RGB。静帧取第 0 帧，序列 RMSE 使用所有像素和帧。运动残差是相邻帧的误差变化绝对值均值，包含遮挡、视差和参考噪声。关掉滤波的对照和重新初始化历史的滤波对照分开计算。
- 相对各自 1 SPP，采样收敛指数为 `log(E₁/Eₙ) / log(n)`，时间指数以 GPU 时间比替代 n。两者都要结合绝对误差看。指定误差上限时，在所有达标档中取实测 GPU 中位耗时的最小值。未达标留空，不外推。相同 RMSE 仍可能有不同的拖影和锐度。
- 对照表直接以基线误差的未舍入值为阈值。浮点末位变化也可能导致换档。比如毛玻璃 DX12 16 SPP 的两组 RMSE 只差约 4.5 × 10⁻¹⁰。页面顶部可输入统一的工程阈值，例如 0.0861，在两端按同一阈值比较。这里衡量 Tileink 达到相对于 Cycles 参考图的误差所需的时间，未将 Cycles 出图墙钟时间当成驱动 GPU 时间。

| 测试 | 原生尺寸 | 机位 | Tileink SPP | Cycles SPP |
| --- | --- | ---: | --- | ---: |
| 细节室内 | 1280 × 720 至 3840 × 2160，四档 | 3 | 1、2、4 | 256 |
| 室内、玻璃、毛玻璃、机械 | 360 × 240 | 8 | 1、2、4、8、16 | 1024 |
| 光学镜头 | 540 × 360 | 8 | 同上 | 512 |
| 封闭水槽 | 360 × 240 | 8 | 同上 | 8192 |
| 四种导入布局 | 360 × 240 | 6 | 同上 | 512 |

## 九项结果

1. **正确性和生命周期**　审查了光源密度与 BSDF 密度、透射能量、复用前缀的所有权、跨帧历史、队列容量、间接调度和资源重建。光子候选不直接加到辐亮度上。发射、散射与显式选灯共用实际混合概率，离散事件单独缩放概率质量。按需分配表面阴影队列与光子网格，在功能关闭时释放。加入多层透射、部分工作组、空队列、错误半径与路径一致性测试。审查本身没有独立渲染开关。
2. **分辨率与瓶颈**　1080p、1 SPP 的 Nsight Systems DX12 采集中，主可见性与后续路径阶段分别从约 0.86 和 10.36 ms 变为 0.86 和 10.09 ms。Vulkan 的 Nsight 捕获需要注册层，当前权限不足。两端另用原生时间戳抽取分段，分层采样和蓝噪声各跑 120 帧。DX12 的主可见性约 0.86 ms，后续从 10.22 变为 10.10 ms。Vulkan 主可见性约 0.84 ms，后续从 10.07 变为 10.42 ms。后段占约 92%，未直接测得着色器内的寄存器或缓存停顿。分段复测与下表分开运行。
3. **低 SPP**　`PathSampling::BlueNoise` 对最前两层的 Sobol 序列做时空蓝噪声数字移位，按域分开散列，分裂路径共享相机样本。室内 1 SPP 的序列误差从约 0.17100 升至 0.17186，4 SPP 从 0.06764 降到 0.06739，运动残差从 0.05301 降到 0.05088。1 SPP 和 Vulkan 的速度收益不稳定，保留显式选择。
4. **粗糙玻璃**　将入射侧的多次散射损失计算移到材质求值阶段，显式选灯与续射共享结果，纯透射跳过不透明分支。16 SPP 以 0.0861 为上限，DX12 从 11.68 降到 10.54 ms，Vulkan 从 11.00 降到 10.55 ms。叠加蓝噪声后，运动残差从 0.05264 降到 0.05066，能量偏差约 +1%。仍未回到最初低估透射能量版本的运动残差与成本。
5. **降噪引导**　平行透射按各层折射率更新虚深度，最多再穿过八个界面。镜面法线跟随三角形方向变化。校验目标身份和历史有效性，强弯折退回接收面运动。曲面仍用局部近似。16 SPP 下，DX12 原生 RR 的镜头序列误差从 0.01898 降至 0.01844，运动残差从 0.00555 升到 0.00577。玻璃 REBLUR 的序列误差升高，RELAX 降低，NRD 仍需显式选择次级运动。相机回放不能覆盖所有骨骼变形。
6. **队列**　`PathSchedule::Sorted` 将透射或金属路径与其他路径分组，将后续表面直接光查询放到独立的 GPU 间接调度队列，主表面和体积查询保留在原阶段。室内和玻璃共 160 对浮点图完全一致。16 SPP 室内相对普通 Wavefront，DX12 从 10.31 增至 12.08 ms，Vulkan 从 10.84 增至 11.88 ms。分类和独立调度有实际成本，保持可选。
7. **方向引导与 ReSTIR**　重投影只定位候选，再利用世界位置、接收面法线、对象身份和有效样本数拟合方向分布。训练范围仍局限于上一帧可见的接收面。ReSTIR 独占首条路径，其余独立样本才使用新分布。室内 DX12 16 SPP 单独引导的序列误差从 0.03185 降到 0.03180，Enhanced 与引导组合从 0.04016 升到 0.04024。未自动开启组合。
8. **焦散**　`GpuTransport::photon_radius` 以米为单位，默认 0。由面光和发光三角形追踪光子，将经过光滑事件的候选存入四槽哈希网格。接收点向光路端点生成窄角候选，沿采到的方向重新追踪，近距离界面延长引导线避免错误切线。透射后的漫反射面也参与。水槽 16 SPP 的序列误差从 0.8145 降到 0.7559，运动残差从 0.2894 降至 0.2819，仍有强烈亮点。GPU 中位耗时从 11.68 增到 13.79 ms（DX12）、从 11.82 增到 13.56 ms（Vulkan）。以 0.80 为误差上限，两端只有光子引导在 16 SPP 内达标。该实验使用光子图引导方向，未实现完整双向路径积分或 VCM。水槽是带静态波面的封闭介质，不代表实时海洋模拟。
9. **外部资产**　同一导入布局对比上轮与本轮加蓝噪声。DX12 16 SPP 的序列误差在汽车、室内、玻璃上分别从 0.03130、0.02540、0.05449 变为 0.02979、0.02167、0.05422。机械表从 0.03277 升至 0.03355，16 SPP 内未达基线阈值。四组运动残差均下降。保留真实几何，材质统一到双方均支持的常量，未复现贴花、完整织物和清漆材质。敞开的玻璃薄片在两端共用修复后的实体几何。

## 原生尺寸对照

以下是 1 SPP，原分层采样与本轮蓝噪声的串行回放。完整数据见[分档明细](native-convergence.csv)。每行分别给出基线与新方案的同档实测值，最后五列是基线阈值及两个方案各自达标的最低耗时与档位。

| 分辨率 | 后端 | FPS | P50 ms | P95 ms | P99 ms | 峰值 MiB | 静帧 RMSE | 运动残差 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 720p | dx12 | 189.8 → 193.7 | 4.969 → 4.838 | 4.992 → 4.862 | 5.003 → 4.864 | 429.9 → 430.1 | 0.16626 → 0.16662 | 0.12205 → 0.12027 |
| 720p | vulkan | 200.7 → 191.6 | 4.790 → 5.011 | 4.811 → 5.028 | 4.816 → 5.043 | 475.9 → 476.0 | 0.16626 → 0.16661 | 0.12205 → 0.12027 |
| 1080p | dx12 | 84.0 → 85.8 | 11.219 → 10.917 | 11.249 → 10.951 | 11.256 → 10.965 | 769.9 → 770.1 | 0.16653 → 0.16656 | 0.12174 → 0.11997 |
| 1080p | vulkan | 90.5 → 86.8 | 10.778 → 11.263 | 10.797 → 11.294 | 10.803 → 11.299 | 815.9 → 816.0 | 0.16654 → 0.16656 | 0.12174 → 0.11997 |
| 1440p | dx12 | 48.9 → 49.3 | 19.950 → 19.382 | 19.983 → 19.426 | 19.987 → 19.442 | 1239.9 → 1240.1 | 0.16615 → 0.16589 | 0.12154 → 0.11999 |
| 1440p | vulkan | 51.3 → 49.1 | 19.103 → 19.965 | 19.303 → 20.001 | 19.346 → 20.018 | 1285.9 → 1286.0 | 0.16615 → 0.16589 | 0.12154 → 0.11999 |
| 2160p | dx12 | 21.8 → 22.2 | 44.849 → 43.506 | 44.916 → 43.547 | 44.944 → 43.570 | 2577.4 → 2577.6 | 0.16573 → 0.16602 | 0.12141 → 0.11987 |
| 2160p | vulkan | 22.4 → 21.3 | 44.217 → 46.323 | 44.606 → 46.380 | 44.652 → 46.410 | 2800.4 → 2837.5 | 0.16573 → 0.16602 | 0.12141 → 0.11987 |

## 资产与复测

在同一空目录放入下列源文件。导出器在场景 JSON 中记录下载文件 SHA-256，仓库不分发模型。下列面数含同机位使用的室内背景和光源。模型经缩放、重排和材料转换，玻璃边界按需加厚。原始文件的标识和商标条款见各自说明。

| 测试 | 三角形 | 文件与来源 | 署名与许可 |
| --- | ---: | --- | --- |
| 汽车 | 247011 | [CarConcept.glb](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/CarConcept) | Darmstadt Graphics Group GmbH，2024，[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| 室内 | 108932 | [SheenChair.glb](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/SheenChair) 和 [SheenWoodLeatherSofa.glb](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/SheenWoodLeatherSofa) | Wayfair，2020，[CC0](https://creativecommons.org/publicdomain/zero/1.0/)。Darmstadt Graphics Group GmbH，2024，CC BY 4.0 与公共领域资源 |
| 机械表 | 122696 | [ChronographWatch.glb](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/ChronographWatch) | Darmstadt Graphics Group GmbH，2025，CC BY 4.0 |
| 玻璃 | 34882 | [GlassHurricaneCandleHolder.glb](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/GlassHurricaneCandleHolder) | Wayfair，2021，CC BY 4.0 |

### 运行

按[光照传输参考](reference-transport.md)配置 Blender 和原生后端。所有命令都在仓库根目录运行，每个输出目录须为新路径。下面的命令会重新生成同一构建下的选项对照。跨版本对照须保留相同导出的 `scene.json` 和 `triangles.bin`，分别用旧版与新版 `reference_trace` 重放。

```powershell
$env:RUST_TEST_THREADS='1'
python scripts/reference/benchmark.py target/res1080 --scenes detail-interior --width 1920 --height 1080 --samples 256 --frames 3 --spp 1 2 4 --timings 100 --stages stratified blue
python scripts/reference/benchmark.py target/materials --scenes interior frosted --stages stratified blue guided enhanced world-bank
python scripts/reference/benchmark.py target/filters --scenes optics glass --stages primary-rr optical-rr optical-reblur optical-relax
python scripts/reference/benchmark.py target/focus --scenes water --samples 8192 --stages stratified photons
python scripts/reference/benchmark.py target/imported --assets target/u9-assets --scenes automotive interior machine glass --samples 512 --frames 6 --stages stratified blue
python scripts/reference/benchmark.py target/regression --scenes water interior glass --stages stratified photons wave sorted
$env:TILEINK_REFERENCE_RESULTS='target/regression/results'
python -m unittest discover -s scripts/reference
```

在输出目录的 `results` 中打开 `comparison.html` 看耗时曲线、误差阈值和两个后端的全部指标，`review.html` 可同步播放 Tileink 与 Cycles。原始数据在 `results.csv`。同画质明细在 `equal-quality.csv`，包含每个场景内所有可选配对。建议首先使用下列同条件配对。

| 场景 | 基线 | 对照 |
| --- | --- | --- |
| room720、room1080、room1440、room2160、interior | before | blue |
| frosted | before | fast、blue-fast |
| optics | old-rr | curve-rr |
| glass | old-reblur、old-relax | 分别选 curve-reblur、curve-relax |
| interior、glass | wave | sorted |
| interior | old-guide、bank | 分别选 world、world-bank |
| glass、cad-glass、water、machine | fast | photons |
| cad-automotive、cad-interior、cad-machine、cad-glass | before | blue-final |

`before` 在小型室内、玻璃和毛玻璃采用此前相同导出与相同采样档位的基线。原生分辨率与导入资源均运行了保留的基线二进制。各阶段按功能接入顺序测量，`fast` 表示仅含透射计算复用，`blue-fast` 加入新序列，`fast-rr` 等记录未进行曲率回退的中间版本。计时不含图像导出。跨轮次的小幅时间差可能受时钟、驱动和运行顺序影响。
