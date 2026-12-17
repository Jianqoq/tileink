"""Compare scene-linear RGB against Cycles before tone mapping, on matched cameras."""
import argparse
import json
from pathlib import Path
import numpy as np
from report import write_report


def metric(reference, measured):
    if reference.shape != measured.shape or reference.ndim != 4 or reference.shape[-1] != 3:
        raise ValueError("expected matching FHWC RGB frames")
    if not reference.size or not np.isfinite(measured).all() or not np.isfinite(reference).all():
        raise ValueError("non-finite or missing pixels")
    error = measured.astype(np.float64)-reference.astype(np.float64)
    # For a moving camera, compare temporal changes at the same screen
    # position after subtracting the reference change. Includes parallax.
    return dict(mae=float(np.abs(error).mean()), rmse=float(np.sqrt(np.mean(error**2))),
                bias=float(error.mean()), error_variance=float(error.var()),
                energy_ratio=float(measured.sum(dtype=np.float64)/reference.sum(dtype=np.float64))
                if reference.sum(dtype=np.float64)>0 else None,
                p99=float(np.quantile(np.abs(error), .99)), peak=float(np.abs(error).max()),
                motion_residual=float(np.mean(np.abs(np.diff(error,axis=0)))) if len(error)>1 else None)


def frames(root, meta, key):
    shape = (meta['height'], meta['width'], 3)
    data = []
    for i in range(len(meta['cameras'])):
        path = root/f'{key}-{i}.rgb'
        # fromfile silently drops a trailing partial float.
        if path.stat().st_size != 12 * shape[0] * shape[1]:
            raise ValueError(f'Incorrect linear RGB byte count in {path}')
        data.append(np.fromfile(path, dtype='<f4').reshape(shape))
    return np.stack(data)


def report(root, counts):
    meta = json.loads((root/'scene.json').read_text())
    ref = frames(root,meta,'cycles')
    results = {}
    for count in sorted(set(counts)):
        dx, vk = [frames(root,meta,f'{b}-{count}') for b in ('dx12','vulkan')]
        results[count] = dict(dx12=metric(ref,dx),vulkan=metric(ref,vk),backends=metric(dx,vk))
    return results


if __name__=='__main__':
    ap=argparse.ArgumentParser()
    ap.add_argument('folder',type=Path)
    ap.add_argument('samples',type=int,nargs='+')
    ap.add_argument('--max-backend-mae',type=float)
    ap.add_argument('--max-reference-rmse',type=float)
    args=ap.parse_args()
    result=report(args.folder,args.samples)
    text=json.dumps(result,allow_nan=False,indent=2)
    print(text)
    (args.folder/'metrics.json').write_text(text)
    write_report(args.folder, result)
    if args.max_backend_mae is not None and any(x['backends']['mae']>args.max_backend_mae for x in result.values()):
        raise SystemExit('backend MAE out of bounds')
    if args.max_reference_rmse is not None and any(result[max(result)][b]['rmse']>args.max_reference_rmse for b in ('dx12','vulkan')):
        raise SystemExit('reference RMSE out of bounds')
