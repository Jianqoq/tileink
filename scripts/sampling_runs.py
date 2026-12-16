"""Combine independent runs of the same binary without smoothing quality changes."""
import argparse
import csv
from pathlib import Path
from statistics import median

from sampling_report import snapshot


def merge(trials):
    row = trials[0].copy()
    for key in row:
        values = [t[key] for t in trials]
        if len(set(values)) == 1:
            continue
        if key in ("gpu_ms_p50", "gpu_ms_p95", "fps"):
            row[key] = str(median(map(float, values)))
        elif key in ("heap_base_bytes", "heap_observed_bytes"):
            row[key] = str(max(map(int, values)))
        else:
            raise ValueError(f"Inconsistent {key} in repeated runs: {values}")
    return row


def combine(folder, runs):
    for source in runs:
        snapshot(source)
    for name in ("performance", "quality", "restir", "ablation"):
        path = name + ".csv"
        data = []
        for source in runs:
            with (source / path).open(encoding="utf-8", newline="") as file:
                data.append(list(csv.DictReader(file)))
        combined = [merge(rows) for rows in zip(*data, strict=True)]
        with (folder / path).open("w", encoding="utf-8", newline="") as file:
            writer = csv.DictWriter(file, fieldnames=list(combined[0]))
            writer.writeheader()
            writer.writerows(combined)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("runs", type=Path, nargs="+")
    args = parser.parse_args()
    combine(args.folder, args.runs)
