"""Generate an offline comparison beside the measured images."""
from html import escape
import json


def write_report(root, result):
    scene = json.loads((root/'scene.json').read_text())
    name = escape(scene.get('scene','workshop'))
    count = max(result)
    frames = len(scene['cameras'])
    info = f"{scene['width']} × {scene['height']}  ·  {frames} 帧  ·  {scene['bounces']} 次反弹  ·  未降噪"
    tags = [("cycles", f"Cycles · {scene['samples']} spp"),
            ("dx12", "DX12"), ("vulkan", "Vulkan")]
    choices = ''.join(f'<option>{s}</option>' for s in sorted(result, reverse=True))
    cards = []
    for tag, title in tags:
        key = tag if tag == 'cycles' else f'{tag}-{count}'
        cards.append(f'<figure><figcaption>{escape(title)}</figcaption>'
                     f'<a href="{key}-0.png"><img data-tag="{tag}" src="{key}-0.png" '
                     f'alt="{escape(title)}"></a></figure>')
    rows = []
    for samples, entries in result.items():
        for kind, metrics in entries.items():
            def fmt(key):
                v = metrics[key]
                return '—' if v is None else f'{v:.6f}'
            cells = ''.join(f'<td>{fmt(k)}</td>' for k in
                            ('mae', 'rmse', 'bias', 'energy_ratio', 'motion_residual', 'peak'))
            method = 'Vulkan / DX12' if kind == 'backends' else f'{kind.upper()} / Cycles'
            rows.append(f'<tr data-count="{samples}"><th>{method}</th>{cells}</tr>')
    page = f"""<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Tileink · {name}</title>
<style>
:root{{color-scheme:dark;font:14px system-ui;background:#151719;color:#e5e9ec}}
body{{max-width:1540px;margin:4vw auto;padding:0 3vw}}h1{{font-size:25px;letter-spacing:.04em}}
p,td{{color:#b5c0c6}}a{{color:#66d4c9}}label{{margin-right:1.5em}}
section{{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(340px,100%),1fr));gap:12px}}
figure{{margin:1.6em 0}}figcaption{{margin-bottom:8px}}img{{width:100%;display:block}}
input{{vertical-align:middle;accent-color:#66d4c9}}select{{padding:4px 8px}}
table{{border-collapse:collapse;width:100%;white-space:nowrap;font-variant-numeric:tabular-nums}}
td,th{{padding:10px;text-align:right;border-bottom:1px solid #30363b}}th:first-child{{text-align:left}}
</style>
<h1>Tileink　{name}</h1><p>{escape(info)}</p>
<label>Tileink 采样数　<select id="samples">{choices}</select></label>
<label>机位　<input type="range" min="0" max="{frames-1}" value="0" id="frame">
<output>1</output> / {frames}</label>
<section>{''.join(cards)}</section>
<div style="overflow:auto"><table><thead><tr><th>输出 / 对照</th><th>平均绝对误差</th>
<th>均方根误差</th><th>平均偏差</th><th>RGB 总量比</th><th>帧间残差</th><th>最大绝对误差</th>
</tr></thead><tbody>{''.join(rows)}</tbody></table></div>
<p>点击图片打开原图。数值统计覆盖全部机位，使用显示变换前的线性 RGB。帧间残差含视差和采样噪声。</p>
<a href="metrics.json">全部指标</a>　<a href="{name}.blend">Blender 工程</a>　<a href="{name}.glb">GLB 模型</a>
<script>
const samples = document.querySelector('#samples'), frame = document.querySelector('#frame')
function refresh() {{
    document.querySelector('output').value = Number(frame.value)+1
    for(const image of document.images) {{
        const tag = image.dataset.tag
        const key = tag === 'cycles' ? tag : tag+'-'+samples.value
        image.parentNode.href = image.src = key+'-'+frame.value+'.png'
    }}
    for(const row of document.querySelectorAll('tbody tr')) row.hidden = row.dataset.count !== samples.value
}}
samples.onchange = frame.oninput = refresh
refresh()
</script></html>"""
    (root/'review.html').write_text(page, encoding='utf-8')
